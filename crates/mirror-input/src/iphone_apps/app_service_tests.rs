//! Conversations with a made-up app service.

use std::sync::{Arc, Mutex};

use idevice::xpc::{XPCMessage, XPCObject};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::task::JoinHandle;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

use super::tests::{CONTAINER, installed};
use super::*;

const APP: &str = "com.example.basil";
const PID: i64 = 4321;
const PREFACE: usize = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".len();
/// Length, kind, flags and channel.
const HEAD: usize = 9;
const DATA: u8 = 0;
const QUESTIONS: u8 = 1;
const ANSWERS: u8 = 3;

/// Gives one answer to each question, in this order, then hangs up. Returns the questions.
fn phone(answers: Vec<Value>) -> (Box<dyn ReadWrite>, JoinHandle<Vec<Dictionary>>) {
    let (mac, mut phone) = tokio::io::duplex(1 << 16);
    let talk = async move {
        phone.read_exact(&mut [0; PREFACE]).await.unwrap();
        let mut asked = Vec::new();
        for answer in answers {
            asked.push(question(&mut phone).await);
            phone.write_all(&framed(answer)).await.unwrap();
        }
        // Whatever is sent now would be one question too many.
        let mut rest = Vec::new();
        let _ = phone.read_to_end(&mut rest).await;
        asked
    };
    // It reads with the same library, whose log lines must not pass for ours.
    let talk = tokio::spawn(talk.with_subscriber(Dispatch::none()));
    (Box::new(mac), talk)
}

async fn question(phone: &mut DuplexStream) -> Dictionary {
    loop {
        let mut head = [0; HEAD];
        phone.read_exact(&mut head).await.unwrap();
        let size = u32::from_be_bytes([0, head[0], head[1], head[2]]);
        let mut body = vec![0; size as usize];
        phone.read_exact(&mut body).await.unwrap();
        if (head[3], head[8]) != (DATA, QUESTIONS) {
            continue;
        }
        let message = XPCMessage::decode(&body).unwrap().message;
        let message = message.and_then(|message| message.to_plist().into_dictionary());
        if let Some(message) = message.filter(|message| !message.is_empty()) {
            return message;
        }
    }
}

fn framed(answer: Value) -> Vec<u8> {
    let message = XPCMessage::new(None, Some(xpc(answer)), None);
    let body = message.encode(1).unwrap();
    let size = (body.len() as u32).to_be_bytes();
    let head = [size[1], size[2], size[3], DATA, 0, 0, 0, 0, ANSWERS];
    [&head[..], &body].concat()
}

/// The conversion of the library cannot do dates.
fn xpc(value: Value) -> XPCObject {
    match value {
        Value::Date(date) => XPCObject::Date(date.into()),
        Value::Dictionary(entries) => {
            let entries = entries.into_iter();
            XPCObject::Dictionary(entries.map(|(key, value)| (key, xpc(value))).collect())
        }
        other => other.into(),
    }
}

fn output(value: Value) -> Value {
    dictionary([("CoreDevice.output", value)]).into()
}

fn process(pid: i64, program: &str) -> Value {
    let url = dictionary([("relative", format!("file://{program}").into())]);
    let token = [
        ("processIdentifier", pid.into()),
        ("executableURL", url.into()),
    ];
    dictionary(token).into()
}

fn basil() -> Installed {
    installed(&format!("{CONTAINER}/AAAA/Basil.app"), "Basil")
}

fn running_basil() -> Value {
    let all = vec![
        process(1, "/sbin/launchd"),
        process(PID, &format!("{CONTAINER}/AAAA/Basil.app/Basil")),
    ];
    output(dictionary([("processTokens", all.into())]).into())
}

fn without_basil() -> Value {
    let all = vec![process(1, "/sbin/launchd")];
    output(dictionary([("processTokens", all.into())]).into())
}

fn signalled() -> Value {
    let answer = [
        ("process", process(PID, "/Basil.app/Basil")),
        ("deviceTimestamp", Value::Date(std::time::UNIX_EPOCH.into())),
        ("signal", 9.into()),
    ];
    output(dictionary(answer).into())
}

fn features(asked: &[Dictionary]) -> Vec<&str> {
    let names = asked.iter();
    let names = names.map(|question| question["CoreDevice.featureIdentifier"].as_string());
    names
        .flatten()
        .filter_map(|name| name.rsplit('.').next())
        .collect()
}

async fn stopping(answers: Vec<Value>) -> (Result<(), AppsError>, Vec<Dictionary>) {
    let (stream, talk) = phone(answers);
    let mut service = AppServiceClient::new(stream).await.unwrap();
    let result = end(&mut service, &basil()).await;
    drop(service);
    (result, talk.await.unwrap())
}

#[tokio::test(start_paused = true)]
async fn an_app_is_stopped_and_seen_to_be_gone() {
    let answers = vec![
        running_basil(),
        signalled(),
        running_basil(),
        without_basil(),
    ];
    let (result, asked) = stopping(answers).await;
    assert_eq!(result, Ok(()));
    let list = "listprocesses";
    assert_eq!(features(&asked), [list, "sendsignaltoprocess", list, list]);
    let kill = asked[1]["CoreDevice.input"].as_dictionary().unwrap();
    assert_eq!(kill["signal"].as_signed_integer(), Some(9));
    let process = kill["process"].as_dictionary().unwrap();
    assert_eq!(process["processIdentifier"].as_signed_integer(), Some(PID));
}

#[tokio::test(start_paused = true)]
async fn nothing_is_killed_when_the_app_does_not_run() {
    let (result, asked) = stopping(vec![without_basil()]).await;
    assert_eq!(result, Ok(()));
    assert_eq!(features(&asked), ["listprocesses"]);
}

#[tokio::test(start_paused = true)]
async fn an_app_that_does_not_go_away_is_told() {
    let mut answers = vec![running_basil(), signalled()];
    answers.extend((0..GONE_CHECKS).map(|_| running_basil()));
    let (result, _) = stopping(answers).await;
    assert_eq!(
        result,
        Err(AppsError::Failed("the app is still running".into()))
    );
}

#[tokio::test]
async fn a_launch_brings_the_link_and_gives_the_process() {
    let token = dictionary([("processToken", process(PID, "/Basil.app/Basil"))]);
    let (stream, talk) = phone(vec![output(token.into())]);
    let url = "https://example.com/a";
    let pid = ask_to_launch(stream, APP, Some(url)).await;
    assert_eq!(pid, Ok(Some(4321)));
    let asked = talk.await.unwrap();
    assert_eq!(features(&asked), ["launchapplication"]);
    let request = launch_request(APP, Some(url));
    assert_eq!(asked[0]["CoreDevice.input"], Value::Dictionary(request));
}

/// Everything that is logged, whatever its level.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<String>>);

impl Visit for Log {
    fn record_debug(&mut self, _: &Field, value: &dyn std::fmt::Debug) {
        self.0.lock().unwrap().push_str(&format!("{value:?}\n"));
    }
}

impl Subscriber for Log {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn event(&self, event: &Event<'_>) {
        event.record(&mut self.clone());
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[tokio::test]
async fn a_refused_link_reaches_the_agent_but_not_the_log() {
    let secret = "https://example.com/reset?token=1234";
    let why = format!("The app cannot open {secret}");
    let words = dictionary([("NSLocalizedDescription", why.clone().into())]);
    let error = dictionary([("userInfo", words.into())]);
    let answer = dictionary([("CoreDevice.error", error.into())]);
    let (stream, _talk) = phone(vec![answer.into()]);

    let log = Log::default();
    let _guard = tracing::subscriber::set_default(log.clone());
    let refused = ask_to_launch(stream, APP, Some(secret)).await;
    assert_eq!(refused, Err(AppsError::Refused(why)));
    tracing::warn!("listening");
    let log = log.0.lock().unwrap();
    assert!(log.contains("listening"));
    assert!(!log.contains("token=1234"), "{log}");
}
