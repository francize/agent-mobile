//! The apps and files of the phone, as an outside agent reaches them. An iPhone and an Android
//! phone, both simulated: docs/development.md says what is on them.

mod common;

use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

const IPHONE: &str = "";
const ANDROID: &str = "platform=android";
const BOTH: [&str; 2] = [IPHONE, ANDROID];

/// Control ready, and an agent with the grant 7.
fn phone(words: &str, level: &str) -> Helper {
    connected(Helper::simulating(words), words, level)
}

fn connected(mut helper: Helper, words: &str, level: &str) -> Helper {
    helper.wait_type("skydive.account");
    helper.send(json!({"t": "geometry", "w": 1206, "h": 2622}));
    let udid = if is_android(words) {
        "DROID-0001"
    } else {
        "demo"
    };
    helper.send(json!({"t": "connect", "udid": udid}));
    helper.wait(|e| *e == control("ready"));
    helper.start_agent(7, level);
    helper
}

fn is_android(words: &str) -> bool {
    words.contains(ANDROID)
}

/// A call and its result, with the grant 7.
fn ask(helper: &mut Helper, tool: &str, args: Value) -> Value {
    ask_as(helper, 7, tool, args)
}

fn ask_as(helper: &mut Helper, grant: u64, tool: &str, args: Value) -> Value {
    const ID: u64 = 1000;
    helper.call(grant, ID, tool, args);
    helper.result(ID)
}

fn code(result: &Value) -> &str {
    result["error"]["code"].as_str().unwrap_or("ok")
}

/// What the agent reads.
fn text(result: &Value) -> &str {
    let read = result["text"].as_str();
    read.or(result["error"]["message"].as_str()).unwrap()
}

fn assert_says(result: &Value, words: &[&str]) {
    for word in words {
        assert!(text(result).contains(word), "{word:?} in {result:#}");
    }
}

fn front(helper: &mut Helper, grant: u64) -> Value {
    ask_as(helper, grant, "observe", json!({}))["ok"]["app"]["name"].clone()
}

/// A file on this Mac that goes away with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = format!("agent-mobile-apps-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    /// An installer for the simulated phone.
    fn package(&self, words: &str, file: &str, lines: &str) -> PathBuf {
        let ending = if is_android(words) { "apk" } else { "ipa" };
        self.file(&format!("{file}.{ending}"), lines)
    }

    fn basil(&self, words: &str) -> PathBuf {
        let lines = "name=Basil\nid=com.example.basil\nversion=1.2\n";
        self.package(words, "basil", lines)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// Which app

#[test]
fn every_app_has_a_line_with_its_name_and_id() {
    for words in BOTH {
        let mut helper = phone(words, "view");
        let apps = ask(&mut helper, "list_apps", json!({}));
        let lines: Vec<&str> = text(&apps).lines().collect();
        let expected = [
            "3 apps",
            "Demo (com.example.demo) 1.0",
            "Settings (com.example.settings) 1.0 system",
            "Shop (com.example.shop) 1.0",
        ];
        assert_eq!(lines, expected);
        assert_eq!(apps["ok"][0]["id"], "com.example.demo");
    }
}

#[test]
fn a_name_that_is_not_the_same_opens_and_stops_nothing() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        for (tool, key) in [
            ("open_app", "name"),
            ("stop_app", "name"),
            ("read_logs", "app"),
            ("crash_logs", "app"),
            ("inspect_app", "name"),
        ] {
            let result = ask(&mut helper, tool, json!({key: "demo"}));
            assert_eq!(code(&result), "NOT_FOUND", "{tool}");
            let candidates = &result["error"]["data"]["candidates"];
            let demo = json!([{"name": "Demo", "id": "com.example.demo"}]);
            assert_eq!(*candidates, demo, "{tool}");
        }
        assert_eq!(front(&mut helper, 7), Value::Null);
        let result = ask(&mut helper, "open_app", json!({"name": "Zebra 9"}));
        assert_eq!(code(&result), "NOT_FOUND");
        assert_says(&result, &["list_apps"]);
    }
}

#[test]
fn apps_with_the_same_name_are_told_apart_by_their_ids() {
    for words in BOTH {
        let folder = Folder::new("twins");
        let mut helper = phone(words, "act");
        let twin = folder.package(words, "twin", "name=Demo\nid=com.example.twin\n");
        ask(&mut helper, "install_app", json!({"path": twin}));
        for tool in ["open_app", "stop_app", "inspect_app"] {
            let result = ask(&mut helper, tool, json!({"name": "Demo"}));
            assert_eq!(code(&result), "AMBIGUOUS", "{tool}");
            let candidates = result["error"]["data"]["candidates"].as_array().unwrap();
            let ids: Vec<&Value> = candidates.iter().map(|one| &one["id"]).collect();
            assert_eq!(ids, ["com.example.demo", "com.example.twin"], "{tool}");
        }
        assert_eq!(front(&mut helper, 7), Value::Null);
        ask(&mut helper, "open_app", json!({"name": "com.example.twin"}));
        let seen = ask(&mut helper, "observe", json!({}));
        assert_eq!(seen["ok"]["app"]["id"], "com.example.twin");
    }
}

#[test]
fn a_name_in_other_letters_is_the_first_candidate() {
    for words in BOTH {
        let folder = Folder::new("mail");
        let mut helper = phone(words, "act");
        for name in ["Airmail", "Email", "Fastmail", "Gmail", "Hotmail", "Mail"] {
            let lines = format!("name={name}\nid=com.example.{name}\n");
            let path = folder.package(words, name, &lines);
            ask(&mut helper, "install_app", json!({"path": path}));
        }
        let result = ask(&mut helper, "open_app", json!({"name": "mail"}));
        assert_eq!(code(&result), "NOT_FOUND");
        let candidates = &result["error"]["data"]["candidates"];
        assert_eq!(candidates.as_array().unwrap().len(), 5);
        assert_eq!(candidates[0]["name"], "Mail", "{candidates}");
    }
}

#[test]
fn a_name_can_be_written_as_it_looks() {
    for words in BOTH {
        let folder = Folder::new("spaces");
        let mut helper = phone(words, "act");
        // A no-break space, as in the names of some apps.
        let lines = "name=App\u{a0}Store\nid=com.example.store\n";
        let path = folder.package(words, "store", lines);
        ask(&mut helper, "install_app", json!({"path": path}));
        let opened = ask(&mut helper, "open_app", json!({"name": "App Store"}));
        assert_eq!(code(&opened), "ok", "{opened}");
    }
}

#[test]
fn an_agent_that_may_only_look_gets_lists_and_logs_and_nothing_else() {
    for words in BOTH {
        let mut helper = phone(words, "view");
        for (tool, args) in [
            ("list_apps", json!({})),
            ("read_logs", json!({"app": "Demo"})),
            ("crash_logs", json!({"app": "Demo"})),
        ] {
            assert_eq!(code(&ask(&mut helper, tool, args)), "ok", "{tool}");
        }
        for (tool, args) in [
            ("open_app", json!({"name": "Demo"})),
            ("stop_app", json!({"name": "Demo"})),
            ("open_url", json!({"url": "shop://sale", "app": "Shop"})),
            ("install_app", json!({"path": "/nowhere"})),
            ("uninstall_app", json!({"id": "com.example.demo"})),
            ("push_file", json!({"from": "/a", "to": "/b"})),
            ("pull_file", json!({"from": "/a", "to": "/b"})),
            ("shell", json!({"command": "echo hello"})),
        ] {
            let result = ask(&mut helper, tool, args);
            assert_eq!(code(&result), "NOT_PERMITTED", "{tool}");
        }
        assert_eq!(front(&mut helper, 7), Value::Null);
    }
}

// Opening and stopping

#[test]
fn an_app_is_in_front_when_open_app_answers() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        for (name, shown) in [("Demo", "Demo"), ("com.example.shop", "Shop")] {
            let opened = ask(&mut helper, "open_app", json!({"name": name}));
            let what = format!("{shown} opened");
            assert_eq!(
                opened["ok"],
                json!({"sent": true, "changed": true, "what": [what]})
            );
            let said = format!("Opened “{shown}”. {what}.");
            assert_eq!(text(&opened), said);
            assert_eq!(front(&mut helper, 7), shown);
        }
        let again = ask(&mut helper, "open_app", json!({"name": "Shop"}));
        assert_eq!(again["ok"]["changed"], false);
        assert_says(&again, &["“Shop” was in front already"]);
    }
}

#[test]
fn an_app_that_closes_at_once_is_not_called_open() {
    for words in BOTH {
        let folder = Folder::new("quits");
        let mut helper = phone(words, "act");
        let lines = "name=Basil\nid=com.example.basil\nquits=yes\n";
        let path = folder.package(words, "basil", lines);
        ask(&mut helper, "install_app", json!({"path": path}));
        let began = Instant::now();
        let opened = ask(&mut helper, "open_app", json!({"name": "Basil"}));
        assert!(began.elapsed() < Duration::from_secs(7));
        assert_eq!(code(&opened), "TIMEOUT");
        assert_says(&opened, &["“Basil”", "home screen", "crash_logs"]);
        // An iPhone does not know it at once.
        let tells = text(&opened).contains("It crashed: IllegalState: the basket is empty");
        assert_eq!(tells, words.contains("android"), "{opened}");

        let crashes = ask(&mut helper, "crash_logs", json!({"app": "Basil"}));
        assert_says(&crashes, &["the basket is empty", "Basket.checkout:42"]);
    }
}

/// Opens Basil from an app that hangs, so nobody knows what was there before.
fn open_from_one_that_hangs(words: &str, quits: &str) -> (Helper, Value) {
    let folder = Folder::new(&format!("hangs-{quits}"));
    let mut helper = phone(words, "act");
    let lines = format!("name=Basil\nid=com.example.basil\nquits={quits}\n");
    let path = folder.package(words, "basil", &lines);
    ask(&mut helper, "install_app", json!({"path": path}));
    ask(&mut helper, "open_app", json!({"name": "Shop"}));
    helper.call(7, 1, "tap_text", json!({"text": "Freeze"}));
    helper.listen(Duration::from_millis(400));
    helper.call(0, 2, "cancel", json!({"id": 1}));
    helper.result(2);
    let opened = ask(&mut helper, "open_app", json!({"name": "Basil"}));
    (helper, opened)
}

#[test]
fn an_app_that_is_opened_from_one_that_hangs_is_looked_at_too() {
    for words in BOTH {
        let (_, opened) = open_from_one_that_hangs(words, "no");
        assert_eq!(opened["ok"]["changed"], true, "{opened}");
        // Nothing about a screen that could not be read.
        let said = "Opened “Basil”. “Basil” is in front now.";
        assert_eq!(text(&opened), said);
    }
}

#[test]
fn an_app_that_closes_at_once_does_not_hide_behind_one_that_hangs() {
    for words in BOTH {
        let (mut helper, opened) = open_from_one_that_hangs(words, "yes");
        assert_eq!(code(&opened), "TIMEOUT", "{opened}");
        assert_says(&opened, &["“Basil”", "“Shop”", "crash_logs"]);
        assert_eq!(front(&mut helper, 7), "Shop");
    }
}

#[test]
fn an_app_opens_also_when_the_screen_cannot_be_read() {
    let mut helper = phone("platform=android,tree=busy", "act");
    let opened = ask(&mut helper, "open_app", json!({"name": "Demo"}));
    assert_eq!(opened["ok"]["sent"], true);
    // The app compares the pictures of it.
    assert_eq!(opened["ok"]["uncovered"], json!([[0.0, 0.0, 1.0, 1.0]]));
}

#[test]
fn a_crash_is_told_also_when_the_screen_cannot_be_read() {
    let words = "platform=android,tree=busy";
    let folder = Folder::new("blind");
    let mut helper = phone(words, "act");
    let lines = "name=Basil\nid=com.example.basil\nquits=yes\n";
    let path = folder.package(words, "basil", lines);
    ask(&mut helper, "install_app", json!({"path": path}));
    let opened = ask(&mut helper, "open_app", json!({"name": "Basil"}));
    assert_eq!(code(&opened), "TIMEOUT", "{opened}");
    assert_says(&opened, &["Opened “Basil”, but", "the basket is empty"]);
}

#[test]
fn a_stopped_app_begins_from_scratch() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        ask(&mut helper, "open_app", json!({"name": "Demo"}));
        ask(&mut helper, "tap_text", json!({"text": "Count"}));
        let stopped = ask(&mut helper, "stop_app", json!({"name": "Demo"}));
        assert_eq!(
            text(&stopped),
            "Stopped “Demo”. Demo is not in front any more."
        );
        assert_eq!(
            stopped["ok"]["what"],
            json!(["Demo is not in front any more"])
        );
        ask(&mut helper, "open_app", json!({"name": "Demo"}));
        let seen = ask(&mut helper, "observe", json!({}));
        assert_says(&seen, &["Count: 0"]);

        let other = ask(&mut helper, "stop_app", json!({"name": "Shop"}));
        assert_eq!(other["ok"]["changed"], false);
        assert_says(&other, &["Stopped “Shop”, which was not in front"]);
        assert_eq!(front(&mut helper, 7), "Demo");
    }
}

#[test]
fn a_frozen_app_can_be_stopped() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        ask(&mut helper, "open_app", json!({"name": "Shop"}));
        let frozen = ask(&mut helper, "tap_text", json!({"text": "Freeze"}));
        assert_eq!(code(&frozen), "UNKNOWN_OUTCOME");
        ask(&mut helper, "tap_text", json!({"text": "Freeze"}));
        let stopped = ask(&mut helper, "stop_app", json!({"name": "Shop"}));
        assert_eq!(stopped["ok"]["sent"], true, "{stopped}");
        assert_eq!(front(&mut helper, 7), Value::Null);
    }
}

#[test]
fn what_the_phone_needs_is_neither_stopped_nor_removed() {
    const RUNNER: &str = "com.francize.agent-mobile.runner.uitests.xctrunner";
    for words in BOTH {
        let mut helper = phone(words, "act");
        for (id, why) in [
            ("com.android.systemui", "system"),
            ("com.android.shell", "system"),
            ("com.apple.springboard", "system"),
            (RUNNER, "Runner"),
        ] {
            for (tool, key) in [
                ("stop_app", "name"),
                ("inspect_app", "name"),
                ("uninstall_app", "id"),
            ] {
                let result = ask(&mut helper, tool, json!({key: id}));
                assert_eq!(code(&result), "INVALID_ARGUMENT", "{tool} {id}");
                assert_says(&result, &[why]);
            }
        }
    }
}

// Links

#[test]
fn a_link_opens_in_an_app() {
    // Whatever it says, it is no command.
    let link = "shop://sale?id=1&x='$(reboot)`id`;\"";
    for words in BOTH {
        let mut helper = phone(words, "act");
        let args = json!({"url": link, "app": "Shop"});
        let opened = ask(&mut helper, "open_url", args);
        assert_eq!(opened["ok"]["what"], json!(["Shop opened"]));
        assert_eq!(
            text(&opened),
            "Opened the link with “Shop”. Shop opened.",
            "the link is not repeated"
        );
        let seen = ask(&mut helper, "observe", json!({}));
        assert_says(&seen, &[&format!("Link: {link}")]);

        // The app is there already, so only its page changes.
        let args = json!({"url": "shop://basket", "app": "com.example.shop"});
        let opened = ask(&mut helper, "open_url", args);
        assert_eq!(opened["ok"]["changed"], true);
        assert_says(&opened, &["Link: shop://basket"]);
    }
}

/// The person reads afterwards which site was opened. A browser goes to evil.example with each of
/// the first ones, and other programs read good.example or nothing there.
#[test]
fn a_web_link_has_one_site_for_whoever_reads_it() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        for url in [
            r"https://evil.example\@good.example/x",
            r"https://evil.example\.good.example/",
            "https:/evil.example/x",
            "https:evil.example/x",
            "HTTP:///evil.example/x",
            r"https:\\evil.example/x",
            "https://",
            "https://?evil.example",
        ] {
            let args = json!({"url": url, "app": "Shop"});
            let refused = ask(&mut helper, "open_url", args);
            assert_eq!(code(&refused), "INVALID_ARGUMENT", "{url}");
            assert_says(&refused, &["nothing was opened", "the name of the site"]);
            assert!(!text(&refused).contains("evil"), "{refused}");
        }
        for url in [
            r"https://shop.example/a\b?c=\d",
            "https://shop.example/https:/@x",
            "shop:sale",
        ] {
            let args = json!({"url": url, "app": "Shop"});
            let opened = ask(&mut helper, "open_url", args);
            let refused_by_us = text(&opened).contains("the name of the site");
            assert!(!refused_by_us, "{opened}");
        }
    }
}

#[test]
fn only_an_iphone_has_to_be_told_which_app_opens_a_link() {
    let args = json!({"url": "https://shop.example/sale"});
    let mut iphone = phone(IPHONE, "act");
    let refused = ask(&mut iphone, "open_url", args.clone());
    assert_eq!(code(&refused), "INVALID_ARGUMENT");
    assert_says(&refused, &["iPhone", "`app`", "Safari"]);
    assert_eq!(front(&mut iphone, 7), Value::Null);

    let mut android = phone(ANDROID, "act");
    let opened = ask(&mut android, "open_url", args);
    assert_eq!(text(&opened), "Opened the link. Shop opened.");
}

#[test]
fn a_link_that_shows_nothing_yet_is_not_to_be_opened_again() {
    let args = json!({"url": "shop://basket"});
    let mut helper = phone(ANDROID, "act");
    ask(&mut helper, "open_url", args.clone());
    // The same page again.
    let opened = ask(&mut helper, "open_url", args);
    assert_eq!(opened["ok"]["changed"], false);
    assert_says(
        &opened,
        &["may still be starting", "before you open the link again"],
    );
}

#[test]
fn a_link_that_leads_nowhere_says_so() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        let args = json!({"url": "https://example.com/", "app": "Shop"});
        let refused = ask(&mut helper, "open_url", args);
        assert_eq!(code(&refused), "INVALID_ARGUMENT");
        assert_says(&refused, &["no app on the phone opens this link"]);
        for url in ["", "sale", "/sdcard/a.txt", "shop://a\nb", "1a:b"] {
            let args = json!({"url": url, "app": "Shop"});
            let refused = ask(&mut helper, "open_url", args);
            assert_eq!(code(&refused), "INVALID_ARGUMENT", "{url:?}");
            assert_says(&refused, &["https"]);
        }
        assert_eq!(front(&mut helper, 7), Value::Null);
    }
}

// Logs

#[test]
fn the_log_has_only_lines_of_that_app() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        ask(&mut helper, "open_app", json!({"name": "Demo"}));
        ask(&mut helper, "tap_text", json!({"text": "Count"}));
        ask(&mut helper, "open_app", json!({"name": "Shop"}));

        let log = ask(&mut helper, "read_logs", json!({"app": "Demo"}));
        let lines: Vec<&str> = text(&log).lines().collect();
        assert_eq!(lines.len(), 3, "{lines:#?}");
        assert!(lines[0].contains("“Demo”") && lines[0].contains("2 lines"));
        assert!(lines[1].ends_with("I started"));
        assert!(lines[2].ends_with("D count is 1"));
        assert_eq!(log["ok"]["complete"], true);
    }
}

#[test]
fn the_log_goes_back_as_far_as_asked() {
    let mut helper = phone(ANDROID, "act");
    ask(&mut helper, "open_app", json!({"name": "Demo"}));
    std::thread::sleep(Duration::from_millis(1100));
    let args = json!({"app": "Demo", "since_s": 1});
    let log = ask(&mut helper, "read_logs", args);
    assert_eq!(code(&log), "ok");
    assert_says(&log, &["wrote nothing", "last 1 s"]);
    let args = json!({"app": "Demo", "since_s": 60});
    assert_says(&ask(&mut helper, "read_logs", args), &["started"]);
}

#[test]
fn crashes_come_newest_first_and_none_is_no_error() {
    for words in BOTH {
        let mut helper = phone(words, "act");
        let none = ask(&mut helper, "crash_logs", json!({"app": "Shop"}));
        assert_eq!(none["ok"], json!([]));
        assert_says(&none, &["“Shop” has no crash report"]);
        for _ in 0..2 {
            ask(&mut helper, "open_app", json!({"name": "Shop"}));
            let tapped = ask(&mut helper, "tap_text", json!({"text": "Crash"}));
            let gone = json!(["Shop is not in front any more"]);
            assert_eq!(tapped["ok"]["what"], gone);
        }
        let crashes = ask(&mut helper, "crash_logs", json!({"app": "Shop"}));
        assert_says(&crashes, &["2 crash reports", "the basket is empty"]);
        assert_says(&crashes, &["Basket.checkout:42\n", "BasketPage.pay:17"]);
        let times: Vec<&str> = [0, 1]
            .map(|n| crashes["ok"][n]["time"].as_str().unwrap())
            .into();
        assert!(times[0] > times[1], "{times:?}");
        let at = |time: &str| text(&crashes).find(time).unwrap();
        assert!(at(times[0]) < at(times[1]));
        let other = ask(&mut helper, "crash_logs", json!({"app": "Demo"}));
        assert_eq!(other["ok"], json!([]));
    }
}

/// Not even with the most detailed log.
#[test]
fn what_the_agent_gets_of_an_app_is_not_in_our_own_log() {
    for words in BOTH {
        let helper = Helper::logging(words, "trace", Stdio::piped());
        let mut helper = connected(helper, words, "act");
        let mut log = helper.child.stderr.take().unwrap();
        let log = std::thread::spawn(move || {
            let mut all = String::new();
            log.read_to_string(&mut all).map(|_| all).unwrap()
        });
        let link = "shop://sale?token=hunter2";
        ask(&mut helper, "open_url", json!({"url": link, "app": "Shop"}));
        ask(
            &mut helper,
            "open_url",
            json!({"url": "odd://hunter2", "app": "Shop"}),
        );
        ask(&mut helper, "tap_text", json!({"text": "Crash"}));
        let crashes = ask(&mut helper, "crash_logs", json!({"app": "Shop"}));
        assert_says(&crashes, &["the basket is empty", "Basket.checkout:42"]);
        ask(&mut helper, "open_app", json!({"name": "Demo"}));
        ask(&mut helper, "tap_text", json!({"text": "Count"}));
        let lines = ask(&mut helper, "read_logs", json!({"app": "Demo"}));
        assert_says(&lines, &["count is 1"]);
        ask(&mut helper, "shell", json!({"command": "echo hunter2"}));
        ask(&mut helper, "shell", json!({"command": "hunter2"}));
        // There is a log: it says this.
        helper.send(json!({"t": "touch"}));

        helper.close_stdin();
        helper.assert_clean_exit();
        let log = log.join().unwrap();
        assert!(log.contains("cannot read command"), "{log}");
        for part in ["hunter2", "basket", "Basket", "count is", "shop://"] {
            assert!(!log.contains(part), "{part:?} in {log}");
        }
    }
}

// Files and the shell

#[test]
fn a_file_goes_to_an_android_phone_and_back() {
    let folder = Folder::new("files");
    let mut helper = phone(ANDROID, "act");
    let (from, back) = (folder.file("notes.txt", "Hello"), folder.0.join("back.txt"));
    let there = "/sdcard/Download/notes.txt";
    let pushed = ask(&mut helper, "push_file", json!({"from": from, "to": there}));
    assert_eq!(text(&pushed), format!("Copied 5 bytes to {there}."));
    assert_eq!(pushed["ok"]["sent"], true);
    let pulled = ask(&mut helper, "pull_file", json!({"from": there, "to": back}));
    assert_eq!(text(&pulled), format!("Copied 5 bytes from {there}."));
    assert_eq!(std::fs::read_to_string(&back).unwrap(), "Hello");
}

/// One of them may be a file of the person that only has the same name.
#[test]
fn whoever_copies_over_a_file_hears_of_it() {
    const REPLACED: &str = " It replaced the file that was there.";
    let folder = Folder::new("over");
    let mut helper = phone(ANDROID, "act");
    let (from, back) = (folder.file("notes.txt", "Hello"), folder.0.join("back.txt"));
    let there = "/sdcard/Download/notes.txt";
    for (time, end) in [(1, ""), (2, REPLACED)] {
        let pushed = ask(&mut helper, "push_file", json!({"from": from, "to": there}));
        let expected = format!("Copied 5 bytes to {there}.{end}");
        assert_eq!(text(&pushed), expected, "{time}");
        let pulled = ask(&mut helper, "pull_file", json!({"from": there, "to": back}));
        let expected = format!("Copied 5 bytes from {there}.{end}");
        assert_eq!(text(&pulled), expected, "{time}");
    }
    // Nothing was replaced when nothing was copied.
    let missing = json!({"from": "/sdcard/no.txt", "to": back});
    let missing = ask(&mut helper, "pull_file", missing);
    assert!(!text(&missing).contains(REPLACED), "{missing}");
    assert_eq!(std::fs::read_to_string(&back).unwrap(), "Hello");
}

#[test]
fn a_file_that_is_not_there_is_not_copied() {
    let folder = Folder::new("no-files");
    let mut helper = phone(ANDROID, "act");
    let mac = folder.0.to_str().unwrap();
    for (tool, from, to) in [
        (
            "push_file",
            folder.0.join("no.txt"),
            "/sdcard/no.txt".into(),
        ),
        (
            "pull_file",
            "/sdcard/no.txt".into(),
            folder.0.join("no.txt"),
        ),
        (
            "pull_file",
            "/sdcard/no.txt".into(),
            folder.0.join("no/no.txt"),
        ),
    ] {
        let result = ask(&mut helper, tool, json!({"from": from, "to": to}));
        assert_eq!(code(&result), "INVALID_ARGUMENT", "{tool}");
        assert!(
            !text(&result).contains(mac),
            "no path of this Mac: {result}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_this_mac_keeps_to_itself_is_not_the_fault_of_the_phone() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("closed");
    let mut helper = phone(ANDROID, "act");
    let there = "/sdcard/Download/notes.txt";
    let file = folder.file("notes.txt", "Hello");
    ask(&mut helper, "push_file", json!({"from": file, "to": there}));
    let mode = |path: &PathBuf, mode| {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    };
    mode(&file, 0o000);
    let pushed = ask(&mut helper, "push_file", json!({"from": file, "to": there}));
    mode(&folder.0, 0o500);
    let back = folder.0.join("back.txt");
    let pulled = ask(&mut helper, "pull_file", json!({"from": there, "to": back}));
    mode(&folder.0, 0o700);
    for result in [pushed, pulled] {
        assert_eq!(code(&result), "INVALID_ARGUMENT");
        assert_says(&result, &["Nothing was copied.", "Permission denied"]);
        assert!(!text(&result).contains("The phone refused"), "{result}");
    }
}

#[test]
fn an_iphone_has_neither_files_nor_a_shell() {
    let folder = Folder::new("iphone");
    let file = folder.file("notes.txt", "Hello");
    let mut helper = phone(IPHONE, "act");
    for (tool, args) in [
        ("push_file", json!({"from": file, "to": "/notes.txt"})),
        ("push_file", json!({"from": "/nowhere", "to": "/notes.txt"})),
        ("pull_file", json!({"from": "/notes.txt", "to": file})),
        ("shell", json!({"command": "echo hello"})),
    ] {
        assert_eq!(code(&ask(&mut helper, tool, args)), "UNSUPPORTED", "{tool}");
    }
}

#[test]
fn the_shell_answers_with_code_and_output() {
    let mut helper = phone(ANDROID, "act");
    let mut run = |command: &str| ask(&mut helper, "shell", json!({"command": command}));
    let hello = run("echo hello  you");
    assert_eq!(text(&hello), "Exit code 0.\nhello  you\n");
    assert_eq!(
        hello["ok"],
        json!({"code": 0, "output": "hello  you\n", "complete": true})
    );
    assert_eq!(text(&run("sleep 0")), "Exit code 0, no output.");
    // It ran, so this is no error.
    assert_says(&run("nonsense"), &["Exit code 127.", "not found"]);
    assert_says(&run("yes"), &["Exit code 0. Only the beginning", "y\ny\n"]);
}

#[test]
fn a_person_ends_a_command_at_once() {
    let mut helper = phone(ANDROID, "act");
    helper.call(7, 1, "shell", json!({"command": "sleep 9"}));
    helper.listen(Duration::from_millis(200));
    let began = Instant::now();
    helper.touch("down", 0.99);
    helper.touch("up", 0.99);
    assert_eq!(code(&helper.result(1)), "HUMAN_TAKEOVER");
    helper.start_agent(8, "act");
    let next = ask_as(&mut helper, 8, "shell", json!({"command": "echo next"}));
    assert_says(&next, &["next"]);
    assert!(began.elapsed() < Duration::from_secs(2));
}

// Installing and removing

#[test]
fn an_installer_is_read_before_a_person_is_asked() {
    for words in BOTH {
        let folder = Folder::new("inspect");
        let mut helper = phone(words, "act");
        let path = folder.basil(words);
        let basil = json!({"name": "Basil", "id": "com.example.basil", "version": "1.2"});
        for replaces in [false, true] {
            let read = ask(&mut helper, "inspect_app", json!({"path": path}));
            let mut expected = basil.clone();
            expected["replaces"] = replaces.into();
            assert_eq!(read["ok"], expected);
            let apps = ask(&mut helper, "list_apps", json!({}));
            assert_eq!(text(&apps).contains("Basil"), replaces, "nothing changed");
            ask(&mut helper, "install_app", json!({"path": path}));
        }
        let read = ask(&mut helper, "inspect_app", json!({"name": "Basil"}));
        let mut expected = basil;
        expected["replaces"] = false.into();
        assert_eq!(read["ok"], expected);
    }
}

/// Only the app of this Mac reads that, and puts it on the card for the person. An agent could
/// hide there what it wants to install or remove.
#[test]
fn a_secret_hides_no_name_from_the_person() {
    for words in BOTH {
        let folder = Folder::new("secret");
        let mut helper = phone(words, "act");
        let path = folder.basil(words);
        for app in ["Demo", "Fields"] {
            ask(&mut helper, "tap_text", json!({"text": app}));
        }
        let typed = json!({"text": "basil", "into": "Password", "secret": true});
        let typed = ask(&mut helper, "type_text", typed);
        assert!(typed.get("ok").is_some(), "{typed}");

        let read = ask(&mut helper, "inspect_app", json!({"path": path}));
        let basil = json!({"name": "Basil", "id": "com.example.basil", "version": "1.2", "replaces": false});
        assert_eq!(read["ok"], basil);
        ask(&mut helper, "install_app", json!({"path": path}));
        // The app sends this id back once the person has agreed.
        let read = ask(&mut helper, "inspect_app", json!({"name": "Basil"}));
        assert_eq!(read["ok"], basil);
        let id = json!({"id": read["ok"]["id"]});
        let removed = ask(&mut helper, "uninstall_app", id);
        assert_says(&removed, &["Removed"]);

        // An error goes to the agent.
        let missing = ask(
            &mut helper,
            "inspect_app",
            json!({"name": "com.example.basil"}),
        );
        assert_eq!(code(&missing), "NOT_FOUND");
        assert!(!text(&missing).contains("basil"), "{missing}");
    }
}

/// The person has not been asked yet, so nothing can have happened.
#[cfg(unix)]
#[test]
fn a_phone_that_goes_while_an_installer_is_read_was_not_touched() {
    let folder = Folder::new("slow");
    let mut helper = phone(IPHONE, "act");
    let path = folder.0.join("basil.ipa");
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&path)
        .status();
    assert!(made.unwrap().success());
    helper.call(7, 1, "inspect_app", json!({"path": path}));
    std::thread::sleep(Duration::from_millis(500));
    helper.send(json!({"t": "disconnect"}));
    assert_eq!(code(&helper.result(1)), "PHONE_NOT_READY");
}

#[test]
fn an_installer_that_cannot_work_says_why() {
    const RUNNER: &str = "name=Runner\nid=com.francize.agent-mobile.runner\n";
    for words in BOTH {
        let folder = Folder::new("bad");
        let mut helper = phone(words, "act");
        let other = if is_android(words) { "ipa" } else { "apk" };
        let wrong = folder.file(
            &format!("basil.{other}"),
            "name=Basil\nid=com.example.basil",
        );
        let runner = folder.package(words, "runner", RUNNER);
        for (path, why) in [
            (folder.0.join("no.apk"), "There is no such file."),
            (wrong, "This is not a package for"),
            (runner, "Runner"),
        ] {
            for tool in ["inspect_app", "install_app"] {
                let result = ask(&mut helper, tool, json!({"path": path}));
                assert_eq!(code(&result), "INVALID_ARGUMENT", "{tool} {why}");
                assert_says(&result, &[why]);
            }
        }
        // Only the phone can tell.
        let lines = "name=Basil\nid=com.example.basil\nsigned=no\n";
        let unsigned = folder.package(words, "unsigned", lines);
        let result = ask(&mut helper, "install_app", json!({"path": unsigned}));
        assert_eq!(code(&result), "INVALID_ARGUMENT");
        assert_says(&result, &["no valid signature"]);

        for args in [json!({}), json!({"path": "/a", "name": "b"})] {
            let result = ask(&mut helper, "inspect_app", args);
            assert_eq!(code(&result), "INVALID_ARGUMENT");
        }
    }
}

#[test]
fn an_app_is_installed_replaced_and_removed() {
    for words in BOTH {
        let folder = Folder::new("install");
        let mut helper = phone(words, "act");
        let path = folder.basil(words);
        let done = ask(&mut helper, "install_app", json!({"path": path}));
        assert_says(
            &done,
            &["Installed “Basil” 1.2 (com.example.basil).", "open_app"],
        );
        assert_eq!(done["ok"]["what"], json!(["Basil installed"]));
        let done = ask(&mut helper, "install_app", json!({"path": path}));
        assert_says(&done, &["in place of the one that was there"]);
        ask(&mut helper, "open_app", json!({"name": "Basil"}));

        let args = json!({"id": "com.example.basil"});
        let done = ask(&mut helper, "uninstall_app", args.clone());
        assert_eq!(
            text(&done),
            "Removed “Basil” (com.example.basil) and its data."
        );
        assert_eq!(front(&mut helper, 7), Value::Null);
        assert_eq!(code(&ask(&mut helper, "uninstall_app", args)), "NOT_FOUND");
    }
}

#[test]
fn only_the_app_that_the_person_agreed_to_is_removed() {
    let mut helper = phone(ANDROID, "act");
    // By now the card is gone, so a name will not do.
    let by_name = ask(&mut helper, "uninstall_app", json!({"id": "Demo"}));
    assert_eq!(code(&by_name), "NOT_FOUND");
    for (tool, key) in [("inspect_app", "name"), ("uninstall_app", "id")] {
        let system = ask(&mut helper, tool, json!({key: "com.example.settings"}));
        assert_eq!(code(&system), "INVALID_ARGUMENT");
        assert_says(&system, &["came with the phone"]);
    }
    let apps = ask(&mut helper, "list_apps", json!({}));
    assert_says(&apps, &["Demo", "Settings"]);
}

/// The person taps a button that the agent has seen.
fn person_taps(helper: &mut Helper, seen: &Value, label: &str) {
    let elements = seen["ok"]["elements"].as_array().unwrap();
    let button = elements.iter().find(|one| one["label"] == label).unwrap();
    let (x, y) = (&button["tap_point"][0], &button["tap_point"][1]);
    for phase in ["down", "up"] {
        helper.send(json!({"t": "touch", "phase": phase, "x": x, "y": y}));
    }
}

fn asking(words: &str) -> String {
    format!("{words},install=ask")
}

/// Until the question of the phone is on its screen.
fn question(helper: &mut Helper, grant: u64, name: &str) -> Value {
    let until = Instant::now() + SOON;
    while Instant::now() < until {
        let seen = ask_as(helper, grant, "observe", json!({}));
        if text(&seen).contains(&format!("Install {name}?")) {
            return seen;
        }
    }
    panic!("no question about {name}");
}

#[test]
fn a_person_who_confirms_on_the_picture_does_not_end_the_installation() {
    for words in BOTH {
        let folder = Folder::new("ask");
        let mut helper = phone(&asking(words), "act");
        helper.call(7, 1, "install_app", json!({"path": folder.basil(words)}));
        // Other calls go on meanwhile.
        let seen = question(&mut helper, 7, "Basil");
        assert_eq!(code(&ask(&mut helper, "list_apps", json!({}))), "ok");

        helper.call(7, 2, "press", json!({"key": "volume_up"}));
        helper.result(2);
        person_taps(&mut helper, &seen, "Install");
        let events = helper.wait_result(1);
        assert_eq!(of_type(&events, "agent.revoked").len(), 1);
        let done = events.last().unwrap();
        assert_says(done, &["Installed “Basil”"]);
        assert_eq!(done["grant"], 7);
        assert_eq!(
            code(&ask(&mut helper, "list_apps", json!({}))),
            "HUMAN_TAKEOVER"
        );
        helper.start_agent(8, "act");
        let apps = ask_as(&mut helper, 8, "list_apps", json!({}));
        assert_says(&apps, &["Basil"]);
    }
}

#[test]
fn a_person_who_cancels_on_the_phone_ends_the_installation() {
    for words in BOTH {
        let folder = Folder::new("no");
        let mut helper = phone(&asking(words), "act");
        helper.call(7, 1, "install_app", json!({"path": folder.basil(words)}));
        let seen = question(&mut helper, 7, "Basil");
        person_taps(&mut helper, &seen, "Cancel");
        let result = helper.result(1);
        assert_eq!(code(&result), "INVALID_ARGUMENT");
        assert_says(&result, &["cancelled it on the phone"]);
    }
}

#[test]
fn an_installation_outlives_every_end_of_the_grant() {
    let folder = Folder::new("outlives");
    let mut helper = phone(&asking(ANDROID), "act");
    helper.call(7, 1, "install_app", json!({"path": folder.basil(ANDROID)}));
    question(&mut helper, 7, "Basil");
    helper.start_agent(8, "act");
    helper.send(json!({"t": "agent.stop"}));
    helper.start_agent(9, "view");
    ask_as(&mut helper, 9, "rest", json!({}));
    helper.start_skydive();
    helper.send(json!({"t": "skydive.stop"}));
    helper.wait(|e| *e == session("closed"));
    helper.start_agent(10, "act");
    let seen = question(&mut helper, 10, "Basil");
    let events = helper.listen(Duration::from_millis(100));
    assert!(of_type(&events, "agent.result").is_empty(), "{events:#?}");
    person_taps(&mut helper, &seen, "Install");
    assert_eq!(code(&helper.result(1)), "ok");
}

#[test]
fn a_cancelled_installation_takes_its_question_back() {
    let folder = Folder::new("cancel");
    let mut helper = phone(&asking(ANDROID), "act");
    helper.call(7, 1, "install_app", json!({"path": folder.basil(ANDROID)}));
    let seen = question(&mut helper, 7, "Basil");
    helper.call(0, 2, "cancel", json!({"id": 1}));
    assert_eq!(code(&helper.result(1)), "CANCELLED");
    assert_eq!(helper.result(2)["ok"]["cancelled"], true);
    let now = ask(&mut helper, "observe", json!({}));
    assert!(!text(&now).contains("Install Basil?"), "{now}");
    // Too late, and nobody answers twice.
    person_taps(&mut helper, &seen, "Install");
    let events = helper.listen(Duration::from_millis(500));
    assert!(of_type(&events, "agent.result").is_empty(), "{events:#?}");
    helper.call(0, 3, "cancel", json!({"id": 1}));
    assert_eq!(helper.result(3)["ok"]["cancelled"], false);
}

#[test]
fn two_installations_each_get_their_own_answer() {
    for words in BOTH {
        let folder = Folder::new("two");
        let mut helper = phone(&asking(words), "act");
        let mint = folder.package(words, "mint", "name=Mint\nid=com.example.mint\n");
        helper.call(7, 1, "install_app", json!({"path": folder.basil(words)}));
        let first = question(&mut helper, 7, "Basil");
        helper.call(7, 2, "install_app", json!({"path": mint}));
        person_taps(&mut helper, &first, "Cancel");
        assert_says(&helper.result(1), &["cancelled"]);
        helper.start_agent(8, "act");
        let second = question(&mut helper, 8, "Mint");
        person_taps(&mut helper, &second, "Install");
        assert_says(&helper.result(2), &["Installed “Mint”"]);
        helper.start_agent(9, "act");
        let apps = ask_as(&mut helper, 9, "list_apps", json!({}));
        assert!(text(&apps).contains("Mint") && !text(&apps).contains("Basil"));
    }
}

#[test]
fn the_end_of_the_connection_ends_installations_once() {
    let folder = Folder::new("gone");
    for (end, last) in [
        (json!({"t": "disconnect"}), "closed"),
        (json!({"t": "connect", "udid": "DROID-0001"}), "ready"),
    ] {
        let mut helper = phone(&asking(ANDROID), "act");
        helper.call(7, 1, "install_app", json!({"path": folder.basil(ANDROID)}));
        question(&mut helper, 7, "Basil");
        helper.send(end);
        let mut events = helper.wait(|e| *e == control(last));
        events.extend(helper.listen(Duration::from_millis(300)));
        let results = of_type(&events, "agent.result");
        assert_eq!(results.len(), 1, "{results:#?}");
        assert_eq!(code(results[0]), "UNKNOWN_OUTCOME");
    }
}

#[test]
fn end_of_stdin_while_the_phone_asks_exits_cleanly() {
    let folder = Folder::new("stdin");
    let mut helper = phone(&asking(ANDROID), "act");
    helper.call(7, 1, "install_app", json!({"path": folder.basil(ANDROID)}));
    question(&mut helper, 7, "Basil");
    helper.close_stdin();
    let events = helper.assert_clean_exit();
    assert_eq!(of_type(&events, "agent.result").len(), 1);
}

#[test]
fn an_installation_needs_a_grant_to_begin() {
    let folder = Folder::new("begin");
    let mut helper = phone(ANDROID, "act");
    let path = folder.basil(ANDROID);
    helper.touch("down", 0.99);
    helper.touch("up", 0.99);
    helper.wait_type("agent.revoked");
    let late = ask(&mut helper, "install_app", json!({"path": path}));
    assert_eq!(code(&late), "HUMAN_TAKEOVER");
    helper.start_agent(8, "act");
    let apps = ask_as(&mut helper, 8, "list_apps", json!({}));
    assert!(!text(&apps).contains("Basil"));
}
