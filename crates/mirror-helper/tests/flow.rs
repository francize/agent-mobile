//! `scroll`, `wait_for` and `batch` with the real binary and the simulated phones of both kinds.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

const GRANT: u64 = 7;
const PORTRAIT: (u32, u32) = (1206, 2622);
const LANDSCAPE: (u32, u32) = (2622, 1206);
/// Much less than what runs would still take, and enough for a busy Mac.
const AT_ONCE: Duration = Duration::from_secs(2);
/// A whole list from one end to the other, on a busy Mac.
const LONG: Duration = Duration::from_secs(50);

/// An agent that may act, and the number of its last call.
struct Agent {
    helper: Helper,
    id: u64,
}

impl Agent {
    fn on(words: &str) -> Self {
        let android = words.contains("android");
        let mut helper = Helper::simulating(words);
        helper.wait_type("skydive.account");
        let (w, h) = PORTRAIT;
        helper.send(json!({"t": "geometry", "w": w, "h": h}));
        let phone = if android { "DROID-0001" } else { "demo" };
        helper.send(json!({"t": "connect", "udid": phone}));
        helper.wait(|e| *e == control("ready"));
        helper.start_agent(GRANT, "act");
        Self { helper, id: 0 }
    }

    /// With this page of the app "Demo" in front.
    fn at(words: &str, page: &str) -> Self {
        let mut agent = Self::on(words);
        agent.tap("Demo");
        agent.tap(page);
        agent
    }

    fn frame(&mut self, (w, h): (u32, u32)) {
        self.helper.send(json!({"t": "geometry", "w": w, "h": h}));
    }

    fn begin(&mut self, tool: &str, args: Value) {
        self.id += 1;
        self.helper.call(GRANT, self.id, tool, args);
    }

    /// Everything up to the answer, which comes last.
    fn end(&self) -> Vec<Value> {
        let deadline = Instant::now() + LONG;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = self.helper.events.recv_timeout(left).expect("an answer");
            let last = event["t"] == "agent.result" && event["id"] == self.id;
            seen.push(event);
            if last {
                return seen;
            }
        }
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.begin(tool, args);
        self.end().pop().unwrap()
    }

    fn done(&mut self, tool: &str, args: Value) -> Value {
        let result = self.call(tool, args);
        assert!(result.get("ok").is_some(), "{result}");
        result
    }

    fn tap(&mut self, text: &str) -> Value {
        self.done("tap_text", json!({ "text": text }))
    }

    fn screen(&mut self) -> String {
        text(&self.done("observe", json!({}))).into()
    }

    fn refused(&mut self, tool: &str, args: Value, code: &str) -> String {
        let result = self.call(tool, args);
        assert_eq!(result["error"]["code"], code, "{result}");
        result["error"]["message"].as_str().unwrap().into()
    }

    /// The next touch of this kind.
    fn wait_touch(&self, phase: &str) {
        self.helper
            .wait(|e| e["t"] == "agent.touch" && e["phase"] == phase);
    }
}

fn text(result: &Value) -> &str {
    result["text"].as_str().unwrap()
}

fn fingers(events: &[Value]) -> usize {
    let touches = of_type(events, "agent.touch").into_iter();
    touches.filter(|e| e["phase"] == "down").count()
}

fn step(tool: &str, args: Value) -> Value {
    json!({"tool": tool, "args": args})
}

const BOTH: [&str; 2] = ["", "platform=android"];

#[test]
fn scroll_goes_on_until_the_control_is_there_and_it_can_be_tapped() {
    for phone in BOTH {
        let mut agent = Agent::at(phone, "List");
        let until = json!({"show": "below", "until": {"label": "Row 40"}});
        let found = agent.done("scroll", until);
        assert_eq!(found["ok"]["found"]["label"], "Row 40", "{found}");
        assert!(text(&found).contains("“Row 40” (cell) is on the screen, at"));
        agent.tap("Row 40");
        assert!(agent.screen().contains("Chosen: Row 40"));

        let back = json!({"show": "above", "until": {"label": "Row 7"}});
        assert_eq!(agent.done("scroll", back)["ok"]["changed"], true);
        agent.tap("Row 7");
        assert!(agent.screen().contains("Chosen: Row 7"));
    }
}

#[test]
fn scroll_ends_at_the_end_when_the_control_is_not_there() {
    let mut agent = Agent::at("", "List");
    agent.begin(
        "scroll",
        json!({"show": "below", "until": {"label": "Row 99"}}),
    );
    let seen = agent.end();
    let answer = seen.last().unwrap();
    assert_eq!(answer["error"]["code"], "NOT_FOUND", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("the end without “Row 99”"), "{message}");
    assert!(message.contains("“Row 60”"), "{message}");
    assert!((5..12).contains(&fingers(&seen)), "{}", fingers(&seen));
}

#[test]
fn scroll_moves_about_a_screen_and_says_when_that_was_the_end() {
    for phone in BOTH {
        let mut agent = Agent::at(phone, "List");
        let above = agent.done("scroll", json!({"show": "above"}));
        assert_eq!(
            above["ok"],
            json!({"sent": true, "changed": false, "end": true})
        );
        assert_eq!(text(&above), "Nothing moved, so this is the end.");

        agent.begin("scroll", json!({"show": "below"}));
        let seen = agent.end();
        assert_eq!(fingers(&seen), 1);
        let below = seen.last().unwrap();
        assert_eq!(below["ok"]["changed"], true);
        assert_eq!(below["ok"]["end"], false, "{below}");
        let screen = agent.screen();
        // Ten rows fit, and something of the last screen is still there.
        assert!(!screen.contains("“Row 7”") && screen.contains("“Row 10”"));
        assert!(screen.contains("“Row 17”"), "{screen}");
        assert!(screen.contains("Chosen: nothing"), "that was no tap");
    }
}

#[test]
fn scroll_says_when_nothing_scrolls() {
    let mut agent = Agent::at("", "Gestures");
    let args = json!({"show": "below"});
    let why = agent.refused("scroll", args, "NOT_FOUND");
    assert!(why.contains("Use swipe"), "{why}");
}

/// On the list, in landscape since "Demo" came up. The picture has not turned with it.
fn turned_by_itself(words: &str) -> Agent {
    let mut agent = Agent::on(words);
    agent.tap("Demo");
    agent.frame(LANDSCAPE);
    agent.tap("List");
    agent.frame(PORTRAIT);
    agent
}

/// It would go sideways over the rows, and in some apps that deletes one.
#[test]
fn scroll_does_not_touch_a_phone_whose_picture_has_another_direction() {
    for side in ["turned=left", "turned=right"] {
        let mut agent = turned_by_itself(side);
        for args in [
            json!({"show": "below"}),
            json!({"show": "below", "until": {"label": "Row 30"}}),
        ] {
            agent.begin("scroll", args);
            let seen = agent.end();
            let error = &seen.last().unwrap()["error"];
            assert_eq!(error["code"], "PHONE_NOT_READY", "{side}: {error}");
            let why = error["message"].as_str().unwrap();
            assert!(why.contains("it was turned"), "{why}");
            assert_eq!(fingers(&seen), 0, "{side}");
        }
        let screen = agent.screen();
        assert!(screen.contains("“Row 1”"), "{screen}");
    }
}

#[test]
fn scroll_waits_for_a_picture_that_turns_a_moment_later() {
    for side in ["turned=left", "platform=android,turned=left"] {
        let mut agent = turned_by_itself(side);
        let until = json!({"show": "below", "until": {"label": "Row 30"}});
        agent.begin("scroll", until);
        std::thread::sleep(Duration::from_millis(300));
        agent.frame(LANDSCAPE);
        let seen = agent.end();
        let found = seen.last().unwrap();
        assert_eq!(found["ok"]["found"]["label"], "Row 30", "{side}: {found}");
    }
}

#[test]
fn scroll_keeps_what_is_known_of_a_stopwatch() {
    for phone in BOTH {
        let mut agent = Agent::at(phone, "Stopwatch");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(agent.tap("Nothing")["ok"]["changed"], false);
        agent.refused("scroll", json!({"show": "below"}), "NOT_FOUND");
        let tapped = agent.tap("Nothing");
        assert_eq!(tapped["ok"]["changed"], false, "{phone}: {tapped}");
    }
}

#[test]
fn scroll_goes_past_longer_numbers() {
    for phone in BOTH {
        let mut agent = Agent::at(phone, "List");
        let end = json!({"show": "below", "until": {"label": "Row 60"}});
        agent.done("scroll", end);
        let until = json!({"show": "above", "until": {"label": "Row 1"}});
        let found = agent.done("scroll", until);
        assert_eq!(found["ok"]["found"]["label"], "Row 1", "{found}");
    }
}

#[test]
fn wait_for_answers_with_the_controls_when_it_comes() {
    for phone in BOTH {
        let mut agent = Agent::on(phone);
        agent.tap("Demo");
        // The tap already waits until the screen is still, so this asks for the next one.
        agent.tap("Load");
        let target = json!({"target": {"label": "Loaded: 1"}});
        let came = agent.done("wait_for", target);
        assert_eq!(came["ok"]["app"]["name"], "Demo");
        assert!(came["ok"]["elements"].as_array().unwrap().len() > 10);
        let screen = text(&came);
        assert!(screen.starts_with("Observation t"), "{screen}");
        assert!(screen.contains("“Loaded: 1”"), "{screen}");

        let id = &came["ok"]["observation_id"];
        let elements = came["ok"]["elements"].as_array().unwrap();
        let count = elements.iter().find(|one| one["label"] == "Count").unwrap();
        let at = json!({"observation_id": id, "ref": count["ref"]});
        agent.done("tap", json!({ "at": at }));

        let gone = json!({"target": {"label": "Count: 0"}, "gone": true, "timeout_s": 5});
        assert!(text(&agent.done("wait_for", gone)).contains("“Count: 1”"));
    }
}

#[test]
fn wait_for_gives_up_and_says_what_is_there() {
    let mut agent = Agent::on("");
    agent.tap("Demo");
    let began = Instant::now();
    let args = json!({"target": {"label": "Welcome"}, "timeout_s": 1});
    let why = agent.refused("wait_for", args, "TIMEOUT");
    let time = began.elapsed().as_secs_f64();
    assert!((1.0..4.0).contains(&time), "{time}");
    assert!(why.contains("Demo shows “Demo”, “Count”"), "{why}");
}

#[test]
fn an_app_that_hangs_for_a_moment_does_not_end_the_wait() {
    let mut agent = Agent::on("");
    agent.tap("Shop");
    // It does not answer for three seconds, not even to say what the tap did.
    agent.refused("tap_text", json!({"text": "Freeze"}), "UNKNOWN_OUTCOME");
    let args = json!({"target": {"label": "Crash"}, "timeout_s": 20});
    assert!(text(&agent.done("wait_for", args)).contains("“Crash”"));
}

#[test]
fn wait_for_is_for_an_agent_that_only_looks_and_the_others_are_not() {
    let mut agent = Agent::on("");
    agent.tap("Demo");
    agent.helper.start_agent(8, "view");
    let observe = step("observe", json!({}));
    for (id, tool, args, code) in [
        (90, "wait_for", json!({"target": {"id": "count"}}), None),
        (
            91,
            "scroll",
            json!({"show": "below"}),
            Some("NOT_PERMITTED"),
        ),
        (
            92,
            "batch",
            json!({"steps": [observe]}),
            Some("NOT_PERMITTED"),
        ),
    ] {
        agent.helper.call(8, id, tool, args);
        let result = agent.helper.result(id);
        assert_eq!(result["error"]["code"].as_str(), code, "{result}");
    }
}

#[test]
fn a_batch_signs_up_in_one_call() {
    for phone in BOTH {
        let mut agent = Agent::on(phone);
        let steps = json!([
            step("tap_text", json!({"text": "Demo"})),
            step("tap_text", json!({"text": "List"})),
            step(
                "scroll",
                json!({"show": "below", "until": {"label": "Row 25"}})
            ),
            step("tap_text", json!({"text": "Row 25"})),
            step("wait_for", json!({"target": {"label": "Chosen: Row 25"}})),
            step("tap_text", json!({"text": "Back"})),
        ]);
        let done = agent.done("batch", json!({ "steps": steps }));
        let lines: Vec<&str> = text(&done).lines().collect();
        for (number, line) in (1..=6).zip(&lines) {
            assert!(line.starts_with(&format!("{number}. ")), "{line}");
        }
        assert_eq!(lines[4], "5. wait_for: It is there.");
        assert!(lines[6].starts_with("Observation t"), "{lines:#?}");
        assert!(text(&done).contains("“Stopwatch”"), "back on the main page");
        assert_eq!(done["ok"]["steps"].as_array().unwrap().len(), 6);
    }
}

#[test]
fn a_batch_stops_at_the_step_that_fails() {
    let mut agent = Agent::on("");
    agent.tap("Demo");
    let count = || step("tap_text", json!({"text": "Count"}));
    let steps = json!([count(), step("tap_text", json!({"text": "Edit"})), count()]);
    let result = agent.call("batch", json!({ "steps": steps }));
    let error = &result["error"];
    assert_eq!(error["code"], "AMBIGUOUS", "{result}");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("step 2 of 3, tap_text"), "{message}");
    assert!(message.contains("1. tap_text: Tapped “Count”"), "{message}");
    assert_eq!(error["data"]["step"], 2);
    // The candidates of that step can be used at once.
    let data = &error["data"];
    let sounds = &data["candidates"][1];
    let at = json!({"observation_id": data["observation_id"], "ref": sounds["ref"]});
    agent.done("tap", json!({ "at": at }));
    let screen = agent.screen();
    assert!(screen.contains("“Editing: Sounds”"), "{screen}");
    assert!(screen.contains("“Count: 1”"), "the third step never ran");
}

#[test]
fn a_batch_checks_its_steps_before_it_starts() {
    let mut agent = Agent::on("");
    agent.tap("Demo");
    let count = step("tap_text", json!({"text": "Count"}));
    let inner = step("batch", json!({"steps": [count.clone()]}));
    let person = step("ask_human", json!({"reason": "Unlock it"}));
    for (other, why) in [(inner, "no other batch"), (person, "waits for a person")] {
        let args = json!({"steps": [count.clone(), other]});
        let message = agent.refused("batch", args, "INVALID_ARGUMENT");
        assert!(message.contains(why), "{message}");
    }
    assert!(agent.screen().contains("“Count: 0”"));
}

/// Whatever is wrong with a step before anybody looks at the screen.
#[test]
fn a_batch_with_a_wrong_argument_does_nothing_at_all() {
    let label = json!({"label": "Count"});
    let hold = |ms: Value| json!({"at": label, "hold_ms": ms});
    let drag = |ms: Value| json!({"from": label, "to": {"label": "List"}, "hold_ms": ms});
    let draw = |path: &str, view_box: Value, frame: Value| json!({"path": path, "view_box": view_box, "frame": frame});
    let (box_, frame) = (json!([0, 0, 9, 9]), json!([0.1, 0.1, 0.9, 0.5]));
    let corner = |id: &str, side: Value| json!({"observation_id": id, "x": side, "y": side});
    let since = |s: Value| json!({"app": "Demo", "since_s": s});
    let wrong = [
        (
            "draw",
            draw("M0 0 A5 5 0 0 1 9 9", box_.clone(), frame.clone()),
            "Arcs (A)",
        ),
        (
            "draw",
            draw("", box_.clone(), frame.clone()),
            "draws nothing",
        ),
        (
            "draw",
            draw("M0 0 L9 9", json!([0, 0, 0, 9]), frame),
            "view_box",
        ),
        (
            "draw",
            draw("M0 0 L9 9", box_, json!([0, 0, 1206, 2622])),
            "frame",
        ),
        ("press", json!({"key": "menu"}), "unknown variant `menu`"),
        (
            "type_text",
            json!({"text": "", "into": "Name"}),
            "nothing to do",
        ),
        ("type_text", json!({"text": 5}), "text has to be"),
        (
            "set_orientation",
            json!({"to": "left"}),
            "portrait or landscape",
        ),
        (
            "swipe",
            json!({"from": label, "to": label}),
            "the same place",
        ),
        (
            "swipe",
            json!({"from": "Count", "to": label}),
            "the same place",
        ),
        (
            "swipe",
            json!({"from": " count ", "to": label}),
            "the same place",
        ),
        (
            "swipe",
            json!({"from": corner("o1", json!(1)), "to": corner("o1", json!(1.0))}),
            "the same place",
        ),
        (
            "swipe",
            json!({"from": corner("o1", json!(1)), "to": corner("o2", json!(1))}),
            "the same place",
        ),
        (
            "tap",
            json!({"at": corner("foo", json!(1))}),
            "no observation foo",
        ),
        (
            "tap",
            json!({"at": {"observation_id": "t99999999999", "ref": "e1"}}),
            "no observation t99999999999",
        ),
        (
            "swipe",
            drag(json!(80.5)),
            "hold_ms has to be a whole number",
        ),
        ("swipe", drag(json!(10_001)), "at most 10000"),
        (
            "long_press",
            hold(json!(800.5)),
            "hold_ms has to be a whole number",
        ),
        (
            "long_press",
            hold(json!(-1)),
            "hold_ms has to be a whole number",
        ),
        (
            "long_press",
            hold(json!("800")),
            "hold_ms has to be a whole number",
        ),
        ("long_press", hold(json!(10_001)), "at most 10000"),
        (
            "read_logs",
            since(json!(60.5)),
            "since_s has to be a whole number",
        ),
        ("read_logs", json!({}), "missing field `app`"),
        ("crash_logs", json!({}), "missing field `app`"),
        ("open_app", json!({}), "missing field `name`"),
    ];
    for phone in BOTH {
        let mut agent = Agent::on(phone);
        agent.tap("Demo");
        let id = agent.done("observe", json!({}))["ok"]["observation_id"].clone();
        let mut refused = |tool: &str, args: &Value, why: &str| {
            let count = step("tap_text", json!({"text": "Count"}));
            let args = json!({"steps": [count, step(tool, args.clone())]});
            let message = agent.refused("batch", args, "INVALID_ARGUMENT");
            let start = format!("Step 2 is wrong, {tool}: ");
            assert!(message.starts_with(&start), "{message}");
            assert!(message.contains(why), "{message}");
            assert!(message.ends_with("Nothing was done."), "{message}");
        };
        for (tool, args, why) in &wrong {
            refused(tool, args, why);
        }
        let nobody = json!({"at": {"observation_id": id, "ref": "e999"}});
        refused("tap", &nobody, "has no ref e999");
        if phone.is_empty() {
            refused("press", &json!({"key": "back"}), "no Back button");
        }
        assert!(agent.screen().contains("“Count: 0”"));
    }
}

/// Programs write 800 as 800.0 too.
#[test]
fn a_whole_number_may_have_a_point() {
    for phone in BOTH {
        let mut agent = Agent::on(phone);
        agent.tap("Demo");
        let count = json!({"at": {"label": "Count"}, "hold_ms": 600.0});
        let began = Instant::now();
        agent.done("long_press", count.clone());
        assert!(began.elapsed() >= Duration::from_millis(600));
        let drag = json!({"from": {"label": "Count"}, "to": {"label": "List"}, "hold_ms": 100.0});
        agent.done("swipe", drag.clone());
        let logs = json!({"app": "Demo", "since_s": 60.0});
        assert!(text(&agent.done("read_logs", logs.clone())).contains("in the last 60 s"));
        let steps = [
            step("long_press", count),
            step("swipe", drag),
            step("read_logs", logs),
        ];
        agent.done("batch", json!({ "steps": steps }));

        let half = json!({"at": {"label": "Count"}, "hold_ms": 800.5});
        let told = agent.refused("long_press", half, "INVALID_ARGUMENT");
        assert_eq!(told, "hold_ms has to be a whole number, and not below 0.");
        let half = json!({"app": "Demo", "since_s": 60.5});
        let told = agent.refused("read_logs", half, "INVALID_ARGUMENT");
        assert_eq!(told, "since_s has to be a whole number, and not below 0.");
    }
}

/// The app looks at the picture there, and says so in the same answer.
#[test]
fn a_batch_that_fails_still_says_where_only_the_picture_tells() {
    for phone in BOTH {
        let mut agent = Agent::at(phone, "Drawing");
        let drawing =
            json!({"path": "M0 0 L9 9", "view_box": [0, 0, 9, 9], "frame": [0.3, 0.4, 0.7, 0.6]});
        let alone = agent.done("draw", drawing.clone());
        let uncovered = &alone["ok"]["uncovered"];
        assert!(!uncovered.as_array().unwrap().is_empty(), "{alone}");

        let wait = step("observe", json!({}));
        let missing = step("tap_text", json!({"text": "Nope"}));
        let steps = [wait.clone(), step("draw", drawing), missing.clone()];
        let result = agent.call("batch", json!({ "steps": steps }));
        let data = &result["error"]["data"];
        let left_open = json!([{"sent": true, "changed": false, "uncovered": uncovered}]);
        assert_eq!(data["done"], left_open, "{result}");
        assert_eq!((&data["step"], &data["steps"]), (&json!(3), &json!(3)));

        let result = agent.call("batch", json!({"steps": [wait, missing]}));
        assert_eq!(result["error"]["data"].get("done"), None, "{result}");
    }
}

/// On the page "List", in the last of three steps.
fn two_of_three_done(phone: &str) -> Agent {
    let mut agent = Agent::at(phone, "List");
    let steps = [
        step("tap_text", json!({"text": "Row 2"})),
        step("tap_text", json!({"text": "Row 3"})),
        step("wait_for", json!({"target": "Nope", "timeout_s": 40})),
    ];
    agent.begin("batch", json!({ "steps": steps }));
    agent.wait_touch("up");
    agent.wait_touch("up");
    std::thread::sleep(Duration::from_millis(1500));
    agent
}

#[test]
fn a_batch_that_lost_its_phone_tells_what_was_done() {
    for phone in BOTH {
        let mut agent = two_of_three_done(phone);
        agent.helper.send(json!({"t": "disconnect"}));
        let result = agent.end().pop().unwrap();
        let error = &result["error"];
        assert_eq!(error["code"], "UNKNOWN_OUTCOME", "{result}");
        let message = error["message"].as_str().unwrap();
        for part in [
            "The batch stopped at step 3 of 3, wait_for. The phone was cut off",
            "\nDone before it:\n1. tap_text: Tapped “Row 2”",
            "\n2. tap_text: Tapped “Row 3”",
        ] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(error["data"], json!({"step": 3, "steps": 3}));
    }
}

/// The app tells the agent. Nothing of the screen gets out any more.
#[test]
fn a_batch_that_a_person_ended_tells_how_far_it_was() {
    type End = fn(&mut Helper);
    let ends: [End; 2] = [
        |helper| helper.touch("down", 0.5),
        |helper| helper.send(json!({"t": "agent.stop"})),
    ];
    for end in ends {
        let mut agent = two_of_three_done("");
        end(&mut agent.helper);
        let result = agent.end().pop().unwrap();
        let error = &result["error"];
        assert_eq!(error["code"], "HUMAN_TAKEOVER", "{result}");
        assert_eq!(error["data"], json!({"step": 3, "steps": 3}));
        assert!(!result.to_string().contains("Row"), "{result}");
    }
}

#[test]
fn a_batch_that_only_read_the_apps_did_nothing_to_a_lost_phone() {
    let mut agent = Agent::on("");
    let wait = json!({"target": "Nope", "timeout_s": 40});
    let steps = [step("list_apps", json!({})), step("wait_for", wait)];
    agent.begin("batch", json!({ "steps": steps }));
    std::thread::sleep(Duration::from_millis(1000));
    agent.helper.send(json!({"t": "disconnect"}));
    let result = agent.end().pop().unwrap();
    assert_eq!(result["error"]["code"], "PHONE_NOT_READY", "{result}");
    assert_eq!(result["error"]["data"]["step"], 2, "{result}");
}

/// Nobody was cut off. The app has not told the size of the turned picture yet.
#[test]
fn a_batch_that_waits_for_the_picture_to_turn_does_not_speak_of_a_lost_phone() {
    for phone in BOTH {
        let mut agent = Agent::on(phone);
        agent.tap("Demo");
        let steps = [
            step("set_orientation", json!({"to": "landscape"})),
            step("tap_text", json!({"text": "Count"})),
        ];
        let message = agent.refused("batch", json!({ "steps": steps }), "PHONE_NOT_READY");
        for part in [
            "step 2 of 2, tap_text. The phone was not touched: it was turned",
            "do not send the whole batch again",
        ] {
            assert!(message.contains(part), "{message}");
        }
    }
}

/// Each of them in the middle of its work, with a finger down where it has one.
fn each_at_work(words: &str) -> impl Iterator<Item = (&'static str, bool, Agent)> {
    let scroll = json!({"show": "below", "until": {"label": "Row 99"}});
    let wait = json!({"target": {"label": "Row 99"}, "timeout_s": 50});
    let steps = [
        step("scroll", json!({"show": "below"})),
        step("scroll", scroll.clone()),
        step("tap_text", json!({"text": "Back"})),
    ];
    let words = words.to_owned();
    let all = [
        ("scroll", scroll),
        ("wait_for", wait),
        ("batch", json!({ "steps": steps })),
    ];
    all.into_iter().map(move |(tool, args)| {
        let mut agent = Agent::at(&words, "List");
        agent.begin(tool, args);
        let has_finger = tool != "wait_for";
        if has_finger {
            // In the second screen.
            agent.wait_touch("up");
            agent.wait_touch("down");
            agent.wait_touch("move");
        } else {
            std::thread::sleep(Duration::from_millis(400));
        }
        (tool, has_finger, agent)
    })
}

/// No finger is left on the phone, and none comes down again.
fn assert_over(agent: &Agent, tool: &str, has_finger: bool, seen: &[Value]) {
    if has_finger {
        let last = of_type(seen, "agent.touch").pop().expect(tool);
        assert!(last["phase"] == "cancel" || last["phase"] == "up", "{tool}");
    }
    let later = agent.helper.listen(Duration::from_millis(700));
    assert!(of_type(&later, "agent.touch").is_empty(), "{tool}");
    assert!(of_type(&later, "agent.result").is_empty(), "{tool}");
}

#[test]
fn a_person_ends_each_of_them_at_once() {
    for (tool, has_finger, mut agent) in each_at_work("") {
        let began = Instant::now();
        agent.helper.touch("down", 0.5);
        let seen = agent.end();
        assert!(began.elapsed() < AT_ONCE, "{tool}");
        let result = seen.last().unwrap();
        assert_eq!(result["error"]["code"], "HUMAN_TAKEOVER", "{tool}");
        assert_eq!(of_type(&seen, "agent.revoked").len(), 1);
        agent.helper.touch("up", 0.5);
        assert_over(&agent, tool, has_finger, &seen);
    }
}

#[test]
fn the_agent_can_cancel_each_of_them() {
    for (tool, has_finger, mut agent) in each_at_work("") {
        let began = Instant::now();
        let cancel = json!({ "id": agent.id });
        agent.helper.call(GRANT, 99, "cancel", cancel);
        let seen = agent.end();
        assert!(began.elapsed() < AT_ONCE, "{tool}");
        assert_eq!(seen.last().unwrap()["error"]["code"], "CANCELLED", "{tool}");
        let answer = agent.helper.wait_result(99);
        assert_eq!(answer.last().unwrap()["ok"]["cancelled"], true);
        assert_over(&agent, tool, has_finger, &seen);
        // The phone is free for the next call, on the page where that one stopped.
        let screen = agent.screen();
        assert!(screen.contains("Chosen: nothing"), "{tool}: {screen}");
    }
}

#[test]
fn a_lost_phone_ends_each_of_them() {
    for (tool, has_finger, mut agent) in each_at_work("") {
        agent.helper.send(json!({"t": "disconnect"}));
        let seen = agent.end();
        // Only what acts may have done something.
        let code = if has_finger {
            "UNKNOWN_OUTCOME"
        } else {
            "PHONE_NOT_READY"
        };
        assert_eq!(seen.last().unwrap()["error"]["code"], code, "{tool}");
        assert_over(&agent, tool, has_finger, &seen);
    }
}

/// The finger is on a row, and has not moved yet.
#[test]
fn whoever_ends_it_in_its_first_moment_chooses_no_row() {
    type End = fn(&mut Agent);
    let ends: [(&str, End); 3] = [
        ("HUMAN_TAKEOVER", |agent| agent.helper.touch("down", 0.05)),
        ("HUMAN_TAKEOVER", |agent| {
            agent.helper.send(json!({"t": "agent.stop"}))
        }),
        ("CANCELLED", |agent| {
            let cancel = json!({ "id": agent.id });
            agent.helper.call(GRANT, 99, "cancel", cancel);
        }),
    ];
    for phone in BOTH {
        for (code, end) in ends {
            let mut agent = Agent::at(phone, "List");
            agent.begin("scroll", json!({"show": "below"}));
            agent.wait_touch("down");
            end(&mut agent);
            let seen = agent.end();
            assert_eq!(seen.last().unwrap()["error"]["code"], code, "{seen:#?}");
            agent.helper.touch("up", 0.05);
            agent.helper.start_agent(GRANT + 1, "view");
            agent.helper.call(GRANT + 1, 100, "observe", json!({}));
            let screen = agent.helper.result(100);
            assert!(text(&screen).contains("Chosen: nothing"), "{screen}");
        }
    }
}

#[test]
fn a_batch_waits_for_a_list_that_was_swiped() {
    for phone in BOTH {
        let mut agent = Agent::at(phone, "List");
        let seen = agent.done("observe", json!({}))["ok"]["observation_id"].clone();
        let at = |y: f64| json!({"observation_id": seen, "x": 0.5, "y": y});
        let steps = json!([
            step("swipe", json!({"from": at(0.8), "to": at(0.4)})),
            step("press", json!({"key": "home"})),
        ]);
        let done = agent.done("batch", json!({ "steps": steps }));
        let lines: Vec<&str> = text(&done).lines().collect();
        assert!(lines[2].contains("the home screen"), "{lines:#?}");
    }
}

#[test]
fn a_link_that_drops_under_the_finger_leaves_the_outcome_open() {
    let list = json!({"show": "below", "until": {"label": "Row 99"}});
    for (tool, args) in [
        ("scroll", list.clone()),
        ("batch", json!({"steps": [step("scroll", list)]})),
    ] {
        // Two taps to get there are four writes, so this is in the middle of the first screen.
        let mut agent = Agent::at("link=drops_after:20", "List");
        agent.begin(tool, args);
        let seen = agent.end();
        let result = seen.last().unwrap();
        assert_eq!(result["error"]["code"], "UNKNOWN_OUTCOME", "{result}");
        assert_eq!(fingers(&seen), 1);
        assert_over(&agent, tool, true, &seen);
    }
}
