use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::time::timeout;

use super::*;

pub const PID: u32 = 4321;
const PROGRAM: &str = "/private/var/Basil.app/Basil";

/// A packet as the phone builds it.
pub fn packet(pid: u32, level: u8, message: &str, label: Option<(&str, &str)>) -> Vec<u8> {
    packet_of(PROGRAM, pid, level, message, label)
}

fn packet_of(
    library: &str,
    pid: u32,
    level: u8,
    message: &str,
    label: Option<(&str, &str)>,
) -> Vec<u8> {
    let ended = |text: &str| [text.as_bytes(), &[0]].concat();
    let library = ended(library);
    let (subsystem, category) = match label {
        Some((subsystem, category)) => (ended(subsystem), ended(category)),
        None => Default::default(),
    };
    let message = ended(message);
    let mut packet = vec![0xAA; at::TEXTS];
    let mut put = |at: usize, bytes: &[u8]| packet[at..at + bytes.len()].copy_from_slice(bytes);
    put(at::PID, &pid.to_le_bytes());
    put(at::SECONDS, &1_767_294_245_u32.to_le_bytes());
    put(at::MICROS, &678_900_u32.to_le_bytes());
    put(at::LEVEL, &[level]);
    put(at::LIBRARY_SIZE, &(library.len() as u16).to_le_bytes());
    put(at::MESSAGE_SIZE, &(message.len() as u16).to_le_bytes());
    put(at::SUBSYSTEM_SIZE, &(subsystem.len() as u32).to_le_bytes());
    put(at::CATEGORY_SIZE, &(category.len() as u32).to_le_bytes());
    let texts = [ended(PROGRAM), library, message, subsystem, category];
    packet.extend(texts.concat());
    packet
}

pub fn framed(packet: &[u8]) -> Vec<u8> {
    let size = (packet.len() as u32).to_le_bytes();
    [&[LOG_PACKET], &size[..], packet].concat()
}

fn answer(status: &str) -> Vec<u8> {
    let mut answer = Dictionary::new();
    answer.insert("Status".into(), status.into());
    let mut body = Vec::new();
    plist::to_writer_binary(&mut body, &answer).unwrap();
    let size = (body.len() as u32).to_be_bytes();
    [&[1], &size[..], &body].concat()
}

/// The question that arrived at the phone, and what came of the answer.
async fn asked(status: &str) -> (Dictionary, Result<(TraceRelay, DuplexStream), IdeviceError>) {
    let (mac, mut phone) = tokio::io::duplex(1 << 16);
    let relay = TraceRelay::from_stream(Idevice::new(Box::new(mac), "test"));
    let following = tokio::spawn(async { relay.await?.follow(PID).await });
    let mut question = vec![0; phone.read_u32().await.unwrap() as usize];
    phone.read_exact(&mut question).await.unwrap();
    phone.write_all(&answer(status)).await.unwrap();
    let relay = following.await.unwrap();
    let question = plist::from_bytes(&question).unwrap();
    (question, relay.map(|relay| (relay, phone)))
}

/// A relay that follows `PID`, and the end of the phone.
pub async fn relay() -> (TraceRelay, DuplexStream) {
    asked("RequestSuccessful").await.1.unwrap()
}

#[test]
fn a_line_has_its_time_level_and_text() {
    let packet = packet(
        PID,
        0x10,
        "the basket is empty",
        Some(("com.example.basil", "shop")),
    );
    let expected = LogLine {
        time: "2026-01-01T19:04:05.678Z".into(),
        level: "E".into(),
        text: "[com.example.basil:shop] the basket is empty".into(),
    };
    assert_eq!(read_line(&packet), Some((PID, expected)));
}

#[test]
fn a_line_without_a_label_is_only_its_text() {
    let levels = [(0, "N"), (1, "I"), (2, "D"), (0x11, "F"), (99, "99")];
    for (level, name) in levels {
        let (_, line) = read_line(&packet(PID, level, "你好 🌿\n", None)).unwrap();
        assert_eq!((line.level.as_str(), line.text.as_str()), (name, "你好 🌿"));
    }
}

/// On an iPhone 14 Plus, 24291 of 24292 lines were not from the app, in half a minute.
#[test]
fn what_the_libraries_of_ios_write_is_left_out() {
    const FOUNDATION: &str = "/System/Library/Frameworks/Foundation.framework/Foundation";
    const D: u8 = 2;
    const E: u8 = 0x10;
    let cases = [
        ("/private/var/Basil.app/Basil.debug.dylib", D, true),
        (
            "/private/var/Basil.app/Frameworks/Shop.framework/Shop",
            D,
            true,
        ),
        // Where NSLog is.
        (FOUNDATION, 0, true),
        (
            "/System/Library/PrivateFrameworks/UIKitCore.framework/UIKitCore",
            E,
            false,
        ),
        (
            "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
            D,
            false,
        ),
        (
            "/System/Library/PrivateFrameworks/UIKitCore.framework/UIKitCore",
            FAULT,
            true,
        ),
        ("/private/var/Basil.apple/Other", 0, false),
    ];
    for (library, level, is_kept) in cases {
        let line = read_line(&packet_of(library, PID, level, "text", None));
        assert_eq!(line.is_some(), is_kept, "{library} {level}");
    }
    let labelled = packet_of(FOUNDATION, PID, D, "text", Some(("org.example", "items")));
    assert_eq!(read_line(&labelled), None);
}

#[test]
fn an_empty_line_is_left_out_and_a_long_one_is_cut() {
    assert_eq!(read_line(&packet(PID, 0, "", None)), None);
    let (_, line) = read_line(&packet(PID, 0, &"长".repeat(5000), None)).unwrap();
    assert_eq!(line.text.chars().count(), 4003);
}

/// The helper shows the first 1000 letters, and it only knows a secret that is whole.
#[test]
fn a_secret_that_begins_where_a_line_is_still_shown_is_whole() {
    let secret = "hunter2-Zebra ".repeat(200);
    let message = format!("{}{secret}and more", "a ".repeat(495));
    let (_, line) = read_line(&packet(PID, 0, &message, None)).unwrap();
    assert!(line.text.contains(&secret), "{}", line.text);
}

#[test]
fn a_damaged_packet_is_no_line_and_no_panic() {
    let whole = packet(PID, 0, "text", Some(("a", "b")));
    for size in 0..whole.len() {
        let _ = read_line(&whole[..size]);
    }
    let sizes = [
        at::LIBRARY_SIZE,
        at::MESSAGE_SIZE,
        at::SUBSYSTEM_SIZE,
        at::CATEGORY_SIZE,
    ];
    for at in sizes {
        for size in [0_u16, 0xffff] {
            let mut packet = whole.clone();
            packet[at..at + 2].copy_from_slice(&size.to_le_bytes());
            let _ = read_line(&packet);
        }
    }
    assert_eq!(read_line(&whole[..at::TEXTS + 3]), None);
}

#[tokio::test]
async fn the_phone_is_asked_for_one_process() {
    let (question, relay) = asked("RequestSuccessful").await;
    let pid = question.get("Pid").and_then(Value::as_signed_integer);
    let request = question.get("Request").and_then(Value::as_string);
    assert_eq!((request, pid), (Some("StartActivity"), Some(PID.into())));
    assert!(relay.is_ok());
    assert!(asked("RequestFailed").await.1.is_err());
}

#[tokio::test]
async fn lines_of_other_processes_never_get_through() {
    let (mut relay, mut phone) = relay().await;
    for (pid, message) in [(PID + 1, "a secret"), (PID, "mine")] {
        let packet = framed(&packet(pid, 0, message, None));
        phone.write_all(&packet).await.unwrap();
    }
    assert_eq!(relay.next().await.unwrap(), None);
    assert_eq!(relay.next().await.unwrap().unwrap().text, "mine");
}

#[tokio::test]
async fn the_relay_ends_with_the_connection_or_with_nonsense() {
    let (mut closed, phone) = relay().await;
    drop(phone);
    assert!(closed.next().await.is_err());

    for nonsense in [vec![9], vec![LOG_PACKET, 0xff, 0xff, 0xff, 0xff]] {
        let (mut relay, mut phone) = relay().await;
        phone.write_all(&nonsense).await.unwrap();
        let next = timeout(Duration::from_secs(5), relay.next()).await;
        assert!(next.expect("no waiting for 4 GB").is_err());
    }
}
