use tokio::time::sleep;

use super::*;

const APP: &str = "com.example.basil";

fn report(id: &str) -> String {
    let head = format!(r#"{{"bundleID":"{id}","bug_type":"309"}}"#);
    let body = r#"{
        "captureTime": "2026-01-02 03:04:05.6789 +0800",
        "exception": {"type": "EXC_CRASH", "signal": "SIGABRT"},
        "faultingThread": 0,
        "threads": [{"frames": [{"imageIndex": 0, "imageOffset": 1, "symbol": "pay()", "symbolLocation": 2}]}],
        "usedImages": [{"name": "Basil", "base": 4096}]
    }"#;
    format!("{head}\n{body}")
}

#[test]
fn a_report_has_time_reason_and_stack() {
    let expected = Crash {
        time: "2026-01-02 03:04:05.6789 +0800".into(),
        reason: "EXC_CRASH (SIGABRT)".into(),
        stack: vec!["Basil pay() + 2".into()],
    };
    assert_eq!(crash_of(APP, &report(APP)), Some(expected));
}

#[test]
fn a_report_of_another_app_with_the_same_process_name_is_left_out() {
    assert_eq!(crash_of(APP, &report("com.example.other")), None);
    assert_eq!(crash_of(APP, &report("com.example.basil.widget")), None);
    assert_eq!(crash_of(APP, "not a report"), None);
}

#[test]
fn only_reports_of_this_process_are_read_newest_first() {
    let names = [
        ".",
        "..",
        "Basil-2026-01-02-030405.ips",
        "Basil-2026-01-10-000000.ips",
        "Basil-2025-12-31-235959.ips.synced",
        "Basil-2026-01-02-030405.000.ips",
        "Basil-2026-01-02-030406.txt",
        "Basil Pro-2026-01-11-000000.ips",
        "Basil-Pro-2026-01-11-000000.ips",
        "Basil.cpu_resource-2026-01-11-000000.ips",
        "BasilWidget-2026-01-11-000000.ips",
        "JetsamEvent-2026-01-11-000000.ips",
        "Basil-2026",
        "Basil",
        "Basil-二月-01-11-000000.ips",
    ];
    let names = names.map(String::from).to_vec();
    assert_eq!(
        newest_first(names.clone(), "Basil"),
        [
            "Basil-2026-01-10-000000.ips",
            "Basil-2026-01-02-030405.ips",
            "Basil-2026-01-02-030405.000.ips",
            "Basil-2025-12-31-235959.ips.synced",
        ]
    );
    // An app that did not crash, and one whose process is not known.
    assert!(newest_first(names.clone(), "Mint").is_empty());
    assert!(newest_first(names, "").is_empty());
}

/// `count` names of reports from one day, newest first.
fn history(day: u32, count: u32) -> Vec<String> {
    let minutes = (0..count).rev();
    let name = |minute| format!("Runner-2026-01-{day:02}-03{minute:02}00.ips");
    minutes.map(name).collect()
}

type Answer = fn(&str) -> Result<Vec<u8>, AppsError>;

struct Files {
    answer: Answer,
    takes: Duration,
    read: Vec<String>,
}

fn files(answer: Answer) -> Files {
    Files {
        answer,
        takes: Duration::ZERO,
        read: Vec::new(),
    }
}

impl Reports for Files {
    async fn report(&mut self, name: &str) -> Result<Vec<u8>, AppsError> {
        sleep(self.takes).await;
        self.read.push(name.to_owned());
        (self.answer)(name)
    }
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(1)
}

#[tokio::test]
async fn newer_reports_of_a_namesake_do_not_hide_those_of_this_app() {
    // Every Flutter app is called Runner.
    let mut names = history(3, 40);
    names.extend(history(2, 1));
    let mut files = files(|name| {
        let of_other = name.starts_with("Runner-2026-01-03");
        let id = if of_other { "com.example.other" } else { APP };
        Ok(report(id).into_bytes())
    });
    let names = newest_first(names, "Runner");
    let found = of_app(APP, names, &mut files, soon()).await;
    assert_eq!(found.unwrap().len(), 1);
}

#[tokio::test]
async fn a_long_history_ends_with_the_newest_ten() {
    let mut files = files(|_| Ok(report(APP).into_bytes()));
    let found = of_app(APP, history(2, 40), &mut files, soon()).await;
    assert_eq!(found.unwrap().len(), 10);
    assert_eq!(files.read, history(2, 40)[..10]);
}

#[tokio::test(start_paused = true)]
async fn too_little_time_is_never_taken_for_no_crash() {
    let takes = Duration::from_millis(300);
    let mut of_other = Files {
        takes,
        ..files(|_| Ok(report("com.example.other").into_bytes()))
    };
    let begun = Instant::now();
    let none = of_app(APP, history(2, 40), &mut of_other, soon()).await;
    assert_eq!(none, Err(AppsError::Failed(NO_TIME.into())));
    assert_eq!(begun.elapsed(), Duration::from_secs(1));

    // Better the newest ones than nothing.
    let mut own = Files {
        takes,
        ..files(|_| Ok(report(APP).into_bytes()))
    };
    let some = of_app(APP, history(2, 40), &mut own, soon()).await;
    assert_eq!(some.unwrap().len(), 3);
}

#[tokio::test]
async fn reports_that_cannot_be_read_are_never_taken_for_no_crash() {
    let mut broken = files(|_| Err(AppsError::NotConnected));
    let none = of_app(APP, history(2, 3), &mut broken, soon()).await;
    assert_eq!(none, Err(AppsError::NotConnected));

    let mut half_broken = files(|name| match name.ends_with("030000.ips") {
        true => Ok(report(APP).into_bytes()),
        false => Err(AppsError::Failed("I/O error".into())),
    });
    let found = of_app(APP, history(2, 3), &mut half_broken, soon()).await;
    let [newest, old] = found.unwrap().try_into().unwrap();
    assert_eq!(newest.time, "Runner-2026-01-02-030200.ips");
    assert!(newest.reason.contains("I/O error"), "{newest:?}");
    assert!(newest.reason.contains("could not be read"), "{newest:?}");
    assert_eq!(Some(old), crash_of(APP, &report(APP)));
}

/// The phone may still be writing it.
#[tokio::test]
async fn a_newest_report_that_ends_in_the_middle_is_not_passed_over() {
    fn cut(id: &str) -> Result<Vec<u8>, AppsError> {
        Ok(report(id).into_bytes()[..200].to_vec())
    }
    let mut first_cut = files(|name| match name.ends_with("030200.ips") {
        true => cut(APP),
        false => Ok(report(APP).into_bytes()),
    });
    let found = of_app(APP, history(2, 3), &mut first_cut, soon()).await;
    let [newest, _, _] = found.unwrap().try_into().unwrap();
    assert_eq!(newest.time, "Runner-2026-01-02-030200.ips");
    assert!(newest.reason.contains("in the middle"), "{newest:?}");

    let mut only_cut = files(|_| cut(APP));
    let none = of_app(APP, history(2, 3), &mut only_cut, soon()).await;
    assert_eq!(none, Err(AppsError::Failed(CUT_OFF.into())));

    // It has said by then whose it is.
    let mut of_other = files(|_| cut("com.example.other"));
    let none = of_app(APP, history(2, 3), &mut of_other, soon()).await;
    assert_eq!(none, Ok(Vec::new()));
}

/// The newest one can be read, so nobody looks for the cause in the wrong one.
#[tokio::test]
async fn an_older_report_that_cannot_be_read_does_not_matter() {
    let mut files = files(|name| match name.ends_with("030200.ips") {
        true => Ok(report(APP).into_bytes()),
        false => Err(AppsError::Failed("I/O error".into())),
    });
    let found = of_app(APP, history(2, 3), &mut files, soon()).await;
    assert_eq!(found.unwrap(), [crash_of(APP, &report(APP)).unwrap()]);
}

#[tokio::test]
async fn no_report_and_reports_that_went_away_mean_no_crash() {
    let mut gone = files(|_| Ok(Vec::new()));
    for names in [Vec::new(), history(2, 3)] {
        let none = of_app(APP, names, &mut gone, soon()).await;
        assert_eq!(none, Ok(Vec::new()));
    }
}
