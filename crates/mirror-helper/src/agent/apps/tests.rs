//! What the simulated phone cannot show. tests/apps.rs has the rest.

use std::future::{pending, ready};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mirror_input::*;
use tokio::time::Instant;

use super::super::typing::secret::Secrets;
use super::*;

const RUNNER: &str = "com.francize.agent-mobile.runner.uitests.xctrunner";
/// Have no icon.
const SYNC: &str = "com.example.sync";
const PART: &str = "com.example.part";

const NOTES: &str = "com.example.notes";

/// Shows the Runner in its list, and somebody never answers its questions. `PART` came with it.
#[derive(Default)]
struct Phone {
    /// Then it answers nothing in time.
    slow: bool,
    /// How often it was asked for all apps.
    lists: AtomicUsize,
    /// What `SYNC` writes to its log, why it crashed, and the output of every command.
    says: Option<String>,
}

static PHONE: Phone = Phone {
    slow: false,
    lists: AtomicUsize::new(0),
    says: None,
};

impl Phone {
    fn answer<'a, T: Send + 'a>(&self, in_time: Result<T, AppsError>) -> mirror_input::Done<'a, T> {
        answer(if self.slow {
            Err(AppsError::Timeout)
        } else {
            in_time
        })
    }
}

fn app(name: &str, id: &str) -> AppInfo {
    AppInfo {
        name: name.into(),
        id: id.into(),
        version: None,
        system: id == PART,
    }
}

fn answer<'a, T: Send + 'a>(answer: Result<T, AppsError>) -> mirror_input::Done<'a, T> {
    Box::pin(ready(answer))
}

impl Apps for Phone {
    fn list(&self) -> mirror_input::Done<'_, Vec<AppInfo>> {
        self.lists.fetch_add(1, Ordering::Relaxed);
        self.answer(Ok(vec![app("Agent-Runner", RUNNER), app("Notes", NOTES)]))
    }
    fn find<'a>(&'a self, id: &'a str) -> mirror_input::Done<'a, Option<AppInfo>> {
        let is_there = [SYNC, PART, RUNNER, NOTES].contains(&id);
        self.answer(Ok(is_there.then(|| app(id, id))))
    }
    fn open<'a>(&'a self, _: &'a str) -> mirror_input::Done<'a, ()> {
        self.answer(Err(AppsError::Unsupported))
    }
    fn stop<'a>(&'a self, _: &'a str) -> mirror_input::Done<'a, ()> {
        panic!("nothing may be stopped here")
    }
    fn open_url<'a>(&'a self, _: &'a str, _: Option<&'a str>) -> mirror_input::Done<'a, ()> {
        answer(Err(AppsError::Unsupported))
    }
    fn inspect<'a>(&'a self, _: &'a Path) -> mirror_input::Done<'a, Package> {
        self.answer(Ok(Package {
            name: "Sync".into(),
            id: SYNC.into(),
            version: None,
        }))
    }
    fn install<'a>(&'a self, _: &'a Path) -> mirror_input::Done<'a, ()> {
        Box::pin(pending())
    }
    fn uninstall<'a>(&'a self, _: &'a str) -> mirror_input::Done<'a, ()> {
        answer(Err(AppsError::NotConnected))
    }
    fn logs<'a>(&'a self, _: &'a str, _: Duration) -> mirror_input::Done<'a, Logs> {
        self.answer(Ok(Logs {
            lines: self.says.as_deref().map(line).into_iter().collect(),
            complete: true,
        }))
    }
    fn logs_note(&self) -> Option<&'static str> {
        Some("Only what was written since open_app.")
    }
    fn crashes<'a>(&'a self, _: &'a str) -> mirror_input::Done<'a, Vec<Crash>> {
        self.answer(Ok(self.says.as_deref().map(crash).into_iter().collect()))
    }
    fn push<'a>(&'a self, _: &'a Path, _: &'a str) -> mirror_input::Done<'a, bool> {
        answer(Err(AppsError::Unsupported))
    }
    fn pull<'a>(&'a self, _: &'a str, _: &'a Path) -> mirror_input::Done<'a, ()> {
        self.answer(Err(AppsError::Unsupported))
    }
    fn shell<'a>(&'a self, _: &'a str) -> mirror_input::Done<'a, ShellResult> {
        answer(match &self.says {
            Some(output) => Ok(ShellResult {
                code: 0,
                output: output.clone(),
                complete: false,
            }),
            None => Err(AppsError::Timeout),
        })
    }
}

fn line(text: &str) -> LogLine {
    LogLine {
        time: "10:00:01.250".into(),
        level: "I".into(),
        text: text.into(),
    }
}

fn crash(reason: &str) -> Crash {
    Crash {
        time: "10:00:01".into(),
        reason: reason.into(),
        stack: vec![reason.into()],
    }
}

async fn agreed(tool: &str, args: Value) -> Outcome {
    run_agreed(tool.into(), args, Arc::new(Phone::default())).await
}

#[tokio::test]
async fn the_runner_is_refused_by_its_name_too() {
    let refused = pick::find_to_end(&PHONE, "Agent-Runner").await.unwrap_err();
    assert_eq!(refused.code, "INVALID_ARGUMENT");
    assert!(refused.message.contains("Runner of AgentMobile"));
    // It is there, and everything else about it is allowed.
    assert_eq!(pick::find(&PHONE, "Agent-Runner").await.unwrap().id, RUNNER);
}

#[tokio::test]
async fn an_app_without_an_icon_is_found_by_its_id() {
    let reading = logs::Reading::parse(json!({"app": SYNC})).unwrap();
    let secrets = &Secrets::default();
    let text = logs::read(reading, &PHONE, secrets).await.unwrap().text;
    assert!(text.contains("“com.example.sync” wrote nothing"), "{text}");
    assert!(text.ends_with("since open_app."), "{text}");
    let missing = pick::find(&PHONE, "com.example.other").await.unwrap_err();
    assert_eq!(missing.code, "NOT_FOUND");
}

/// All apps with their names take a phone some seconds.
#[tokio::test]
async fn only_a_name_needs_the_list_of_all_apps() {
    for (wanted, lists) in [
        (NOTES, 0),
        (SYNC, 0),
        ("Notes", 1),
        ("com.example.other", 1),
        ("Example.com", 1),
    ] {
        let phone = Phone::default();
        let _ = pick::find(&phone, wanted).await;
        let _ = pick::find_to_end(&phone, wanted).await;
        assert_eq!(phone.lists.into_inner(), 2 * lists, "{wanted}");
    }
}

/// The phone tells the name of an app only in the list, and a person does not know its id.
#[tokio::test]
async fn a_person_is_asked_about_the_name_of_an_app() {
    let asked = tools::read(json!({"name": NOTES})).unwrap();
    let asked = package::inspect(asked, &PHONE).await.unwrap();
    assert_eq!(
        (&asked.ok["name"], &asked.ok["id"]),
        (&json!("Notes"), &json!(NOTES))
    );
}

/// Whoever reads that it may have been done looks for an effect of a mere question.
#[tokio::test]
async fn a_slow_answer_to_a_question_did_nothing_to_the_phone() {
    let slow = &Phone {
        slow: true,
        ..Phone::default()
    };
    let secrets = &Secrets::default();
    let since = logs::Reading::parse(json!({"app": SYNC})).unwrap();
    let crashed = tools::read(json!({"app": SYNC})).unwrap();
    let removed = tools::read(json!({"name": SYNC})).unwrap();
    let installed = tools::read(json!({"path": "/a.apk"})).unwrap();
    let copied = tools::read(json!({"from": "/sdcard/a", "to": std::env::temp_dir().join("a")}));
    let asked = [
        list(slow).await,
        logs::read(since, slow, secrets).await,
        logs::crashes(crashed, slow, secrets).await,
        package::inspect(removed, slow).await,
        package::inspect(installed, slow).await,
        files::pull(copied.unwrap(), slow).await,
    ];
    for asked in asked {
        let error = asked.unwrap_err();
        assert_eq!(error.code, "TIMEOUT");
        assert!(error.message.contains("Nothing was changed"), "{error:?}");
    }
}

/// Before a person is asked about it.
#[tokio::test]
async fn a_part_of_the_system_without_an_icon_is_not_removed() {
    let asked = tools::read(json!({"name": PART})).unwrap();
    let asked = package::inspect(asked, &PHONE).await;
    let removed = agreed("uninstall_app", json!({"id": PART})).await;
    for refused in [asked, removed] {
        let refused = refused.unwrap_err();
        assert_eq!(refused.code, "INVALID_ARGUMENT");
        assert!(refused.message.contains("came with the phone"));
    }
}

#[test]
fn what_may_have_been_done_is_not_to_be_sent_again() {
    let told = sent(&AppsError::Failed("unexpected response from device".into()));
    assert_eq!(told.code, "UNKNOWN_OUTCOME");
    assert!(told.message.contains("unexpected response from device"));
    assert!(!told.message.contains("Try again"), "{}", told.message);
    // This is known before anything is sent.
    let untrusted = "The phone does not trust this Mac. Ask the person to pair it.";
    let told = sent(&AppsError::Failed(untrusted.into()));
    assert_eq!(
        (&*told.code, &*told.message),
        ("PHONE_NOT_READY", untrusted)
    );
}

#[tokio::test(start_paused = true)]
async fn an_installation_that_nobody_confirms_ends() {
    let began = Instant::now();
    let error = agreed("install_app", json!({"path": "/a.apk"})).await;
    assert_eq!(error.unwrap_err().code, "TIMEOUT");
    assert_eq!(began.elapsed(), Duration::from_secs(600));
}

#[tokio::test]
async fn a_phone_that_goes_away_leaves_the_outcome_open() {
    let error = agreed("uninstall_app", json!({"id": SYNC})).await;
    assert_eq!(error.unwrap_err().code, "UNKNOWN_OUTCOME");
}

#[tokio::test]
async fn a_command_that_takes_too_long_says_that_it_was_ended() {
    let error = files::shell("sleep 99", &PHONE, &Secrets::default())
        .await
        .unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    assert!(error.message.contains("was ended"));
}

/// Whatever is left of it would not be recognized as a secret any more.
#[tokio::test]
async fn a_secret_at_the_end_of_what_fits_does_not_show_its_beginning() {
    let secrets = &Secrets::default();
    secrets.add("hunter2-Zebra");
    let app = || json!({"app": SYNC});
    let long = |secret: &str| Phone {
        says: Some(format!("{}{secret}", "a ".repeat(495))),
        ..Phone::default()
    };
    let phone = &long("Hunter2-Zebra and more");
    let since = logs::Reading::parse(app()).unwrap();
    let crashed = tools::read(app()).unwrap();
    // The phone itself has cut this one.
    let half = &long("Hunter2-Ze");
    let told = [
        logs::read(since, phone, secrets).await,
        logs::crashes(crashed, phone, secrets).await,
        files::shell("cat form", half, secrets).await,
        files::shell("cat form", phone, secrets).await,
    ];
    for told in told {
        let told = secrets.strike(told).unwrap();
        for shown in [told.text, told.ok.to_string()] {
            assert!(!shown.to_lowercase().contains("hunt"), "{shown}");
            assert!(shown.contains("a a •••"), "{shown}");
        }
    }
}
