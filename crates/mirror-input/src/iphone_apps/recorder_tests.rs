use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::time::sleep;

use super::*;
use crate::iphone_apps::trace::tests::{PID, framed, packet, relay};

const APP: &str = "com.example.basil";
const HOUR: Duration = Duration::from_secs(3600);

async fn write(phone: &mut DuplexStream, message: &str) {
    let packet = framed(&packet(PID, 0, message, None));
    phone.write_all(&packet).await.unwrap();
}

async fn texts(recorder: &Recorder, id: &str, count: usize) -> Vec<String> {
    for _ in 0..500 {
        let logs = recorder.recent(id, HOUR).expect("a recording");
        if logs.lines.len() >= count {
            return logs.lines.into_iter().map(|line| line.text).collect();
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("the lines did not arrive");
}

#[tokio::test]
async fn lines_are_kept_until_somebody_asks() {
    let recorder = Recorder::default();
    assert_eq!(recorder.recent(APP, HOUR), None);
    let (relay, mut phone) = relay().await;
    recorder.record(APP, PID, relay);
    write(&mut phone, "one").await;
    write(&mut phone, "two").await;
    assert_eq!(texts(&recorder, APP, 2).await, ["one", "two"]);
    assert!(recorder.follows(APP, PID));
    assert!(!recorder.follows(APP, PID + 1));
    assert!(!recorder.follows("com.example.other", PID));
    assert_eq!(recorder.recent("com.example.other", HOUR), None);
}

#[tokio::test]
async fn what_an_app_wrote_before_it_crashed_stays() {
    let recorder = Recorder::default();
    let (first, mut phone) = relay().await;
    recorder.record(APP, PID, first);
    write(&mut phone, "before").await;
    texts(&recorder, APP, 1).await;
    drop(phone);
    while recorder.follows(APP, PID) {
        sleep(Duration::from_millis(5)).await;
    }
    let logs = recorder.recent(APP, HOUR).unwrap();
    assert_eq!((logs.lines.len(), logs.complete), (1, false));

    let (second, mut phone) = relay().await;
    recorder.record(APP, PID + 1, second);
    write(&mut phone, "after").await;
    // The relay itself only lets its own process through.
    assert_eq!(texts(&recorder, APP, 2).await, ["before", "after"]);
}

/// `open_app` and `read_logs` may both start to listen before one of them hears anything.
#[tokio::test]
async fn a_second_relay_of_the_same_process_is_not_needed() {
    let recorder = Recorder::default();
    let (first, mut phone) = relay().await;
    recorder.record(APP, PID, first);
    write(&mut phone, "one").await;
    texts(&recorder, APP, 1).await;

    let (second, mut other) = relay().await;
    recorder.record(APP, PID, second);
    for phone in [&mut phone, &mut other] {
        // The one that nobody listens to is closed.
        let packet = framed(&packet(PID, 0, "two", None));
        let _ = phone.write_all(&packet).await;
    }
    write(&mut phone, "three").await;
    assert_eq!(texts(&recorder, APP, 3).await, ["one", "two", "three"]);
}

#[tokio::test]
async fn only_the_last_few_apps_are_recorded() {
    let recorder = Recorder::default();
    let mut phones = Vec::new();
    for app in 0..=MAX_APPS {
        let (relay, phone) = relay().await;
        recorder.record(&app.to_string(), PID, relay);
        phones.push(phone);
    }
    assert!(!recorder.follows("0", PID));
    assert_eq!(recorder.recent("0", HOUR), None);
    assert!((1..=MAX_APPS).all(|app| recorder.follows(&app.to_string(), PID)));
}

#[tokio::test]
async fn nobody_listens_after_the_recorder_is_gone() {
    let recorder = Recorder::default();
    let (relay, mut phone) = relay().await;
    recorder.record(APP, PID, relay);
    drop(recorder);
    let packet = framed(&packet(PID, 0, "late", None));
    for _ in 0..500 {
        if phone.write_all(&packet).await.is_err() {
            return;
        }
        sleep(Duration::from_millis(5)).await;
    }
    panic!("the connection stayed open");
}

fn line(text: &str) -> LogLine {
    LogLine {
        time: String::new(),
        level: "N".into(),
        text: text.into(),
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_asked_time_counts_and_a_gap_is_told() {
    let start = Instant::now();
    let second = Duration::from_secs(1);
    let mut shelf = Shelf {
        whole_since: Some(start),
        ..Default::default()
    };
    for age in [0, 5, 9] {
        shelf.put(line(&age.to_string()), start + second * age);
    }
    let now = start + second * 10;
    let logs = shelf.recent(second * 6, now);
    let texts: Vec<_> = logs.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["5", "9"]);
    assert!(logs.complete);
    // Nobody listened 60 s ago.
    let logs = shelf.recent(second * 60, now);
    assert_eq!((logs.lines.len(), logs.complete), (3, false));
}

#[tokio::test(start_paused = true)]
async fn a_talkative_app_loses_its_oldest_lines_and_that_is_told() {
    let start = Instant::now();
    let tick = Duration::from_millis(1);
    let mut shelf = Shelf {
        whole_since: Some(start),
        ..Default::default()
    };
    let count = MAX_LINES as u32 + 100;
    for number in 0..count {
        shelf.put(line(&number.to_string()), start + tick * number);
    }
    let now = start + tick * count;
    let all = shelf.recent(HOUR, now);
    assert_eq!((all.lines.len(), all.complete), (MAX_LINES, false));
    assert_eq!(all.lines[0].text, "100");
    assert!(shelf.recent(tick * 50, now).complete);
}
