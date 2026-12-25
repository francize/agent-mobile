//! What an outside agent gets to see of a phone and what each of its actions says, for both kinds of simulated phones
//! and for everything that goes wrong with them. docs/development.md describes their screens.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

const BOTH: [&str; 2] = ["", "platform=android"];
const GRANT: u64 = 7;
const PORTRAIT: (u32, u32) = (1206, 2622);
const LANDSCAPE: (u32, u32) = (2622, 1206);
/// Room for a busy machine. What is cut short would take longer, or its answer would be another one.
const AT_ONCE: Duration = Duration::from_secs(2);

struct Agent {
    helper: Helper,
    id: u64,
}

impl Agent {
    /// The phone is connected, and a person agreed.
    fn on(words: &str) -> Self {
        let mut agent = Self::unasked(words);
        agent.helper.start_agent(GRANT, "act");
        agent
    }

    /// The same before anybody was asked.
    fn unasked(words: &str) -> Self {
        let mut agent = Self {
            helper: Helper::simulating(words),
            id: 0,
        };
        agent.helper.wait_type("skydive.account");
        agent.frame(PORTRAIT);
        agent.connect();
        agent
    }

    /// On a page of "Demo".
    fn at(words: &str, page: &str) -> Self {
        let mut agent = Self::on(words);
        agent.tap("Demo");
        agent.tap(page);
        agent
    }

    fn connect(&mut self) {
        self.connect_to("demo");
    }

    fn connect_to(&mut self, udid: &str) {
        self.helper.send(json!({"t": "connect", "udid": udid}));
        self.helper.wait(|e| *e == control("ready"));
    }

    /// Somebody taps next to everything, in the picture of this Mac.
    fn person_taps(&mut self) {
        self.helper.touch("down", 0.99);
        self.helper.touch("up", 0.99);
    }

    fn frame(&mut self, (w, h): (u32, u32)) {
        self.helper.send(json!({"t": "geometry", "w": w, "h": h}));
    }

    fn begin(&mut self, tool: &str, args: Value) -> u64 {
        self.id += 1;
        self.helper.call(GRANT, self.id, tool, args);
        self.id
    }

    fn ask(&mut self, tool: &str, args: Value) -> Value {
        let id = self.begin(tool, args);
        self.helper.result(id)
    }

    /// It has to work.
    fn act(&mut self, tool: &str, args: Value) -> Value {
        let result = self.ask(tool, args);
        assert!(result.get("ok").is_some(), "{result}");
        result
    }

    fn tap(&mut self, text: &str) -> Value {
        self.act("tap_text", json!({"text": text}))
    }

    /// It has to fail, and before the phone is touched.
    fn miss(&mut self, tool: &str, args: Value) -> Value {
        let id = self.begin(tool, args);
        let mut seen = self.helper.wait_result(id);
        assert!(phases(&seen).is_empty(), "{seen:#?}");
        seen.pop().unwrap()
    }

    fn observe(&mut self) -> Value {
        self.act("observe", json!({}))
    }

    fn shows(&mut self, text: &str) -> bool {
        self.observe()["text"].as_str().unwrap().contains(text)
    }
}

fn phases(events: &[Value]) -> Vec<&str> {
    let touches = of_type(events, "agent.touch").into_iter();
    touches.map(|e| e["phase"].as_str().unwrap()).collect()
}

fn code(result: &Value) -> &str {
    assert!(result.get("ok").is_none(), "{result}");
    result["error"]["code"].as_str().unwrap()
}

fn message(result: &Value) -> &str {
    result["error"]["message"].as_str().unwrap()
}

fn text(result: &Value) -> &str {
    result["text"].as_str().unwrap()
}

fn what(result: &Value) -> Vec<&str> {
    let lines = result["ok"]["what"].as_array().into_iter().flatten();
    lines.map(|line| line.as_str().unwrap()).collect()
}

fn point(observation: &str, x: f64, y: f64) -> Value {
    json!({"observation_id": observation, "x": x, "y": y})
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

// Reading

#[test]
fn both_kinds_of_phones_list_their_controls_in_the_same_words() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        assert!(text(&agent.observe()).contains("the home screen"));
        agent.tap("Demo");
        let seen = agent.observe();
        assert_eq!(seen["ok"]["app"]["name"], "Demo", "{words}");
        assert_eq!(seen["ok"]["complete"], true);
        let text = text(&seen);
        assert!(!text.contains('{'), "no JSON: {text}");
        assert!(text.lines().next().unwrap().contains("portrait"), "{text}");
        let line = |name: &str| {
            let line = text.lines().find(|line| line.contains(name));
            line.unwrap_or_else(|| panic!("{name} is not in {text}"))
        };
        assert!(line("“Count”").contains("button"));
        assert!(line("“Unavailable”").contains("disabled"));
        assert!(line(" switch ").contains("“Wi-Fi” off"), "{text}");

        agent.act("tap", json!({"at": {"id": "wifi"}}));
        assert!(agent.shows("“Wi-Fi” on"), "{words}");
    }
}

#[test]
fn a_screen_that_was_not_read_to_its_end_says_so() {
    for words in ["tree=cut", "platform=android,tree=cut"] {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let seen = agent.observe();
        assert_eq!(seen["ok"]["complete"], false);
        assert!(text(&seen).contains("not complete"), "{seen}");
        let missed = agent.miss("tap_text", json!({"text": "Gestures"}));
        assert_eq!(code(&missed), "NOT_FOUND");
        assert!(
            message(&missed).contains("could not be read to its end"),
            "{missed}"
        );
        let nothing = agent.tap("Nothing");
        assert_eq!(nothing["ok"]["changed"], false);
        assert!(
            text(&nothing).contains("could not be read to its end"),
            "{nothing}"
        );
    }
}

/// "Sounds" is further down than the reading got, and "Count" looks like it.
#[test]
fn what_comes_close_does_not_hide_that_a_part_was_not_read() {
    for words in ["tree=cut", "platform=android,tree=cut"] {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let wait = json!({"target": "Sounds", "timeout_s": 0});
        let missed = [
            agent.miss("tap_text", json!({"text": "Sounds"})),
            agent.miss("wait_for", wait),
        ];
        for missed in missed {
            let candidates = &missed["error"]["data"]["candidates"];
            assert_eq!(candidates[0]["label"], "Count", "{missed}");
            for part in ["could not be read to its end", "The candidates are"] {
                assert!(message(&missed).contains(part), "{missed}");
            }
        }
    }
}

/// Nobody has looked whether there is a second one.
#[test]
fn a_control_that_was_found_in_a_part_of_the_screen_may_not_be_the_only_one() {
    const OTHERS: &str = " There may be a second control that fits, in the part of the screen \
                          that was not read.";
    for words in ["tree=cut", "platform=android,tree=cut"] {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let count = json!({"label": "Count"});
        let by_text = [
            agent.tap("Count"),
            agent.act("double_tap", json!({ "at": count })),
            agent.act("swipe", json!({"from": count, "to": {"label": "Nothing"}})),
        ];
        for done in by_text {
            assert!(text(&done).ends_with(OTHERS), "{done}");
        }
        // The agent has chosen this very one.
        let seen = agent.observe();
        let id = seen["ok"]["observation_id"].as_str().unwrap();
        let line = text(&seen)
            .lines()
            .find(|line| line.contains("button “Count”"));
        let reference = line.unwrap().split(' ').next().unwrap();
        let at = json!({"observation_id": id, "ref": reference});
        let chosen = agent.act("tap", json!({ "at": at }));
        assert!(!text(&chosen).contains(OTHERS), "{chosen}");
        let at = point(id, 0.5, 0.5);
        let chosen = agent.act("tap", json!({ "at": at }));
        assert!(!text(&chosen).contains(OTHERS), "{chosen}");
        // Where “Fields” is, which was not read either.
        agent.act("tap", json!({"at": point(id, 0.19, 0.83)}));
        let name = json!({"text": "Ann", "into": "Name"});
        let typed = agent.act("type_text", name);
        assert!(text(&typed).contains(OTHERS), "{typed}");
    }
    let mut agent = Agent::on("");
    agent.tap("Demo");
    assert!(!text(&agent.tap("Count")).contains(OTHERS));
}

/// A comma is not a new line, and an empty line is one too.
#[test]
fn the_lines_of_a_field_are_told_as_they_are() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Fields");
        let letter = json!({"text": "Dear Ann,\nsee you\n\nBob", "into": "Notes"});
        let typed = agent.act("type_text", letter);
        let says = r"“Dear Ann,\nsee you\n\nBob”";
        assert!(
            text(&typed).contains(&format!("“Notes” says {says}")),
            "{typed}"
        );
        let seen = agent.observe();
        assert!(text(&seen).contains(&format!("“Notes” = {says}")), "{seen}");
    }
}

#[test]
fn another_tool_that_reads_the_screen_leaves_only_coordinates() {
    let mut agent = Agent::on("platform=android,tree=busy");
    for (tool, args) in [
        ("observe", json!({})),
        ("tap_text", json!({"text": "Demo"})),
        ("tap", json!({"at": {"id": "count"}})),
        (
            "swipe",
            json!({"from": {"label": "Demo"}, "to": point("o1", 0.5, 0.5)}),
        ),
    ] {
        let busy = agent.miss(tool, args);
        assert_eq!(code(&busy), "TREE_BUSY", "{tool}");
        assert!(message(&busy).contains("automation tool"), "{busy}");
    }
    for (tool, args) in [
        ("tap", json!({"at": point("o1", 0.5, 0.5)})),
        ("press", json!({"key": "home"})),
        (
            "swipe",
            json!({"from": point("o1", 0.5, 0.5), "to": point("o1", 0.5, 0.2)}),
        ),
    ] {
        let blind = agent.act(tool, args);
        assert_eq!(blind["ok"]["changed"], false, "{tool}");
        assert_eq!(
            blind["ok"]["uncovered"],
            json!([[0.0, 0.0, 1.0, 1.0]]),
            "for a picture"
        );
        assert!(text(&blind).contains("could not be read"), "{blind}");
    }
}

#[test]
fn an_app_that_hangs_does_not_answer_and_can_be_read_again_later() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Shop");
        let frozen = agent.ask("tap_text", json!({"text": "Freeze"}));
        assert_eq!(code(&frozen), "UNKNOWN_OUTCOME", "{words}");
        assert!(message(&frozen).contains("Do not repeat it"), "{frozen}");
        // It hangs for three seconds after the tap, and two of them are over.
        let began = Instant::now();
        let hangs = agent.miss("observe", json!({}));
        assert_eq!(code(&hangs), "APP_NOT_RESPONDING", "{words}");
        assert!(began.elapsed() < Duration::from_secs(4));

        assert!(agent.shows("“Freeze”"), "{words}");
    }
}

#[test]
fn touches_reach_a_phone_whose_app_hangs() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Shop");
        let id = agent.begin("tap_text", json!({"text": "Freeze"}));
        agent
            .helper
            .wait(|e| e["t"] == "agent.touch" && e["phase"] == "up");
        agent.begin("cancel", json!({"id": id}));
        // Reading takes its whole time, and then the finger goes down all the same.
        let tapped = agent.act("tap", json!({"at": point("o1", 0.5, 0.5)}));
        assert_eq!(tapped["ok"]["sent"], true, "{words}");
        pause(1000);
        assert!(agent.shows("Freeze"), "{words}");
    }
}

// Finding and tapping

#[test]
fn the_same_text_comes_before_one_that_contains_it() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        // "Count: 0" is there too.
        let tapped = agent.tap("count");
        assert_eq!(tapped["ok"]["hit"]["label"], "Count");
        assert_eq!(what(&tapped), ["“Count: 0” became “Count: 1”"]);
        assert_eq!(
            text(&tapped),
            "Tapped “Count” (button). “Count: 0” became “Count: 1”."
        );
        // Only a part of its name.
        let tapped = agent.tap("Gest");
        assert_eq!(tapped["ok"]["hit"]["label"], "Gestures");
    }
}

#[test]
fn a_field_is_found_by_what_it_asks_for() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Fields");
        let seen = agent.observe();
        let line = text(&seen).lines().find(|line| line.contains("text_field"));
        let hint = line.unwrap().split(['“', '”']).nth(1).unwrap().to_owned();
        let tapped = agent.tap(&hint);
        assert_eq!(tapped["ok"]["hit"]["role"], "text_field");
        assert!(what(&tapped)[0].contains("focused"), "{tapped}");
    }
}

#[test]
fn several_that_fit_are_candidates_and_none_is_tapped() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let several = agent.miss("tap_text", json!({"text": "Edit"}));
        assert_eq!(code(&several), "AMBIGUOUS");
        let data = &several["error"]["data"];
        let candidates = data["candidates"].as_array().unwrap();
        let beside: Vec<&Value> = candidates.iter().map(|one| &one["beside"]).collect();
        assert_eq!(beside, ["Notifications", "Sounds", "Privacy"], "{words}");

        // Any of the ways that the error names.
        let at = json!({"observation_id": data["observation_id"], "ref": candidates[1]["ref"]});
        let tapped = agent.act("tap", json!({"at": at}));
        assert_eq!(
            what(&tapped),
            ["“Editing: nothing” became “Editing: Sounds”"]
        );
        let row = json!({"text": "Edit", "same_row_as": "Privacy"});
        let tapped = agent.act("tap_text", row);
        assert_eq!(
            what(&tapped),
            ["“Editing: Sounds” became “Editing: Privacy”"]
        );
        let missed = agent.miss("tap_text", json!({"text": "Edit", "role": "switch"}));
        assert_eq!(code(&missed), "NOT_FOUND");
    }
}

#[test]
fn what_is_not_there_disabled_or_outside_is_not_tapped() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let missed = agent.miss("tap_text", json!({"text": "Zeppelin"}));
        assert_eq!(code(&missed), "NOT_FOUND");
        assert_eq!(
            missed["error"].get("data"),
            None,
            "no list without candidates"
        );
        let disabled = agent.miss("tap_text", json!({"text": "Unavailable"}));
        assert_eq!(code(&disabled), "INVALID_ARGUMENT");
        assert!(message(&disabled).contains("is disabled"), "{disabled}");
        agent.tap("List");
        let outside = agent.miss("tap_text", json!({"text": "Row 42"}));
        assert_eq!(code(&outside), "NOT_FOUND");
    }
}

#[test]
fn a_switch_says_what_it_is_now() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Settings");
        for state in ["on", "off"] {
            let tapped = agent.tap("蓝牙");
            assert_eq!(tapped["ok"]["hit"]["role"], "switch");
            assert_eq!(what(&tapped), [format!("“蓝牙” is {state}")]);
            assert_eq!(
                text(&tapped),
                format!("Tapped “蓝牙” (switch). It is {state} now.")
            );
        }
    }
}

#[test]
fn a_part_of_a_joined_label_is_enough() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Settings");
        let tapped = agent.tap("MyNet");
        assert_eq!(tapped["ok"]["hit"]["label"], "WLAN，MyNet");
        assert_eq!(what(&tapped), ["“已连接” appeared"]);
    }
}

#[test]
fn a_tap_without_an_effect_says_that_nothing_changed() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let tapped = agent.tap("Nothing");
        assert_eq!(tapped["ok"]["changed"], false);
        assert_eq!(text(&tapped), "Tapped “Nothing” (button). Nothing changed.");
    }
}

/// The stopwatch is told, and as nothing that the tap did.
fn only_the_stopwatch_ran(tapped: &Value) {
    assert_eq!(tapped["ok"]["changed"], false, "{tapped}");
    let what = what(tapped);
    assert_eq!(what.len(), 1, "{tapped}");
    assert!(
        what[0].ends_with("which also changes by itself"),
        "{tapped}"
    );
}

#[test]
fn a_stopwatch_is_no_effect_of_a_tap() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Stopwatch");
        // The screen after the last action is all that it takes, or what was observed since.
        for looks in [false, true] {
            pause(300);
            if looks {
                agent.observe();
                pause(300);
            }
            only_the_stopwatch_ran(&agent.tap("Nothing"));
        }
        let gone = agent.tap("Back");
        assert_eq!(gone["ok"]["changed"], true);
    }
}

/// Between two of them the stopwatch does not get to move on.
#[test]
fn a_stopwatch_stays_one_when_calls_follow_each_other_at_once() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Stopwatch");
        pause(1000);
        for _ in 0..6 {
            only_the_stopwatch_ran(&agent.tap("Nothing"));
        }
        agent.observe();
        only_the_stopwatch_ran(&agent.tap("Nothing"));
    }
}

#[test]
fn a_refused_call_does_not_make_a_stopwatch_an_effect() {
    let at = point("o1", 0.5, 0.5);
    let frame = [0.1, 0.1, 0.9, 0.9];
    let long = "M0 0".to_owned() + &" H9 H0".repeat(60);
    let refused = [
        ("tap_text", json!({"text": "Moon"})),
        ("tap", json!({"at": {"x": 0.5, "y": 0.5}})),
        ("long_press", json!({"at": "Nothing", "hold_ms": 20000})),
        ("swipe", json!({"from": at, "to": at})),
        ("press", json!({"key": "siri"})),
        ("press", json!({"key": "back"})),
        (
            "draw",
            json!({"path": "", "view_box": [0, 0, 9, 9], "frame": frame}),
        ),
        (
            "draw",
            json!({"path": long, "view_box": [0, 0, 9, 9], "frame": frame}),
        ),
        ("teleport", json!({})),
        ("open_app", json!({"name": "Stopwach"})),
        ("stop_app", json!({"name": "Stopwach"})),
        (
            "open_url",
            json!({"url": "https://example.com", "app": "Stopwach"}),
        ),
        ("inspect_app", json!({"name": "Stopwach"})),
    ];
    let mut agent = Agent::at("", "Stopwatch");
    for (tool, args) in refused {
        pause(300);
        agent.miss(tool, args.clone());
        let tapped = agent.tap("Nothing");
        assert_eq!(tapped["ok"]["changed"], false, "{tool} {args}: {tapped}");
        // Nothing of what was known before is needed for this.
        agent.tap("Back");
        agent.tap("Stopwatch");
    }
}

/// The person was asked whether this app may go, and said no.
#[test]
fn a_question_about_an_app_does_not_make_a_stopwatch_an_effect() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Stopwatch");
        pause(300);
        agent.act("inspect_app", json!({"name": "Shop"}));
        only_the_stopwatch_ran(&agent.tap("Nothing"));
    }
}

#[test]
fn a_file_that_was_fetched_does_not_make_a_stopwatch_an_effect() {
    let here = std::env::temp_dir().join(format!("fetched-{}", std::process::id()));
    std::fs::write(&here, "a").unwrap();
    let there = "/sdcard/Download/fetched.txt";
    let mut agent = Agent::at("platform=android", "Stopwatch");
    agent.act("push_file", json!({"from": here, "to": there}));
    agent.observe();
    pause(300);
    agent.act("pull_file", json!({"from": there, "to": here}));
    std::fs::remove_file(&here).unwrap();
    only_the_stopwatch_ran(&agent.tap("Nothing"));
}

#[test]
fn what_an_action_did_is_not_taken_for_a_change_by_itself() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        for count in 1..=3 {
            let tapped = agent.tap("Count");
            assert_eq!(tapped["ok"]["changed"], true);
            let now = format!("“Count: {}” became “Count: {count}”", count - 1);
            assert_eq!(what(&tapped), [now]);
        }
        // Not even when a person did it meanwhile.
        agent
            .helper
            .send(json!({"t": "touch", "phase": "down", "x": 0.25, "y": 0.145}));
        agent
            .helper
            .send(json!({"t": "touch", "phase": "up", "x": 0.25, "y": 0.145}));
        agent.helper.wait_type("agent.revoked");
        agent.helper.start_agent(GRANT, "act");
        let tapped = agent.tap("Count");
        assert_eq!(what(&tapped), ["“Count: 4” became “Count: 5”"]);
        assert_eq!(tapped["ok"]["changed"], true);
    }
}

#[test]
fn another_app_in_front_is_told() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        assert_eq!(what(&agent.tap("Shop")), ["Shop opened"]);
        // It has crashed, but all that can be seen is what a person sees who leaves an app.
        assert_eq!(what(&agent.tap("Crash")), ["Shop is not in front any more"]);
        agent.tap("Demo");
        let home = agent.act("press", json!({"key": "home"}));
        assert_eq!(what(&home), ["Demo is not in front any more"]);
        assert_eq!(text(&home), "Pressed home. Demo is not in front any more.");
    }
}

#[test]
fn a_reference_is_worth_nothing_once_anything_changed() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let seen = agent.observe();
        let line = text(&seen).lines().find(|line| line.contains("“Count”"));
        let reference = line.unwrap().split(' ').next().unwrap();
        let at = json!({"observation_id": seen["ok"]["observation_id"], "ref": reference});
        let tapped = agent.act("tap", json!({"at": at}));
        assert_eq!(tapped["ok"]["hit"]["label"], "Count");
        let stale = agent.miss("tap", json!({"at": at}));
        assert_eq!(code(&stale), "STALE_REF");
        assert!(message(&stale).contains("observe again"), "{stale}");
        assert!(agent.shows("Count: 1"));
    }
}

/// The screen is the same, but nobody knows that. Only refs compare it.
#[test]
fn points_end_when_somebody_else_had_the_phone() {
    type Happens = fn(&mut Agent);
    let meanwhile: [(&str, Happens); 8] = [
        ("a person took over", |agent| {
            agent.person_taps();
            agent.helper.wait_type("agent.revoked");
        }),
        ("and nobody has heard of it yet", Agent::person_taps),
        ("a person came while it was quiet", |agent| {
            agent.act("rest", json!({}));
            agent.person_taps();
        }),
        ("the person does something for the agent", |agent| {
            agent.act("rest", json!({"handed_over": true}));
        }),
        ("the same after it was quiet", |agent| {
            agent.act("rest", json!({}));
            agent.act("rest", json!({"handed_over": true}));
        }),
        ("a person ended it", |agent| {
            agent.helper.send(json!({"t": "agent.stop"}));
        }),
        ("another phone", |agent| agent.connect_to("second")),
        ("the phone was away", |agent| {
            agent.helper.send(json!({"t": "disconnect"}));
            agent.helper.wait(|e| *e == control("closed"));
            agent.connect();
        }),
    ];
    for (why, happens) in meanwhile {
        let mut agent = Agent::on("");
        agent.tap("Demo");
        let seen = agent.observe();
        let id = seen["ok"]["observation_id"].as_str().unwrap();
        happens(&mut agent);
        agent.helper.start_agent(GRANT, "act");
        let stale = agent.miss("tap", json!({"at": point(id, 0.25, 0.145)}));
        assert_eq!(code(&stale), "STALE_REF", "{why}: {stale}");
    }
}

#[test]
fn points_outlast_a_quiet_time_and_a_cancelled_call() {
    let mut agent = Agent::on("");
    agent.tap("Demo");
    let seen = agent.observe();
    let at = point(seen["ok"]["observation_id"].as_str().unwrap(), 0.25, 0.145);
    agent.act("rest", json!({}));
    agent.helper.start_agent(GRANT, "act");
    let tapped = agent.act("tap", json!({ "at": at }));
    assert_eq!(what(&tapped), ["“Count: 0” became “Count: 1”"]);

    let waiting = agent.begin("wait_for", json!({"target": "Nobody"}));
    agent.helper.start_agent(GRANT, "act");
    agent.helper.result(waiting);
    let tapped = agent.act("tap", json!({ "at": at }));
    assert_eq!(what(&tapped), ["“Count: 1” became “Count: 2”"]);
}

#[test]
fn where_no_control_is_a_picture_has_to_tell() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Drawing");
        let line =
            json!({"path": "M0 0 L9 9", "view_box": [0, 0, 9, 9], "frame": [0.2, 0.4, 0.8, 0.7]});
        let drawn = agent.act("draw", line);
        assert_eq!(drawn["ok"]["changed"], false);
        assert!(!drawn["ok"]["uncovered"].as_array().unwrap().is_empty());
        assert!(
            text(&drawn).starts_with("Drew 1 stroke. No control changed."),
            "{drawn}"
        );
        // Not when the controls have the answer already.
        let shown = agent.tap("Show strokes");
        assert_eq!(shown["ok"]["changed"], true);
        assert!(shown["ok"].get("uncovered").is_none(), "{shown}");
        assert!(agent.shows("Stroke 1: 0.20 0.40 to 0.80 0.70"));
    }
}

// Gestures and buttons

#[test]
fn double_taps_and_long_presses_take_the_same_targets_as_a_tap() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Gestures");
        let tapped = agent.act("double_tap", json!({"at": "Double tap here"}));
        assert_eq!(what(&tapped), ["“Double taps: 0” became “Double taps: 1”"]);
        assert!(text(&tapped).starts_with("Double-tapped “Double tap here” (image)."));

        // Too short for the menu.
        let held = agent.act("long_press", json!({"at": "Photo", "hold_ms": 100}));
        assert!(!text(&held).contains("“Copy”"), "{held}");
        let began = Instant::now();
        let held = agent.act(
            "long_press",
            json!({"at": {"label": "Photo", "role": "image"}}),
        );
        assert!(
            began.elapsed() > Duration::from_millis(800),
            "without a time of its own"
        );
        assert!(what(&held).contains(&"“Copy” appeared"), "{held}");
        assert!(text(&held).starts_with("Held “Photo” (image)."), "{held}");
    }
}

#[test]
fn a_drag_goes_from_one_control_to_another() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Gestures");
        let (parcel, to) = (json!({"label": "Parcel"}), json!({"id": "box"}));
        // Without a hold nothing is picked up.
        let swiped = agent.act("swipe", json!({"from": parcel, "to": to}));
        assert_eq!(swiped["ok"]["changed"], false, "{swiped}");
        assert!(
            text(&swiped).starts_with("Swiped from “Parcel” (image) to “Box: empty” (text)."),
            "{swiped}"
        );
        let args = json!({"from": parcel, "to": to, "hold_ms": 600});
        let id = agent.begin("swipe", args);
        let mut seen = agent.helper.wait_result(id);
        let dragged = seen.pop().unwrap();
        assert_eq!(dragged["ok"]["hit"]["label"], "Parcel");
        assert_eq!(dragged["ok"]["changed"], true);
        assert!(
            what(&dragged).contains(&"“Box: empty” became “Box: parcel”"),
            "{dragged}"
        );
        assert!(
            text(&dragged).starts_with("Dragged from “Parcel” (image) to "),
            "{dragged}"
        );
        assert_eq!(phases(&seen).last(), Some(&"up"));

        let parcel = json!({"label": "Parcel", "role": "image"});
        let gone = agent.miss("swipe", json!({"from": parcel, "to": to}));
        assert_eq!(code(&gone), "NOT_FOUND");
        let nowhere = agent.miss("swipe", json!({"from": to, "to": {"label": "Moon"}}));
        assert_eq!(code(&nowhere), "NOT_FOUND");
    }
}

#[test]
fn a_swipe_by_coordinates_moves_a_list() {
    for words in BOTH {
        let mut agent = Agent::at(words, "List");
        let seen = agent.observe();
        let id = seen["ok"]["observation_id"].as_str().unwrap().to_owned();
        let args = json!({"from": point(&id, 0.5, 0.8), "to": point(&id, 0.5, 0.4)});
        let swiped = agent.act("swipe", args);
        assert_eq!(swiped["ok"]["changed"], true);
        assert!(
            swiped["ok"]["hit"]["label"]
                .as_str()
                .unwrap()
                .starts_with("Row")
        );
        assert!(agent.shows("Row 14"));
        assert!(!agent.shows("“Row 2”"));
        // Bare numbers could be from a screen that is long gone.
        let bare = json!({"from": {"x": 0.5, "y": 0.8}, "to": {"x": 0.5, "y": 0.4}});
        assert_eq!(code(&agent.miss("swipe", bare)), "INVALID_ARGUMENT");
    }
}

#[test]
fn every_part_of_a_drawing_is_a_stroke_of_its_own() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Drawing");
        let path = "M0 0 L10 0 m-10 5 q5 5 10 0 M0 10 l10 0";
        let args =
            json!({"path": path, "view_box": [0, 0, 10, 10], "frame": [0.2, 0.4, 0.8, 0.676]});
        assert!(text(&agent.act("draw", args)).starts_with("Drew 3 strokes."));
        agent.tap("Show strokes");
        for stroke in [
            "Stroke 1: 0.20 0.40 to 0.80 0.40",
            "Stroke 2: 0.20 0.54 to 0.80 0.54",
            "Stroke 3: 0.20 0.68 to 0.80 0.68",
        ] {
            assert!(agent.shows(stroke), "{words}: {stroke}");
        }
    }
}

#[test]
fn a_person_ends_a_drawing_half_way() {
    for words in BOTH {
        let mut agent = Agent::at(words, "Drawing");
        let path = "M0 0 H10 M0 1 H10 M0 2 H10 M0 3 H10 M0 4 H10 M0 5 H10 M0 6 H10 M0 7 H10";
        let args = json!({"path": path, "view_box": [0, 0, 10, 10], "frame": [0.1, 0.3, 0.9, 0.9]});
        let id = agent.begin("draw", args);
        let up = |e: &Value| e["t"] == "agent.touch" && e["phase"] == "up";
        agent.helper.wait(up);
        agent
            .helper
            .wait(|e| e["t"] == "agent.touch" && e["phase"] == "move");
        let touched = Instant::now();
        // Next to the paper.
        agent.helper.touch("down", 0.99);
        let seen = agent.helper.wait_result(id);
        assert!(touched.elapsed() < AT_ONCE);
        assert_eq!(phases(&seen).last(), Some(&"cancel"));
        assert_eq!(code(seen.last().unwrap()), "HUMAN_TAKEOVER");
        agent.helper.touch("up", 0.99);
        agent.helper.start_agent(GRANT, "act");
        agent.tap("Show strokes");
        assert!(agent.shows("Stroke 2: "), "{words}");
        assert!(!agent.shows("Stroke 3: "), "{words}: the rest is not drawn");
    }
}

#[test]
fn only_an_android_phone_goes_back() {
    let mut agent = Agent::at("platform=android", "List");
    let back = agent.act("press", json!({"key": "back"}));
    assert_eq!(back["ok"]["changed"], true);
    assert!(text(&back).starts_with("Pressed back. "), "{back}");
    assert!(agent.shows("“Count”"));

    let mut agent = Agent::at("", "List");
    let back = agent.miss("press", json!({"key": "back"}));
    assert_eq!(code(&back), "UNSUPPORTED");
    assert!(
        message(&back).contains("back button on the screen"),
        "{back}"
    );
}

#[test]
fn a_locked_phone_and_a_volume_nobody_sees_are_explained() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        let louder = agent.act("press", json!({"key": "volume_up"}));
        assert_eq!(louder["ok"]["changed"], false);
        assert!(text(&louder).contains("volume is now"), "{louder}");
        let locked = agent.act("press", json!({"key": "lock"}));
        assert_eq!(locked["ok"]["sent"], true);
        assert!(text(&locked).starts_with("Pressed lock. The screen of the phone is locked now"));
        assert!(
            !text(&locked).contains("Demo"),
            "it did not crash: {locked}"
        );
        let is_android = words.contains("android");
        assert_eq!(text(&locked).contains("an iPhone"), !is_android, "{locked}");
    }
}

#[test]
fn a_late_effect_and_a_new_page_are_part_of_the_result() {
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        assert_eq!(what(&agent.tap("Load")), ["“Loaded: 1” appeared"]);
        let page = agent.tap("Fields");
        let lines = what(&page);
        assert!(lines.len() <= 10, "{page}");
        assert!(lines.iter().any(|line| line.contains("appeared")), "{page}");
        assert!(text(&page).contains("more changes"), "{page}");
    }
}

// The Runner

#[test]
fn what_is_wrong_with_the_runner_is_said_before_and_after_a_person_agreed() {
    for (words, expected, why) in [
        ("runner=missing", "RUNNER_REQUIRED", "not installed"),
        ("runner=outdated", "RUNNER_OUTDATED", "too old"),
        ("runner=failed", "RUNNER_FAILED", "does not start: "),
    ] {
        let mut agent = Agent::unasked(words);
        agent.helper.call(0, 99, "ready", json!({}));
        let mut answers = vec![agent.helper.result(99)];
        agent.helper.start_agent(GRANT, "act");
        // Also for coordinates: the person has something to do first.
        for (tool, args) in [
            ("observe", json!({})),
            ("tap_text", json!({"text": "Demo"})),
            ("tap", json!({"at": point("o1", 0.5, 0.5)})),
            ("press", json!({"key": "home"})),
        ] {
            answers.push(agent.miss(tool, args));
        }
        for answer in answers {
            assert_eq!(code(&answer), expected);
            assert!(message(&answer).contains(why), "{answer}");
            assert!(message(&answer).contains("docs/runner.md"), "{answer}");
        }
    }
}

#[test]
fn the_first_call_waits_for_the_runner_and_the_next_does_not() {
    let mut agent = Agent::on("runner=slow");
    let began = Instant::now();
    agent.observe();
    assert!(began.elapsed() > Duration::from_millis(700));
    let began = Instant::now();
    agent.observe();
    assert!(began.elapsed() < Duration::from_millis(900));

    // It starts by itself. Without a grant or with a new one it stays.
    let mut agent = Agent::on("runner=slow");
    pause(1200);
    for grant in 0..2 {
        let began = Instant::now();
        agent.observe();
        assert!(began.elapsed() < Duration::from_millis(900), "{grant}");
        let rest = agent.act("rest", json!({}));
        assert_eq!(rest["ok"], json!({}));
        agent.helper.start_agent(GRANT, "act");
    }
}

#[test]
fn a_fast_stop_and_start_leaves_the_new_runner_alone() {
    for wait in [0, 300, 1300] {
        let mut agent = Agent::on("runner=slow");
        pause(wait);
        for _ in 0..3 {
            agent.helper.send(json!({"t": "agent.stop"}));
            agent.helper.start_agent(GRANT, "act");
        }
        agent.tap("Demo");
        pause(300);
        assert!(agent.shows("Count: 0"), "after {wait} ms");
    }
}

#[test]
fn the_helper_ends_in_time_while_the_runner_starts_and_while_it_runs() {
    for (words, wait) in [
        ("runner=slow", 200),
        ("runner=slow", 1300),
        ("platform=android", 100),
    ] {
        let mut agent = Agent::on(words);
        pause(wait);
        let began = Instant::now();
        agent.helper.close_stdin();
        let seen = agent.helper.assert_clean_exit();
        assert_phone_released(&seen);
        assert!(
            began.elapsed() < Duration::from_millis(1900),
            "the app would end it"
        );
    }
}

// On its side

#[test]
fn a_phone_on_its_side_is_touched_where_its_controls_are() {
    for side in [
        "turned=left",
        "turned=right",
        "platform=android,turned=left",
    ] {
        let mut agent = Agent::on(side);
        agent.tap("Demo");
        agent.frame(LANDSCAPE);
        let tapped = agent.tap("Count");
        assert_eq!(what(&tapped), ["“Count: 0” became “Count: 1”"], "{side}");
        let seen = agent.observe();
        assert_eq!(seen["ok"]["screen"]["orientation"], "landscape");
        assert!(text(&seen).contains("landscape, 2622 x 1206"), "{seen}");

        // The same corner for what the agent reads off the tree and off a picture.
        let id = seen["ok"]["observation_id"].as_str().unwrap().to_owned();
        for observation in [id.as_str(), "o1"] {
            let args = json!({"at": point(observation, 0.25, 0.145)});
            assert_eq!(
                agent.act("tap", args)["ok"]["hit"]["label"],
                "Count",
                "{side}"
            );
        }
        assert!(agent.shows("Count: 3"), "{side}");
        agent.tap("List");
        let up = json!({"from": point("o1", 0.5, 0.8), "to": point("o1", 0.5, 0.4)});
        agent.act("swipe", up);
        assert!(agent.shows("Row 14"), "{side}");
        agent.tap("Back");
        agent.tap("Drawing");
        let line =
            json!({"path": "M0 0 L9 9", "view_box": [0, 0, 9, 9], "frame": [0.2, 0.4, 0.8, 0.7]});
        agent.act("draw", line);
        agent.tap("Show strokes");
        assert!(agent.shows("Stroke 1: 0.20 0.40 to 0.80 0.70"), "{side}");

        // The home screen stays upright, whichever way the phone is held.
        agent.act("press", json!({"key": "home"}));
        agent.frame(PORTRAIT);
        assert_eq!(what(&agent.tap("Settings")), ["Settings opened"], "{side}");
    }
}

#[test]
fn nothing_is_tapped_while_picture_and_phone_have_two_directions() {
    for side in ["turned=left", "turned=right"] {
        let mut agent = Agent::on(side);
        agent.tap("Demo");
        // The picture still shows the phone upright.
        let turning = agent.miss("tap_text", json!({"text": "Count"}));
        assert_eq!(code(&turning), "PHONE_NOT_READY", "{side}");
        assert!(message(&turning).contains("it was turned"), "{turning}");
        // It comes a moment later.
        let id = agent.begin("tap_text", json!({"text": "Count"}));
        pause(300);
        agent.frame(LANDSCAPE);
        let tapped = agent.helper.result(id);
        assert_eq!(what(&tapped), ["“Count: 0” became “Count: 1”"], "{side}");
        // And the way back.
        agent.act("press", json!({"key": "home"}));
        let id = agent.begin("tap_text", json!({"text": "Settings"}));
        pause(300);
        agent.frame(PORTRAIT);
        assert_eq!(
            what(&agent.helper.result(id)),
            ["Settings opened"],
            "{side}"
        );
    }
}

/// The app compared them with the picture as it was when it sent the call.
#[test]
fn coordinates_of_a_picture_end_when_it_turns_before_the_finger_lands() {
    let at = point("o1", 0.25, 0.145);
    let calls = [
        ("tap", json!({"at": at})),
        ("long_press", json!({"at": at})),
        ("swipe", json!({"from": at, "to": point("o1", 0.5, 0.5)})),
        ("swipe", json!({"from": {"label": "Count"}, "to": at})),
        (
            "draw",
            json!({"path": "M0 0 H9", "view_box": [0, 0, 9, 9], "frame": [0.1, 0.1, 0.9, 0.9]}),
        ),
    ];
    for side in [
        "turned=left",
        "turned=right",
        "platform=android,turned=left",
    ] {
        let mut agent = Agent::on(side);
        agent.tap("Demo");
        for (tool, args) in &calls {
            agent.frame(PORTRAIT);
            let id = agent.begin(tool, args.clone());
            pause(300);
            agent.frame(LANDSCAPE);
            let seen = agent.helper.wait_result(id);
            assert!(phases(&seen).is_empty(), "{side} {tool}: {seen:#?}");
            let stale = seen.last().unwrap();
            assert_eq!(code(stale), "STALE_REF", "{side} {tool}: {stale}");
            assert!(message(stale).contains("was turned after"), "{stale}");
        }

        // Also when the call before this one is what turns the phone.
        agent.act("press", json!({"key": "home"}));
        agent.frame(PORTRAIT);
        let first = agent.begin("tap_text", json!({"text": "Demo"}));
        let id = agent.begin("tap", json!({"at": at}));
        agent
            .helper
            .wait(|e| e["t"] == "agent.touch" && e["phase"] == "up");
        agent.frame(LANDSCAPE);
        agent.helper.result(first);
        assert_eq!(code(&agent.helper.result(id)), "STALE_REF", "{side}");
        assert!(agent.shows("Count: 0"), "{side}");
    }
}

fn a_line() -> Value {
    json!({"path": "M0 0 L9 9", "view_box": [0, 0, 9, 9], "frame": [0.2, 0.4, 0.8, 0.7]})
}

/// A frame is chosen on a picture as much as a point is.
#[test]
fn a_drawing_ends_when_a_step_before_it_turns_the_picture() {
    for side in ["turned=left", "platform=android,turned=left"] {
        let mut agent = Agent::on(side);
        let steps = json!([
            {"tool": "tap_text", "args": {"text": "Demo"}},
            {"tool": "draw", "args": a_line()},
        ]);
        let id = agent.begin("batch", json!({ "steps": steps }));
        let up = |e: &Value| e["t"] == "agent.touch" && e["phase"] == "up";
        agent.helper.wait(up);
        agent.frame(LANDSCAPE);
        let seen = agent.helper.wait_result(id);
        assert!(phases(&seen).is_empty(), "{side}: {seen:#?}");
        let stale = seen.last().unwrap();
        assert_eq!(code(stale), "STALE_REF", "{side}: {stale}");
        assert_eq!(stale["error"]["data"]["step"], 2);
    }
}

/// Then the agent chose the frame for the picture that it asked for.
#[test]
fn a_drawing_goes_by_the_direction_that_was_asked_for_before_it() {
    let steps = json!([
        {"tool": "set_orientation", "args": {"to": "landscape"}},
        {"tool": "draw", "args": a_line()},
    ]);
    for words in BOTH {
        let mut agent = Agent::on(words);
        agent.tap("Demo");
        agent.tap("Drawing");
        let id = agent.begin("batch", json!({ "steps": steps }));
        pause(300);
        agent.frame(LANDSCAPE);
        let drawn = agent.helper.result(id);
        assert!(text(&drawn).contains("Drew 1 stroke"), "{words}: {drawn}");
        agent.tap("Show strokes");
        assert!(agent.shows("Stroke 1: 0.20 0.40 to 0.80 0.70"), "{words}");
    }
    // The home screen stays upright.
    let refused = Agent::on("").miss("batch", json!({ "steps": steps }));
    assert_eq!(code(&refused), "STALE_REF", "{refused}");
    for part in ["did not turn", "set_orientation asked for"] {
        assert!(message(&refused).contains(part), "{refused}");
    }
}

/// The app hangs, so only the picture tells which way the phone is held.
#[test]
fn coordinates_go_by_the_picture_when_no_control_can_be_read() {
    for side in ["turned=left", "platform=android,turned=left"] {
        for (held, is_good) in [("landscape", true), ("portrait", false)] {
            let mut agent = Agent::on(side);
            let mut seen = agent.observe();
            if held == "landscape" {
                agent.tap("Demo");
                agent.frame(LANDSCAPE);
                seen = agent.observe();
                agent.act("press", json!({"key": "home"}));
                agent.frame(PORTRAIT);
            }
            assert_eq!(seen["ok"]["screen"]["orientation"], held);
            agent.tap("Shop");
            let id = agent.begin("tap_text", json!({"text": "Freeze"}));
            agent
                .helper
                .wait(|e| e["t"] == "agent.touch" && e["phase"] == "up");
            agent.begin("cancel", json!({"id": id}));
            agent.frame(LANDSCAPE);
            let observation = seen["ok"]["observation_id"].as_str().unwrap();
            let args = json!({"at": point(observation, 0.9, 0.9)});
            if is_good {
                let tapped = agent.act("tap", args);
                assert!(text(&tapped).contains("could not be read"), "{tapped}");
            } else {
                let stale = agent.miss("tap", args);
                assert_eq!(code(&stale), "STALE_REF", "{side}: {stale}");
            }
        }
    }
}

#[test]
fn a_point_of_a_picture_names_no_control_of_the_other_direction() {
    for side in ["turned=left", "turned=right"] {
        let mut agent = Agent::on(side);
        agent.tap("Demo");
        // The picture does not turn, and there this is not the place of “Count”.
        let args = json!({"at": point("o1", 0.25, 0.145)});
        let tapped = agent.act("tap", args);
        assert_eq!(tapped["ok"]["hit"]["label"], "", "{side}: {tapped}");
        assert!(
            text(&tapped).starts_with("Tapped (0.25, 0.145). "),
            "{tapped}"
        );
    }
}

#[test]
fn a_drawing_does_not_go_on_in_a_picture_that_was_turned() {
    for side in ["turned=left", "platform=android,turned=left"] {
        let mut agent = Agent::on(side);
        agent.tap("Demo");
        agent.frame(LANDSCAPE);
        agent.tap("Drawing");
        let args = json!({"path": "M0 0 H9 M0 3 H9 M0 6 H9", "view_box": [0, 0, 9, 9],
            "frame": [0.1, 0.3, 0.9, 0.9]});
        let id = agent.begin("draw", args);
        agent
            .helper
            .wait(|e| e["t"] == "agent.touch" && e["phase"] == "up");
        agent.frame(PORTRAIT);
        let seen = agent.helper.wait_result(id);
        assert_eq!(code(seen.last().unwrap()), "UNKNOWN_OUTCOME", "{side}");
        let down = phases(&seen).iter().filter(|p| **p == "down").count();
        assert!(down <= 1, "{side}: {down} more strokes");
    }
}

// Cut short

#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Person,
    Cancel,
    Stop,
    Unplug,
}

const ENDS: [End; 4] = [End::Person, End::Cancel, End::Stop, End::Unplug];

impl Agent {
    /// What the call says when this happens to it now, and everything that comes with it.
    fn cut_short(&mut self, id: u64, end: End) -> (Value, Vec<Value>) {
        match end {
            End::Person => self.helper.touch("down", 0.99),
            End::Cancel => drop(self.begin("cancel", json!({"id": id}))),
            End::Stop => self.helper.send(json!({"t": "agent.stop"})),
            End::Unplug => self.helper.send(json!({"t": "disconnect"})),
        }
        let asked = Instant::now();
        let mut seen = self.helper.wait_result(id);
        assert!(asked.elapsed() < AT_ONCE, "{end:?}");
        let result = seen.last().unwrap().clone();
        seen.extend(self.helper.listen(Duration::from_millis(300)));
        let results = of_type(&seen, "agent.result");
        let of_the_call = results.iter().filter(|e| e["id"] == id);
        assert_eq!(of_the_call.count(), 1, "{seen:#?}");
        (result, seen)
    }
}

fn expected(end: End, lost: &'static str) -> &'static str {
    match end {
        End::Person | End::Stop => "HUMAN_TAKEOVER",
        End::Cancel => "CANCELLED",
        End::Unplug => lost,
    }
}

#[test]
fn a_call_that_ends_before_it_reads_never_touches_the_phone() {
    for end in ENDS {
        let mut agent = Agent::on("runner=slow");
        let id = agent.begin("tap_text", json!({"text": "Demo"}));
        pause(200);
        let (result, seen) = agent.cut_short(id, end);
        // Nothing was done, so there is nothing to be unsure about.
        assert_eq!(code(&result), expected(end, "PHONE_NOT_READY"), "{end:?}");
        assert!(phases(&seen).is_empty(), "{end:?}");
        pause(1000);
        assert_eq!(
            agent.helper.listen(Duration::from_millis(100)),
            [] as [Value; 0]
        );
    }
}

#[test]
fn a_call_that_ends_in_the_middle_of_a_gesture_lifts_the_finger() {
    for words in BOTH {
        for end in ENDS {
            let mut agent = Agent::at(words, "Gestures");
            let id = agent.begin(
                "long_press",
                json!({"at": "Double tap here", "hold_ms": 5000}),
            );
            agent
                .helper
                .wait(|e| e["t"] == "agent.touch" && e["phase"] == "down");
            pause(100);
            let (result, seen) = agent.cut_short(id, end);
            assert_eq!(
                code(&result),
                expected(end, "UNKNOWN_OUTCOME"),
                "{words} {end:?}"
            );
            assert_eq!(phases(&seen), ["cancel"], "{words} {end:?}");
        }
    }
}

#[test]
fn a_call_that_ends_while_the_screen_settles_tells_nothing_of_it() {
    for words in BOTH {
        for end in ENDS {
            let mut agent = Agent::on(words);
            agent.tap("Demo");
            // It takes the phone a while to be sure that nothing comes.
            let id = agent.begin("tap_text", json!({"text": "Nothing"}));
            agent
                .helper
                .wait(|e| e["t"] == "agent.touch" && e["phase"] == "up");
            pause(100);
            let (result, seen) = agent.cut_short(id, end);
            assert_eq!(
                code(&result),
                expected(end, "UNKNOWN_OUTCOME"),
                "{words} {end:?}"
            );
            assert!(result["error"].get("data").is_none());
            assert!(!result.to_string().contains("Nothing"), "{result}");
            assert!(phases(&seen).is_empty(), "the finger was up");
        }
    }
}

/// A tap is two writes: the finger lands, and it lifts.
#[test]
fn a_link_that_drops_in_the_middle_leaves_the_outcome_open() {
    for words in ["link=drops_after:1", "link=drops_after:2"] {
        for phone in ["", ",platform=android"] {
            let mut agent = Agent::on(&format!("{words}{phone}"));
            let lost = agent.ask("tap_text", json!({"text": "Demo"}));
            assert_eq!(code(&lost), "UNKNOWN_OUTCOME", "{words}{phone}");
            agent.helper.wait(|e| *e == control("closed"));
            let after = agent.ask("tap_text", json!({"text": "Demo"}));
            assert_eq!(code(&after), "PHONE_NOT_READY", "{words}{phone}");

            // It can be read again when it is back.
            agent.connect();
            agent.helper.start_agent(GRANT, "act");
            agent.observe();
        }
    }
}
