//! `type_text` and `set_orientation` over stdio, on both kinds of simulated phones.

mod common;

use std::io::Read;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::{Helper, control};
use serde_json::{Value, json};

const GRANT: u64 = 7;
const PORTRAIT: (u32, u32) = (1206, 2622);
const LANDSCAPE: (u32, u32) = (2622, 1206);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Iphone,
    Android,
}
use Kind::*;

const BOTH: [Kind; 2] = [Iphone, Android];

/// With an agent that may act.
struct Phone {
    helper: Helper,
    kind: Kind,
    calls: u64,
    turns: u32,
    /// Every line that came out so far.
    heard: Vec<Value>,
}

impl Phone {
    fn new(kind: Kind) -> Self {
        Self::with(kind, "")
    }

    fn with(kind: Kind, words: &str) -> Self {
        Self::over(kind, Helper::simulating(&words_for(kind, words)))
    }

    fn over(kind: Kind, helper: Helper) -> Self {
        let mut phone = Self {
            helper,
            kind,
            calls: 0,
            turns: 0,
            heard: Vec::new(),
        };
        phone.helper.wait_type("skydive.account");
        phone.shows(PORTRAIT);
        let udid = match kind {
            Iphone => "demo",
            Android => "DROID-0001",
        };
        phone.helper.send(json!({"t": "connect", "udid": udid}));
        phone.helper.wait(|event| *event == control("ready"));
        phone.helper.start_agent(GRANT, "act");
        phone
    }

    /// With this page of the app "Demo" in front.
    fn on(kind: Kind, page: &str) -> Self {
        let mut phone = Self::new(kind);
        phone.open(page);
        phone
    }

    fn open(&mut self, page: &str) {
        self.tap("Demo");
        self.tap(page);
    }

    /// The app tells the size of the picture.
    fn shows(&mut self, (w, h): (u32, u32)) {
        let geometry = match self.kind {
            Iphone => json!({"t": "geometry", "w": w, "h": h}),
            Android => json!({"t": "screen.geometry", "w": w, "h": h, "turn": self.turns}),
        };
        self.turns += 1;
        self.helper.send(geometry);
    }

    fn send(&mut self, tool: &str, args: Value) -> u64 {
        self.calls += 1;
        self.helper.call(GRANT, self.calls, tool, args);
        self.calls
    }

    fn result(&mut self, id: u64) -> Value {
        self.heard.extend(self.helper.wait_result(id));
        self.heard.last().unwrap().clone()
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let id = self.send(tool, args);
        self.result(id)
    }

    fn tap(&mut self, text: &str) -> Value {
        let result = self.call("tap_text", json!({ "text": text }));
        assert!(result["error"].is_null(), "{result}");
        result
    }

    fn types(&mut self, args: Value) -> Value {
        self.call("type_text", args)
    }

    fn observe(&mut self) -> Value {
        self.call("observe", json!({}))
    }

    /// What the field says, by its id. `None`: that is not told.
    fn says(&mut self, id: &str) -> Option<String> {
        let observed = self.observe();
        let elements = observed["ok"]["elements"].as_array().unwrap();
        let field = elements.iter().find(|one| one["id"] == id);
        let field = field.unwrap_or_else(|| panic!("no {id} in {observed}"));
        field["value"].as_str().map(str::to_owned)
    }

    fn line(&mut self, part: &str) -> String {
        let text = self.observe()["text"].as_str().unwrap().to_owned();
        let line = text.lines().find(|line| line.contains(part));
        line.unwrap_or_else(|| panic!("no {part} in {text}")).into()
    }
}

fn words_for(kind: Kind, more: &str) -> String {
    let words = match kind {
        Iphone => "",
        Android => "platform=android",
    };
    let all = [words, more].into_iter().filter(|part| !part.is_empty());
    all.collect::<Vec<_>>().join(",")
}

fn text(result: &Value) -> &str {
    let text = result["text"].as_str();
    text.unwrap_or_else(|| panic!("an error: {result}"))
}

/// The code and the message.
#[track_caller]
fn refusal(result: &Value, code: &str) -> String {
    assert_eq!(result["error"]["code"], code, "{result}");
    result["error"]["message"].as_str().unwrap().into()
}

#[track_caller]
fn assert_verified(result: &Value, verified: Value) {
    assert_eq!(result["ok"]["verified"], verified, "{result}");
}

// Every kind of field

#[test]
fn an_ordinary_field_takes_any_language_and_is_read_back() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let long = "你好 👋🏽 https://example.com/?a=1&b=“two”";
        let typed = phone.types(json!({"text": long, "into": "Name"}));
        assert_verified(&typed, json!(true));
        assert_eq!(typed["ok"]["sent"], true);
        assert_eq!(typed["ok"]["changed"], true);
        assert_eq!(typed["ok"]["hit"]["role"], "text_field");
        assert!(text(&typed).starts_with("Typed into “Name” (text_field). "));
        assert!(!text(&typed).contains("clipboard"), "{typed}");
        assert_eq!(phone.says("name").as_deref(), Some(long), "{kind:?}");
    }
}

#[test]
fn what_is_there_is_kept_unless_it_is_to_be_cleared() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        for field in ["Name", "Notes"] {
            let id = field.to_lowercase();
            // What the empty field asks for is no content.
            for (args, says) in [
                (json!({"text": "one"}), "one"),
                (json!({"text": " two"}), "one two"),
                (json!({"text": "three", "clear": true}), "three"),
                (json!({"text": "", "clear": true}), ""),
                (json!({"text": "four"}), "four"),
            ] {
                let mut args = args;
                args["into"] = field.into();
                let typed = phone.types(args);
                assert_verified(&typed, json!(true));
                let now = phone.says(&id).unwrap_or_default();
                assert_eq!(now, says, "{kind:?} {field}");
            }
        }
    }
}

#[test]
fn a_password_is_typed_but_cannot_be_read_back() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let typed = phone.types(json!({"text": "correct horse", "into": "Password"}));
        assert_verified(&typed, json!("unknown"));
        assert!(text(&typed).contains("could not be read back"), "{typed}");
        // Nobody could read what was in there, so on Android it was replaced.
        let is_told = text(&typed).contains("replaced, not kept");
        assert_eq!(is_told, kind == Android, "{typed}");
        assert_eq!(phone.says("password"), None);
        assert!(phone.line("Password").contains("password"));
    }
}

#[test]
fn a_field_for_numbers_gets_numbers_only() {
    let mut phone = Phone::on(Android, "Fields");
    let typed = phone.types(json!({"text": "42", "into": "Amount"}));
    assert_verified(&typed, json!(true));
    let typed = phone.types(json!({"text": "4a", "into": "Amount", "clear": true}));
    let why = refusal(&typed, "FIELD_REFUSED");
    assert!(why.contains("digits"), "{why}");
    assert_eq!(phone.says("amount").as_deref(), Some("42"));

    // An iPhone does not say what a field takes. Reading back shows it.
    let mut phone = Phone::on(Iphone, "Fields");
    let typed = phone.types(json!({"text": "4a2", "into": "Amount"}));
    assert_verified(&typed, json!(false));
    assert!(text(&typed).contains("“42”"), "{typed}");
}

#[test]
fn what_the_app_made_of_the_text_is_told() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        for (field, says) in [("Nickname", "a very lon"), ("Code", "A VERY LONG NAME")] {
            let typed = phone.types(json!({"text": "a very long name", "into": field}));
            assert_verified(&typed, json!(false));
            let told = format!("the field says “{says}”, which is not what was typed");
            assert!(text(&typed).contains(&told), "{typed}");
        }
    }
}

/// As a whole it would be too long for the clipboard, and for the time that a call has.
#[test]
fn a_very_long_text_goes_in_parts() {
    let long = "a".repeat(9000);
    let mut phone = Phone::on(Android, "Fields");
    let typed = phone.types(json!({"text": long, "into": "Notes"}));
    let why = refusal(&typed, "FIELD_REFUSED");
    assert!(why.contains("at most 8192 bytes at once"), "{why}");
    assert!(why.contains("several calls"), "{why}");
    assert_eq!(phone.says("notes").unwrap_or_default(), "");
    for part in [&long[..8000], &long[8000..]] {
        let typed = phone.types(json!({"text": part, "into": "Notes"}));
        assert_verified(&typed, json!(true));
    }

    let mut phone = Phone::on(Iphone, "Fields");
    let typed = phone.types(json!({"text": long, "into": "Notes"}));
    let why = refusal(&typed, "FIELD_REFUSED");
    assert!(why.contains("one call has 35"), "{why}");
    assert!(why.contains("several calls"), "{why}");
    assert_eq!(phone.says("notes").unwrap_or_default(), "");
    for part in [&long[..400], &long[..400]] {
        let typed = phone.types(json!({"text": part, "into": "Notes"}));
        assert_verified(&typed, json!(true));
    }
    assert_eq!(phone.says("notes").as_deref(), Some(&long[..800]));
}

#[test]
fn only_what_has_to_be_pasted_goes_through_the_clipboard() {
    let mut phone = Phone::on(Android, "Fields");
    let typed = phone.types(json!({"text": "一行\nand another", "into": "Notes"}));
    assert_verified(&typed, json!(true));
    let told = text(&typed);
    assert!(
        told.contains("The clipboard of the phone was changed"),
        "{told}"
    );
    assert_eq!(phone.says("notes").as_deref(), Some("一行\nand another"));

    let mut phone = Phone::on(Iphone, "Fields");
    let typed = phone.types(json!({"text": "一行", "into": "Notes"}));
    assert_verified(&typed, json!(true));
    assert!(!text(&typed).contains("clipboard"), "{typed}");
}

#[test]
fn a_disabled_field_is_refused_however_it_is_named() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let observed = phone.observe();
        let elements = observed["ok"]["elements"].as_array().unwrap();
        let account = elements.iter().find(|one| one["id"] == "account").unwrap();
        let area: Vec<f64> = serde_json::from_value(account["box"].clone()).unwrap();
        let observation_id = &observed["ok"]["observation_id"];
        let (x, y) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
        for into in [
            json!("Account"),
            json!({"id": "account"}),
            json!({"observation_id": observation_id, "ref": account["ref"]}),
            json!({"observation_id": observation_id, "x": x, "y": y}),
        ] {
            let typed = phone.types(json!({"text": "x", "into": into}));
            let why = refusal(&typed, "FIELD_REFUSED");
            assert!(why.contains("disabled"), "{kind:?} {into}: {why}");
        }
        assert_eq!(phone.says("account").unwrap_or_default(), "");
    }
}

// Which field

#[test]
fn a_field_is_found_by_its_hint_id_ref_or_place() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        for by in ["label", "id", "ref", "point"] {
            let observed = phone.observe();
            let elements = observed["ok"]["elements"].as_array().unwrap();
            let name = elements.iter().find(|one| one["id"] == "name").unwrap();
            let observation_id = &observed["ok"]["observation_id"];
            let at = &name["tap_point"];
            let into = match by {
                "label" => json!({"label": "name"}),
                "id" => json!({"id": "name"}),
                "ref" => json!({"observation_id": observation_id, "ref": name["ref"]}),
                _ => json!({"observation_id": observation_id, "x": at[0], "y": at[1]}),
            };
            let typed = phone.types(json!({"text": by, "into": into, "clear": true}));
            assert_verified(&typed, json!(true));
            assert_eq!(phone.says("name").as_deref(), Some(by), "{kind:?}");
        }
    }
}

#[test]
fn without_a_name_it_is_the_field_with_the_focus() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let begun = Instant::now();
        let typed = phone.types(json!({"text": "lost"}));
        let why = refusal(&typed, "FIELD_REFUSED");
        assert!(why.contains("no text field has the focus"), "{why}");
        assert!(begun.elapsed() < Duration::from_secs(3));
        phone.tap("Code");
        let typed = phone.types(json!({"text": "AB1"}));
        assert_verified(&typed, json!(true));
        assert!(
            text(&typed).starts_with("Typed into “Code” (text_field). "),
            "{typed}"
        );
        assert_eq!(phone.says("code").as_deref(), Some("AB1"));
        for other in ["name", "nickname", "notes"] {
            assert_eq!(phone.says(other).unwrap_or_default(), "", "{other}");
        }
    }
}

#[test]
fn a_text_goes_to_no_control_that_is_not_a_field() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        phone.tap("Name");
        let typed = phone.types(json!({"text": "x", "into": {"label": "Back", "role": "button"}}));
        let why = refusal(&typed, "FIELD_REFUSED");
        assert!(why.contains("is not a text field"), "{why}");
        // It was not even tapped.
        assert_eq!(phone.says("name").unwrap_or_default(), "");
        let typed = phone.types(json!({"text": "x", "into": "Surname"}));
        refusal(&typed, "NOT_FOUND");
    }
}

#[test]
fn wrong_arguments_never_reach_the_phone() {
    let mut phone = Phone::on(Iphone, "Fields");
    for args in [
        json!({}),
        json!({"text": 12, "into": "Name"}),
        json!({"text": "", "into": "Name"}),
        json!({"text": "hunter2", "into": {}}),
        json!({"text": "hunter2", "secret": "yes"}),
        json!({"text": "hunter2", "submit": "hunter2"}),
    ] {
        let why = refusal(&phone.types(args), "INVALID_ARGUMENT");
        assert!(!why.contains("hunter2"), "{why}");
    }
    for to in [json!("sideways"), json!(true), Value::Null] {
        let turned = phone.call("set_orientation", json!({ "to": to }));
        refusal(&turned, "INVALID_ARGUMENT");
    }
}

// Return

#[test]
fn return_is_pressed_once_in_the_field_that_was_meant() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        phone.tap("Code");
        let typed = phone.types(json!({"text": "Ada", "into": "Name", "submit": true}));
        assert_verified(&typed, json!(true));
        let told = text(&typed);
        assert!(told.contains("Return was pressed once. "), "{told}");
        assert!(told.contains("Submits: 1"), "{told}");
        assert!(phone.line("Submits").contains("Submits: 1"));
        assert_eq!(phone.says("name").as_deref(), Some("Ada"));

        // Only Return, where the focus is, and in a field that has to get it first.
        let pressed = phone.types(json!({"text": "", "submit": true}));
        assert!(
            text(&pressed).starts_with("Pressed Return in “Name” (text_field). "),
            "{pressed}"
        );
        assert!(pressed["ok"]["verified"].is_null());
        let pressed = phone.types(json!({"text": "", "submit": true, "into": "Notes"}));
        assert!(text(&pressed).contains("Submits: 3"), "{pressed}");
        let typed = phone.types(json!({"text": "a", "submit": true, "into": "Notes"}));
        assert!(text(&typed).contains("Submits: 4"), "{typed}");
        assert_eq!(phone.says("notes").as_deref(), Some("a"));
    }
}

#[test]
fn a_text_that_the_app_changed_is_not_sent_off() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let args = json!({"text": "a very long name", "into": "Nickname", "submit": true});
        let typed = phone.types(args);
        assert_verified(&typed, json!(false));
        assert!(text(&typed).contains("Return was not pressed"), "{typed}");
        assert!(phone.line("Submits").contains("Submits: 0"));
        let pressed = phone.types(json!({"text": "", "into": "Nickname", "submit": true}));
        assert!(text(&pressed).contains("Submits: 1"), "{pressed}");
    }
}

#[test]
fn a_form_is_filled_in_over_two_pages() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Sign up");
        let args = json!({"text": "ada@example.com", "into": "Email", "submit": true});
        let typed = phone.types(args);
        assert_verified(&typed, json!(true));
        assert!(text(&typed).contains("Your profile"), "{typed}");
    }
}

// Secrets

/// Everything that comes out, with the most detailed log.
#[test]
fn a_secret_is_nowhere_in_what_comes_out() {
    for kind in BOTH {
        let helper = Helper::logging(&words_for(kind, ""), "trace", Stdio::piped());
        let mut phone = Phone::over(kind, helper);
        let mut log = phone.helper.child.stderr.take().unwrap();
        let log = std::thread::spawn(move || {
            let mut all = String::new();
            log.read_to_string(&mut all).map(|_| all).unwrap()
        });
        phone.open("Fields");
        let secret = |text: &str, into: &str| json!({"text": text, "into": into, "secret": true});
        for into in ["Name", "Password", "Nickname", "Code", "Notes"] {
            let typed = phone.types(secret("hunter2-Zebra", into));
            assert!(!typed["ok"]["verified"].is_null(), "{typed}");
            phone.observe();
        }
        // Behind something, and once more: neither is told when it is replaced.
        phone.types(secret("hunter2-Zebra", "Name"));
        phone.types(json!({"text": "Ada", "into": "Name", "clear": true}));
        assert_eq!(phone.says("name").as_deref(), Some("Ada"));
        // Another text goes behind it, and is no secret.
        for into in ["Name", "Nickname", "Code", "Notes"] {
            phone.types(json!({"text": "", "into": into, "clear": true}));
            phone.types(secret("hunter2-Zebra", into));
            let typed = phone.types(json!({"text": "x", "into": into}));
            assert!(!typed["ok"]["verified"].is_null(), "{typed}");
            phone.observe();
        }
        phone.types(json!({"text": "", "into": "Name", "clear": true}));
        // Refusals.
        phone.types(secret("hunter2-Zebra", "Account"));
        phone.types(secret("hunter2-Zebra", "Amount"));
        phone.types(secret("hunter2-Zebra", "Nowhere"));
        // The agent looks for it.
        let find = json!({"text": "hunter2-Zebra"});
        let missed = phone.call("tap_text", find.clone());
        assert_eq!(missed["error"]["code"], "NOT_FOUND", "{missed}");
        phone.call(
            "wait_for",
            json!({"target": "hunter2-Zebra", "timeout_s": 0}),
        );
        phone.call("scroll", json!({"show": "below", "until": "hunter2-Zebra"}));
        phone.call(
            "batch",
            json!({"steps": [{"tool": "tap_text", "args": find}]}),
        );
        phone.call("tap_text", json!({"text": "Back"}));
        // The app says it in a text of its own.
        phone.tap("Sign up");
        phone.types(json!({"text": "ada@example.com", "into": "Email", "submit": true}));
        phone.types(secret("hunter2-Zebra", "Display name"));
        phone.tap("I agree");
        let welcome = phone.tap("Create account");
        assert!(text(&welcome).contains("Welcome, •••"), "{welcome}");
        assert!(phone.line("Welcome").contains("“Welcome, •••”"));

        phone.helper.close_stdin();
        phone.heard.extend(phone.helper.assert_clean_exit());
        let log = log.join().unwrap();
        let said: String = phone.heard.iter().map(Value::to_string).collect();
        for part in ["hunter2", "zebra"] {
            assert!(
                !said.to_lowercase().contains(part),
                "{kind:?}: {part} in {said}"
            );
            assert!(
                !log.to_lowercase().contains(part),
                "{kind:?}: {part} in {log}"
            );
        }
    }
}

/// Two letters are a whole name in Chinese.
#[test]
fn a_short_secret_is_hidden_too() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        phone.types(json!({"text": "PIN", "into": "Name"}));
        let typed = phone.types(json!({"text": "42", "into": "Name", "secret": true}));
        assert_verified(&typed, json!(true));
        assert!(
            text(&typed).contains("only where it stands alone"),
            "{typed}"
        );
        assert!(phone.line("“Name”").contains("password"));
        let typed = phone.types(json!({"text": "x", "into": "Name"}));
        assert_verified(&typed, json!(true));
        assert!(phone.line("“Name”").contains("password"));
        for (secret, with) in [(true, "7Q"), (false, "x")] {
            phone.types(json!({"text": with, "into": "Nickname", "secret": secret}));
            assert!(phone.line("“Nickname”").contains("password"));
        }
        phone.types(json!({"text": "PIN", "into": "Name", "clear": true}));
        assert_eq!(phone.says("name").as_deref(), Some("PIN"));

        phone.tap("Back");
        phone.tap("Sign up");
        phone.types(json!({"text": "ada@example.com", "into": "Email", "submit": true}));
        let typed = phone.types(json!({"text": "张三", "into": "Display name", "secret": true}));
        assert!(!text(&typed).contains("stands alone"), "{typed}");
        phone.tap("I agree");
        let welcome = phone.tap("Create account");
        assert!(text(&welcome).contains("Welcome, •••"), "{welcome}");
        phone.observe();
        let said: String = phone.heard.iter().map(Value::to_string).collect();
        for secret in ["42", "7Q", "张三"] {
            // An id or a coordinate may have these digits.
            let shown = said.match_indices(secret).filter(|(at, _)| {
                said[..*at].ends_with("PIN") || said[..*at].ends_with([' ', '“'])
            });
            assert_eq!(shown.count(), 0, "{kind:?}: {secret} in {said}");
        }
    }
}

#[test]
fn a_secret_is_still_checked() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let typed = phone.types(json!({"text": "hunter2", "into": "Name", "secret": true}));
        assert_verified(&typed, json!(true));
        let typed = phone.types(json!({"text": "hunter2", "into": "Code", "secret": true}));
        assert_verified(&typed, json!(false));
        let typed = phone.types(json!({"text": "3", "into": "Name", "secret": true}));
        assert_verified(&typed, json!(true));
        let typed = phone.types(json!({"text": "four", "into": "Notes", "secret": true}));
        assert_verified(&typed, json!(true));
    }
}

// Things that go wrong

#[test]
fn a_person_who_takes_over_ends_it_and_nothing_is_tried_again() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        // It waits for the focus when the person comes.
        let id = phone.send("type_text", json!({"text": "Ada", "into": "Notes"}));
        phone
            .helper
            .wait(|event| event["t"] == "agent.touch" && event["phase"] == "up");
        phone.helper.touch("down", 0.99);
        phone.helper.touch("up", 0.99);
        let typed = phone.result(id);
        refusal(&typed, "HUMAN_TAKEOVER");
        std::thread::sleep(Duration::from_millis(1500));
        phone.helper.start_agent(GRANT, "act");
        assert_eq!(phone.says("notes").unwrap_or_default(), "", "{kind:?}");
    }
}

#[test]
fn a_phone_that_hangs_up_in_the_middle_leaves_it_open_what_arrived() {
    for kind in BOTH {
        let mut outcomes = Vec::new();
        // The two taps before it take two writes each, and so does the one on the field.
        for writes in 5..=8 {
            let mut phone = Phone::with(kind, &format!("link=drops_after:{writes}"));
            phone.open("Fields");
            let typed = phone.types(json!({"text": "Ada", "into": "Notes"}));
            outcomes.push(typed["error"]["code"].as_str().unwrap_or("ok").to_owned());
        }
        assert!(
            outcomes.contains(&"UNKNOWN_OUTCOME".into()),
            "{kind:?} {outcomes:?}"
        );
        assert!(!outcomes.contains(&"HUMAN_TAKEOVER".into()), "{outcomes:?}");
    }
}

#[test]
fn nothing_is_typed_where_nothing_can_be_read() {
    for kind in BOTH {
        let mut phone = Phone::with(kind, "tree=busy");
        let typed = phone.types(json!({"text": "Ada", "into": "Name"}));
        refusal(&typed, "TREE_BUSY");
    }
}

#[test]
fn whoever_may_only_look_neither_types_nor_turns() {
    let mut phone = Phone::on(Iphone, "Fields");
    phone.helper.send(json!({"t": "agent.stop"}));
    phone.helper.start_agent(GRANT, "view");
    let typed = phone.types(json!({"text": "Ada", "into": "Name"}));
    refusal(&typed, "NOT_PERMITTED");
    let turned = phone.call("set_orientation", json!({"to": "landscape"}));
    refusal(&turned, "NOT_PERMITTED");
}

// Turning

#[test]
fn the_phone_turns_and_the_next_tap_lands_on_the_turned_picture() {
    for kind in BOTH {
        let mut phone = Phone::new(kind);
        phone.tap("Demo");
        for (to, size, count) in [("landscape", LANDSCAPE, 1), ("portrait", PORTRAIT, 2)] {
            let id = phone.send("set_orientation", json!({ "to": to }));
            // As long as the first frame of the new picture takes.
            std::thread::sleep(Duration::from_millis(400));
            phone.shows(size);
            let turned = phone.result(id);
            assert_eq!(turned["ok"]["orientation"], to, "{turned}");
            assert_eq!(turned["ok"]["changed"], true);
            let told = text(&turned);
            assert!(
                told.starts_with(&format!("The phone is in {to} now")),
                "{told}"
            );
            assert!(!told.contains("has not turned yet"), "{told}");
            let tapped = phone.tap("Count");
            assert!(
                text(&tapped).contains(&format!("Count: {count}")),
                "{tapped}"
            );
        }
        let again = phone.call("set_orientation", json!({"to": "portrait"}));
        assert_eq!(again["ok"]["orientation"], "portrait");
        assert!(text(&again).contains("already"), "{again}");
    }
}

#[test]
fn nothing_is_touched_while_the_picture_is_the_old_one() {
    for kind in BOTH {
        let mut phone = Phone::new(kind);
        phone.tap("Demo");
        let turned = phone.call("set_orientation", json!({"to": "landscape"}));
        assert_eq!(turned["ok"]["orientation"], "landscape");
        assert!(text(&turned).contains("has not turned yet"), "{turned}");
        let tapped = phone.call("tap_text", json!({"text": "Count"}));
        let why = refusal(&tapped, "PHONE_NOT_READY");
        assert!(why.contains("the picture"), "{why}");
        assert!(phone.line("Count:").contains("Count: 0"));

        // It comes while the next tap is waiting.
        let id = phone.send("tap_text", json!({"text": "Count"}));
        std::thread::sleep(Duration::from_millis(300));
        phone.shows(LANDSCAPE);
        let tapped = phone.result(id);
        assert!(text(&tapped).contains("Count: 1"), "{kind:?} {tapped}");
    }
}

/// A phone in landscape since "Demo" came up, and a picture that has not turned with it, on this page.
fn turned_by_itself(kind: Kind, side: &str, page: &str) -> Phone {
    let mut phone = Phone::with(kind, side);
    phone.tap("Demo");
    phone.shows(LANDSCAPE);
    phone.tap(page);
    phone.shows(PORTRAIT);
    phone
}

fn fingers(events: &[Value]) -> usize {
    let is_down = |event: &&Value| event["t"] == "agent.touch" && event["phase"] == "down";
    events.iter().filter(is_down).count()
}

#[test]
fn no_field_is_tapped_while_picture_and_phone_have_two_directions() {
    for side in ["turned=left", "turned=right"] {
        let mut phone = turned_by_itself(Iphone, side, "Fields");
        for into in [json!("Notes"), json!({"id": "notes"}), point(0.5, 0.57)] {
            let before = phone.heard.len();
            let typed = phone.types(json!({"text": "Ada", "into": into}));
            let why = refusal(&typed, "PHONE_NOT_READY");
            assert!(why.contains("it was turned"), "{why}");
            assert_eq!(fingers(&phone.heard[before..]), 0, "{side} {into}");
        }
        let screen = phone.observe();
        assert!(!text(&screen).contains("focused"), "{side}: {screen}");

        // The picture comes a moment later.
        let id = phone.send("type_text", json!({"text": "Ada", "into": "Notes"}));
        std::thread::sleep(Duration::from_millis(300));
        phone.shows(LANDSCAPE);
        assert_verified(&phone.result(id), json!(true));
        assert_eq!(phone.says("notes").as_deref(), Some("Ada"), "{side}");

        // No finger is needed where the keyboard is already.
        phone.shows(PORTRAIT);
        let typed = phone.types(json!({"text": " L"}));
        assert_verified(&typed, json!(true));
        let typed = phone.types(json!({"text": ".", "into": "Notes"}));
        assert_verified(&typed, json!(true));
        assert_eq!(phone.says("notes").as_deref(), Some("Ada L."), "{side}");
    }
}

fn point(x: f64, y: f64) -> Value {
    json!({"observation_id": "o1", "x": x, "y": y})
}

/// Without a finger nothing on an Android phone would notice.
#[test]
fn a_point_of_a_picture_is_no_field_of_the_other_direction() {
    let mut phone = turned_by_itself(Android, "turned=left", "Fields");
    for y in [0.2, 0.3, 0.4, 0.5, 0.575, 0.65] {
        let typed = phone.types(json!({"text": "Ada", "into": point(0.5, y)}));
        let why = refusal(&typed, "PHONE_NOT_READY");
        assert!(why.contains("it was turned"), "{why}");
    }
    assert!(!text(&phone.observe()).contains("Ada"));
}

#[test]
fn a_point_of_a_picture_ends_when_the_phone_turns_before_the_text() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        let turn = json!({"tool": "set_orientation", "args": {"to": "landscape"}});
        let args = json!({"text": "Ada", "into": point(0.5, 0.575)});
        let types = json!({"tool": "type_text", "args": args});
        let id = phone.send("batch", json!({"steps": [turn, types]}));
        std::thread::sleep(Duration::from_millis(400));
        phone.shows(LANDSCAPE);
        let typed = phone.result(id);
        let why = refusal(&typed, "STALE_REF");
        assert!(why.contains("was turned after o1"), "{why}");
        assert!(!text(&phone.observe()).contains("Ada"), "{kind:?}");
    }
}

/// Home is upright again before the picture was ever turned.
#[test]
fn a_picture_that_never_turned_is_not_waited_for_when_the_phone_is_back() {
    for kind in BOTH {
        for asks in [true, false] {
            let mut phone = Phone::new(kind);
            phone.tap("Demo");
            phone.call("set_orientation", json!({"to": "landscape"}));
            phone.call("press", json!({"key": "home"}));
            if asks {
                let turned = phone.call("set_orientation", json!({"to": "portrait"}));
                assert!(text(&turned).contains("already"), "{turned}");
            }
            let begun = Instant::now();
            phone.tap("Settings");
            let waited = begun.elapsed();
            assert!(waited < Duration::from_millis(2500), "{waited:?}");
        }
    }
}

/// Home stays upright, whatever the phone does. The next app would show it.
#[test]
fn a_phone_that_is_turned_behind_an_upright_screen_is_turned_back() {
    for kind in BOTH {
        for back in [true, false] {
            let mut phone = Phone::new(kind);
            phone.tap("Demo");
            phone.call("set_orientation", json!({"to": "landscape"}));
            phone.call("press", json!({"key": "home"}));
            if back {
                let turned = phone.call("set_orientation", json!({"to": "portrait"}));
                assert_eq!(
                    turned["ok"],
                    json!({"sent": true, "changed": false, "orientation": "portrait"})
                );
                let told = text(&turned);
                assert!(told.contains("nothing on it changed"), "{told}");
                assert!(told.contains("not held in landscape any more"), "{told}");
            }
            phone.tap("Demo");
            let is = if back { "portrait" } else { "landscape" };
            let shown = phone.call("set_orientation", json!({ "to": is }));
            assert_eq!(shown["ok"]["changed"], false, "{kind:?} {shown}");
        }
    }
}

/// The person may have turned the phone in between. A point goes by the picture that is there.
#[test]
fn a_new_permission_does_not_wait_for_an_old_picture() {
    let mut phone = Phone::new(Android);
    phone.tap("Demo");
    phone.call("set_orientation", json!({"to": "landscape"}));
    phone.helper.start_agent(GRANT, "act");
    let count = json!({"observation_id": "o1", "x": 0.25, "y": 0.145});
    let tapped = phone.call("tap", json!({ "at": count }));
    assert!(text(&tapped).contains("Count: 1"), "{tapped}");
}

/// The app cancels a call by giving a new permission.
#[test]
fn a_turn_that_was_cancelled_still_keeps_the_finger_from_the_old_picture() {
    let mut phone = Phone::new(Iphone);
    phone.tap("Demo");
    let turning = phone.send("set_orientation", json!({"to": "landscape"}));
    std::thread::sleep(Duration::from_millis(300));
    phone.helper.start_agent(GRANT, "act");
    refusal(&phone.result(turning), "HUMAN_TAKEOVER");
    let id = phone.send("tap_text", json!({"text": "Count"}));
    std::thread::sleep(Duration::from_millis(300));
    phone.shows(LANDSCAPE);
    let tapped = phone.result(id);
    assert!(text(&tapped).contains("Count: 1"), "{tapped}");
}

#[test]
fn an_app_that_does_not_turn_is_told_and_the_phone_stays_as_it_is() {
    for kind in BOTH {
        let mut phone = Phone::new(kind);
        for (app, who) in [("", "the home screen"), ("Settings", "“Settings”")] {
            if !app.is_empty() {
                phone.tap(app);
            }
            let begun = Instant::now();
            let turned = phone.call("set_orientation", json!({"to": "landscape"}));
            assert_eq!(turned["ok"]["orientation"], "portrait", "{turned}");
            assert_eq!(turned["ok"]["changed"], false);
            let told = text(&turned);
            assert!(
                told.contains("did not turn") && told.contains(who),
                "{told}"
            );
            assert!(
                begun.elapsed() < Duration::from_secs(2),
                "nothing to wait for"
            );
        }
        let tapped = phone.tap("蓝牙");
        assert!(text(&tapped).contains("on"), "{tapped}");
    }
}

#[test]
fn nothing_turns_the_phone_back() {
    for kind in BOTH {
        let mut phone = Phone::new(kind);
        phone.tap("Demo");
        let id = phone.send("set_orientation", json!({"to": "landscape"}));
        std::thread::sleep(Duration::from_millis(200));
        phone.shows(LANDSCAPE);
        phone.result(id);
        phone.helper.touch("down", 0.99);
        phone.helper.touch("up", 0.99);
        phone.helper.wait(|event| event["t"] == "agent.revoked");
        phone.helper.start_agent(GRANT, "act");
        let observed = phone.observe();
        assert_eq!(observed["ok"]["screen"]["orientation"], "landscape");
        phone.helper.send(json!({"t": "agent.stop"}));
        phone.helper.start_agent(GRANT, "act");
        let observed = phone.observe();
        assert_eq!(observed["ok"]["screen"]["orientation"], "landscape");
    }
}

// What changes by itself

#[test]
fn a_turn_that_was_not_needed_keeps_what_is_known_of_a_stopwatch() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Stopwatch");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(phone.tap("Nothing")["ok"]["changed"], false);
        let turned = phone.call("set_orientation", json!({"to": "portrait"}));
        assert_eq!(turned["ok"]["changed"], false, "{turned}");
        let tapped = phone.tap("Nothing");
        assert_eq!(tapped["ok"]["changed"], false, "{kind:?}: {tapped}");
    }
}

#[test]
fn emptying_a_field_is_not_told_as_typing() {
    for kind in BOTH {
        let mut phone = Phone::on(kind, "Fields");
        phone.types(json!({"text": "Ada", "into": "Notes"}));
        let emptied = phone.types(json!({"text": "", "into": "Notes", "clear": true}));
        assert_verified(&emptied, json!(true));
        let told = text(&emptied);
        assert!(told.starts_with("Emptied “Notes” (text_field). "), "{told}");
        assert!(told.contains("“Notes” is empty"), "{told}");
        assert!(
            !told.contains("Typed") && !told.contains("text now"),
            "{told}"
        );
    }
}
