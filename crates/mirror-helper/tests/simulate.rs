//! Drives the real binary with `--simulate`: a pretend phone and a scripted Skydive peer.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

#[test]
fn greets_with_hello_then_devices_then_account() {
    let helper = Helper::spawn();
    let greeting = helper.wait(|e| e["t"] == "skydive.account");
    assert_eq!(
        greeting[0],
        json!({"t": "hello", "protocol": 1, "version": VERSION, "virtual_screen": true})
    );
    assert_eq!(greeting[1]["t"], "devices");
    let devices = of_type(&greeting, "devices");
    let device = &devices.last().unwrap()["devices"][0];
    assert_eq!(device["name"], "Demo iPhone");
    assert_eq!(device["os_version"], "27.3");
    assert_eq!(
        (&device["support"], &device["trust"]),
        (&json!("supported"), &json!("trusted"))
    );
}

#[test]
fn connect_becomes_ready_and_takes_input() {
    let mut helper = Helper::spawn();
    helper.touch("down", 0.5); // Before any session: ignored.
    helper.send(json!({"t": "connect", "udid": "demo"}));
    let seen = helper.wait(|e| *e == control("ready"));
    assert_eq!(
        of_type(&seen, "control"),
        [&control("connecting"), &control("ready")]
    );

    helper.send(json!({"t": "geometry", "w": 1206, "h": 2622}));
    helper.touch("down", 0.8);
    helper.touch("move", 0.4);
    helper.touch("up", 0.4);
    helper.send(json!({"t": "key", "usage": 4, "down": true}));
    helper.send(json!({"t": "key", "usage": 4, "down": false}));
    helper.send(json!({"t": "button", "name": "home"}));
    helper.send(json!({"t": "text", "text": "你好 👋"}));
    assert_eq!(helper.listen(Duration::from_millis(300)), [] as [Value; 0]);

    helper.send(json!({"t": "disconnect"}));
    assert_eq!(helper.wait_type("control"), control("closed"));
}

#[test]
fn an_android_phone_is_simulated_on_request() {
    let mut helper = Helper::simulating("platform=android");
    let devices = helper.wait_type("devices");
    let device = &devices["devices"][0];
    assert_eq!(
        (&device["platform"], &device["id"]),
        (&json!("android"), &json!("DROID-0001"))
    );
    helper.send(json!({"t": "connect", "udid": "DROID-0001"}));
    helper.wait(|e| *e == control("ready"));
    helper.send(json!({"t": "button", "name": "back"}));
    // Nothing has the focus, and only an Android phone says so.
    helper.send(json!({"t": "text", "text": "hello"}));
    helper.wait_type("paste.refused");

    // Its picture would come from adb.
    helper.send(json!({"t": "screen.start", "id": "DROID-0001"}));
    let answer = helper.wait(|e| e["t"] == "screen" && e["state"] != "connecting");
    assert_eq!(answer.last().unwrap()["state"], "unavailable");
}

#[test]
fn a_link_that_drops_ends_control_and_can_come_back() {
    let mut helper = Helper::simulating("link=drops_after:2");
    for _ in 0..2 {
        helper.send(json!({"t": "connect", "udid": "demo"}));
        helper.wait(|e| *e == control("ready"));
        helper.touch("down", 0.5);
        helper.touch("up", 0.5);
        assert_eq!(helper.wait_type("control"), control("closed"));
    }
}

#[test]
fn an_unknown_word_for_the_simulated_phone_ends_the_helper() {
    let run = Command::new(env!("CARGO_BIN_EXE_mirror-helper"))
        .arg("--simulate")
        .env("AGENT_MOBILE_SIM", "platform=android,tree=slow")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(run.stdout.is_empty());
    let said = String::from_utf8(run.stderr).unwrap();
    assert!(said.contains("AGENT_MOBILE_SIM") && said.contains("tree=slow"));
}

#[test]
fn second_connect_replaces_the_first() {
    let mut helper = Helper::connected();
    helper.send(json!({"t": "connect", "udid": "demo"}));
    let seen = helper.wait(|e| *e == control("ready"));
    assert_eq!(
        seen,
        [control("closed"), control("connecting"), control("ready")]
    );
}

#[test]
fn disconnect_always_answers_closed() {
    let mut helper = Helper::spawn();
    helper.send(json!({"t": "disconnect"}));
    assert_eq!(helper.wait_type("control"), control("closed"));

    // Overtakes a connect that waits for the old session to close. When that is quicker, the
    // next session has begun and ends as well.
    helper.send(json!({"t": "connect", "udid": "demo"}));
    helper.wait(|e| *e == control("ready"));
    helper.send(json!({"t": "connect", "udid": "demo"}));
    helper.send(json!({"t": "disconnect"}));
    let seen = helper.listen(Duration::from_millis(500));
    assert_eq!(seen.last(), Some(&control("closed")), "{seen:#?}");
}

#[test]
fn skydive_needs_a_ready_phone() {
    let mut helper = Helper::spawn();
    helper.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
    let closed = helper.wait_type("skydive.session");
    assert_eq!(
        (&closed["state"], &closed["code"]),
        (&json!("closed"), &json!("device"))
    );
}

#[test]
fn skydive_runs_an_instruction_and_a_human_touch_pauses_it() {
    let mut helper = Helper::connected();
    helper.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
    helper.video(1, true);
    let seen = helper.wait(|e| *e == session("ready"));
    assert_eq!(
        of_type(&seen, "skydive.session"),
        [
            &session("connecting"),
            &session("streaming"),
            &session("ready")
        ]
    );

    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    let seen = helper.wait(|e| is_agent_touch(e, "down"));
    assert_eq!(of_type(&seen, "skydive.accepted").len(), 1);
    assert_eq!(of_type(&seen, "skydive.action")[0]["status"], "started");

    helper.wait(|e| is_agent_touch(e, "move"));
    helper.touch("down", 0.5);
    let mut seen = helper.wait(|e| *e == session("paused"));
    helper.touch("up", 0.5);
    let after = helper.listen(Duration::from_millis(500));
    assert!(
        !after.iter().any(|e| is_agent_touch(e, "move")),
        "{after:#?}"
    );
    assert!(of_type(&after, "skydive.session").is_empty(), "{after:#?}");
    seen.extend(after);
    assert_agent_lifted(&seen);

    helper.send(json!({"t": "skydive.resume"}));
    helper.wait(|e| *e == session("ready"));
    helper.video(2, true);
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    let seen = helper.wait(|e| e["t"] == "skydive.action" && e["status"] == "done");
    assert_agent_lifted(&seen);

    helper.send(json!({"t": "skydive.stop"}));
    let seen = helper.wait(|e| e["t"] == "skydive.session");
    assert_eq!(seen.last(), Some(&session("closed")));
}

#[test]
fn keys_buttons_and_paste_between_two_steps_pause_it_too() {
    let mut helper = Helper::with_skydive();
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    helper.wait(|e| e["t"] == "skydive.action" && e["status"] == "done");
    // Option of a shortcut that is meant for the Mac.
    helper.send(json!({"t": "key", "usage": 0xE2, "down": true}));
    helper.send(json!({"t": "key", "usage": 0xE2, "down": false}));
    let after = helper.listen(Duration::from_millis(300));
    assert!(of_type(&after, "skydive.session").is_empty(), "{after:#?}");

    for human in [
        json!({"t": "button", "name": "home"}),
        json!({"t": "key", "usage": 4, "down": true}),
        json!({"t": "text", "text": "hello"}),
    ] {
        helper.send(human);
        helper.wait(|e| *e == session("paused"));
        helper.send(json!({"t": "skydive.resume"}));
        helper.wait(|e| *e == session("ready"));
    }
}

#[test]
fn halt_stops_actions_until_the_next_instruction() {
    let mut helper = Helper::with_skydive();
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    helper.wait(|e| is_agent_touch(e, "move"));
    helper.send(json!({"t": "skydive.halt"}));
    let seen = helper.listen(Duration::from_millis(300));
    assert_agent_lifted(&seen);
    assert!(
        of_type(&seen, "skydive.session").is_empty(),
        "halt is not a pause: {seen:#?}"
    );
    let later = helper.listen(Duration::from_millis(300));
    assert!(of_type(&later, "skydive.touch").is_empty(), "{later:#?}");

    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    helper.wait(|e| is_agent_touch(e, "down"));
}

#[test]
fn pause_holds_until_resume() {
    let mut helper = Helper::with_skydive();
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    helper.wait(|e| is_agent_touch(e, "move"));
    helper.send(json!({"t": "skydive.pause"}));
    let mut seen = helper.wait(|e| *e == session("paused"));
    seen.extend(helper.listen(Duration::from_millis(300)));
    assert_agent_lifted(&seen);
    helper.send(json!({"t": "skydive.resume"}));
    helper.wait(|e| *e == session("ready"));
}

#[test]
fn losing_the_phone_ends_skydive() {
    let mut helper = Helper::with_skydive();
    helper.send(json!({"t": "disconnect"}));
    let mut seen = helper.wait(|e| e["t"] == "skydive.session" || e["t"] == "control");
    seen.extend(helper.listen(Duration::from_millis(500)));
    assert_eq!(of_type(&seen, "control"), [&control("closed")]);
    assert_eq!(of_type(&seen, "skydive.session"), [&session("closed")]);
}

#[test]
fn starting_again_replaces_the_session() {
    let mut helper = Helper::with_skydive();
    helper.send(json!({"t": "skydive.start", "w": 1056, "h": 488}));
    let seen = helper.wait(|e| *e == session("ready"));
    let states = of_type(&seen, "skydive.session");
    assert_eq!(
        states,
        [
            &session("closed"),
            &session("connecting"),
            &session("streaming"),
            &session("ready")
        ]
    );
    helper.video(1, true);
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    helper.wait(|e| is_agent_touch(e, "down"));

    // A stop also takes back a start that still waits for the old session.
    helper.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
    helper.send(json!({"t": "skydive.stop"}));
    helper.wait(|e| *e == session("closed"));
    let after = helper.listen(Duration::from_millis(300));
    assert!(of_type(&after, "skydive.session").is_empty(), "{after:#?}");
}

#[test]
fn a_stream_without_a_key_frame_asks_for_one() {
    let mut helper = Helper::connected();
    helper.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
    helper.video(1, false);
    helper.wait_type("skydive.keyframe");
}

#[test]
fn sign_in_can_be_shown_again_cancelled_and_completed() {
    let mut helper = Helper::spawn();
    helper.wait_type("skydive.account");
    helper.send(json!({"t": "skydive.logout"}));
    let signed_out =
        json!({"t": "skydive.account", "signed_in": false, "email": null, "plan": null});
    assert_eq!(helper.wait_type("skydive.account"), signed_out);

    helper.send(json!({"t": "skydive.login"}));
    let waiting = helper.wait_type("skydive.login");
    assert_eq!(waiting["state"], "waiting");
    assert!(waiting["url"].as_str().unwrap().starts_with("https://"));
    helper.send(json!({"t": "skydive.login"}));
    assert_eq!(helper.wait_type("skydive.login"), waiting);
    helper.send(json!({"t": "skydive.login_cancel"}));
    assert_eq!(helper.wait_type("skydive.login")["state"], "cancelled");
    assert_eq!(helper.wait_type("skydive.account"), signed_out);

    helper.send(json!({"t": "skydive.login"}));
    assert_eq!(helper.wait_type("skydive.login")["state"], "waiting");
    assert_eq!(helper.wait_type("skydive.login")["state"], "done");
    assert_eq!(helper.wait_type("skydive.account")["signed_in"], true);
}

#[test]
fn the_allowance_is_read_only_when_asked_for() {
    let mut helper = Helper::connected();
    helper.send(json!({"t": "skydive.logout"}));
    let quiet = helper.wait(|e| e["t"] == "skydive.account");
    assert!(of_type(&quiet, "skydive.limits").is_empty(), "{quiet:#?}");
    for _ in 0..2 {
        helper.send(json!({"t": "skydive.limits"}));
        let answer = helper.wait_type("skydive.limits");
        assert_eq!(answer["windows"][0]["seconds"], 604_800);
        assert!(answer["windows"][0]["resets_at"].is_i64());
    }
}

#[test]
fn bad_lines_do_not_disturb_the_next_command() {
    let mut helper = Helper::spawn();
    helper.wait_type("skydive.account");
    helper.write(b"garbage\n{\"t\":\"from.the.future\"}\n\xff\xff\n");
    helper.video(1, true); // No session: dropped, framing intact.
    helper.send(json!({"t": "connect", "udid": "demo"}));
    helper.wait(|e| *e == control("ready"));
}

#[test]
fn a_payload_over_the_limit_ends_the_process() {
    let mut helper = Helper::connected();
    helper.send(json!({"t": "video", "ts": 1, "key": true, "len": 16 * 1024 * 1024 + 1}));
    assert_phone_released(&helper.assert_clean_exit());
}

#[test]
fn end_of_stdin_lifts_everything_and_exits() {
    let mut helper = Helper::with_skydive();
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    let mut seen = helper.wait(|e| is_agent_touch(e, "move"));
    helper.close_stdin();
    seen.extend(helper.assert_clean_exit());
    assert_agent_lifted(&seen);
    assert_eq!(of_type(&seen, "skydive.session"), [&session("closed")]);
    assert_phone_released(&seen);
}

#[test]
fn end_of_stdin_with_a_human_finger_down_and_a_cut_payload() {
    let mut helper = Helper::connected();
    helper.touch("down", 0.5);
    helper.send(json!({"t": "video", "ts": 1, "key": true, "len": 100}));
    helper.write(b"cut");
    helper.close_stdin();
    assert_phone_released(&helper.assert_clean_exit());
}

#[test]
fn signals_exit_cleanly() {
    for name in ["-TERM", "-INT"] {
        let mut helper = Helper::with_skydive();
        helper.signal(name);
        assert_phone_released(&helper.assert_clean_exit());
    }
}

#[test]
fn broken_stdout_ends_the_process() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mirror-helper"))
        .arg("--simulate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(b"{\"t\":\"disconnect\"}\n");
    let deadline = Instant::now() + EXIT;
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "still running without a reader");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn arguments() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mirror-helper"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let version = run(&["--version"]);
    assert_eq!(
        version.stdout,
        format!("mirror-helper {VERSION}\n").as_bytes()
    );
    assert!(version.status.success());
    let unknown = run(&["--nope"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
}

/// What remains of a killed app: every pipe is broken, also the one for the log. The helper must
/// still end in order, because that is what lifts the finger.
#[test]
fn a_killed_app_does_not_crash_the_helper() {
    for log in ["warn", "debug"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mirror-helper"))
            .arg("--simulate")
            .env("RUST_LOG", log)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut send = |command: Value| writeln!(stdin, "{command}").unwrap();
        send(json!({"t": "geometry", "w": 1206, "h": 2622}));
        send(json!({"t": "connect", "udid": "demo"}));
        let mut line = String::new();
        while !line.contains("\"ready\"") {
            line.clear();
            assert_ne!(stdout.read_line(&mut line).unwrap(), 0, "ended, log {log}");
        }
        send(json!({"t": "touch", "phase": "down", "x": 0.5, "y": 0.5}));
        drop(stdout);
        // Makes it write to the broken pipe before it learns that stdin has ended.
        send(json!({"t": "disconnect"}));
        std::thread::sleep(Duration::from_millis(200));
        drop(stdin);
        let deadline = Instant::now() + EXIT;
        let status = loop {
            match child.try_wait().unwrap() {
                Some(status) => break status,
                None if Instant::now() > deadline => {
                    child.kill().unwrap();
                    panic!("still running, log {log}");
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        assert!(status.success(), "{status}, log {log}");
    }
}

// An outside agent

/// Much less than what runs would still take, and enough for a busy Mac.
const AT_ONCE: Duration = Duration::from_secs(2);

fn is_outside_touch(event: &Value, phase: &str) -> bool {
    event["t"] == "agent.touch" && event["phase"] == phase
}

fn outside_phases(events: &[Value]) -> Vec<&str> {
    let touches = of_type(events, "agent.touch").into_iter();
    touches.map(|e| e["phase"].as_str().unwrap()).collect()
}

fn revoked(grant: u64) -> Value {
    json!({"t": "agent.revoked", "grant": grant})
}

fn code(result: &Value) -> &str {
    assert!(result.get("ok").is_none(), "{result}");
    assert!(!result["error"]["message"].as_str().unwrap().is_empty());
    result["error"]["code"].as_str().unwrap()
}

/// A drawing that takes more than seven seconds.
fn long_drawing() -> Value {
    json!({
        "path": "M0 0 H10 V1 H0 V2 H10 V3 H0 V4 H10 V5 H0 V6 H10 V7 H0 V8 H10 V9 H0",
        "view_box": [0, 0, 10, 10],
        "frame": [0.0, 0.2, 1.0, 0.8],
    })
}

/// Panics unless the events say, in this order: the finger is up, the grant is over, the call
/// has failed.
fn assert_taken_over(events: &[Value], grant: u64, id: u64) {
    let place = |what: &dyn Fn(&Value) -> bool| events.iter().position(what);
    let last_touch = events.iter().rposition(|e| e["t"] == "agent.touch");
    let up = last_touch.expect("the finger was down");
    assert_eq!(events[up]["phase"], "cancel", "{events:#?}");
    let told = place(&|e| *e == revoked(grant)).expect("agent.revoked");
    let answered = place(&|e| e["t"] == "agent.result" && e["id"] == id).expect("a result");
    assert!(up < told && told < answered, "{events:#?}");
    assert_eq!(code(&events[answered]), "HUMAN_TAKEOVER");
    assert_eq!(events[answered]["grant"], grant);
}

#[test]
fn an_outside_agent_taps_where_it_says() {
    let mut helper = Helper::with_agent();
    helper.call(
        7,
        1,
        "tap",
        json!({"at": {"observation_id": "o1", "x": 0.25, "y": 0.5}}),
    );
    let seen = helper.wait_result(1);
    let touch =
        |phase| json!({"t": "agent.touch", "grant": 7, "phase": phase, "x": 0.25, "y": 0.5});
    assert_eq!(seen[..2], [touch("down"), touch("up")]);
    let result = &seen[2];
    assert_eq!(result["ok"]["hit"]["at"], json!([0.25, 0.5]));
    assert_eq!(result["text"], "Tapped (0.25, 0.5). No control changed.");
}

/// The app cancels a call with a new grant, and the next call may be on its way before the finger
/// is up.
#[test]
fn a_finger_says_for_which_grant_it_is_there() {
    let mut helper = Helper::with_agent();
    let at = json!({"observation_id": "o1", "x": 0.5, "y": 0.5});
    helper.call(7, 1, "long_press", json!({"at": at, "hold_ms": 5000}));
    let mut seen = helper.wait(|e| is_outside_touch(e, "down"));
    helper.start_agent(8, "act");
    helper.call(8, 2, "tap", json!({"at": at}));
    seen.extend(helper.wait_result(2));
    let touches = of_type(&seen, "agent.touch").into_iter();
    let told: Vec<_> = touches
        .map(|e| (e["phase"].as_str().unwrap(), e["grant"].as_u64().unwrap()))
        .collect();
    assert_eq!(told, [("down", 7), ("cancel", 7), ("down", 8), ("up", 8)]);
}

#[test]
fn every_gesture_lands_and_lifts() {
    let mut helper = Helper::with_agent();
    let at = json!({"observation_id": "o1", "x": 0.5, "y": 0.5});
    let to = json!({"observation_id": "o1", "x": 0.5, "y": 0.2});

    helper.call(7, 1, "double_tap", json!({"at": at}));
    let seen = helper.wait_result(1);
    assert_eq!(outside_phases(&seen), ["down", "up", "down", "up"]);

    for (id, args, time) in [
        (2, json!({"at": at}), 800),
        (3, json!({"at": at, "hold_ms": 1600}), 1600),
    ] {
        helper.call(7, id, "long_press", args);
        helper.wait(|e| is_outside_touch(e, "down"));
        let down = Instant::now();
        helper.wait(|e| is_outside_touch(e, "up"));
        assert!(down.elapsed().as_millis() > time * 3 / 4);
        assert_eq!(helper.result(id)["ok"]["sent"], true);
    }

    for (id, args, said) in [
        (
            4,
            json!({"from": at, "to": to}),
            "Swiped from (0.5, 0.5) to (0.5, 0.2).",
        ),
        (
            5,
            json!({"from": at, "to": to, "hold_ms": 300}),
            "Dragged from (0.5, 0.5) to (0.5, 0.2).",
        ),
    ] {
        helper.call(7, id, "swipe", args);
        let seen = helper.wait_result(id);
        let touches = of_type(&seen, "agent.touch");
        assert!(touches.len() > 8, "{seen:#?}");
        assert_eq!(touches[0]["phase"], "down");
        assert_eq!(touches[0]["y"], 0.5);
        let last = touches.last().unwrap();
        assert_eq!((&last["phase"], &last["y"]), (&json!("up"), &json!(0.2)));
        let result = seen.last().unwrap();
        assert!(
            result["text"].as_str().unwrap().starts_with(said),
            "{result}"
        );
        assert_eq!(result["ok"]["hit"]["at"], json!([0.5, 0.5]));
        assert_eq!(result["ok"]["changed"], false);
    }
}

#[test]
fn a_drawing_lifts_between_its_parts() {
    let mut helper = Helper::with_agent();
    let drawing = json!({
        "path": "M0 0 h50 M50 50 q25 25 50 0 z", "view_box": [0, 0, 100, 100],
        "frame": [0.2, 0.2, 0.8, 0.476],
    });
    helper.call(7, 1, "draw", drawing);
    let seen = helper.wait_result(1);
    let phases = outside_phases(&seen);
    let count = |phase| phases.iter().filter(|p| **p == phase).count();
    assert_eq!((count("down"), count("up"), count("cancel")), (2, 2, 0));
    let up = phases.iter().position(|p| *p == "up").unwrap();
    assert_eq!(phases[up + 1], "down", "{phases:?}");
    for touch in of_type(&seen, "agent.touch") {
        let (x, y) = (touch["x"].as_f64().unwrap(), touch["y"].as_f64().unwrap());
        assert!((0.2..=0.8).contains(&x) && (0.2..=0.476).contains(&y));
    }
    let text = seen.last().unwrap()["text"].as_str().unwrap();
    assert!(text.starts_with("Drew 2 strokes. "), "{text}");
}

#[test]
fn buttons_are_pressed_and_an_iphone_has_no_back() {
    let mut helper = Helper::with_agent();
    let keys = ["home", "app_switcher", "volume_up", "volume_down", "lock"];
    for (id, key) in (1..).zip(keys) {
        helper.call(7, id, "press", json!({"key": key}));
        let result = helper.result(id);
        assert_eq!(result["ok"]["sent"], true, "{key}");
        assert!(result["ok"]["changed"].is_boolean(), "{key}");
        let text = result["text"].as_str().unwrap();
        assert!(text.starts_with(&format!("Pressed {key}.")), "{text}");
        assert_eq!(text.contains("locked"), key == "lock", "{text}");
    }
    helper.call(7, 9, "press", json!({"key": "back"}));
    let result = helper.result(9);
    assert_eq!(code(&result), "UNSUPPORTED");
    let advice = result["error"]["message"].as_str().unwrap();
    assert!(
        advice.contains("Tap the back button on the screen"),
        "{advice}"
    );
}

#[test]
fn wrong_arguments_are_refused_before_the_phone_is_touched() {
    let mut helper = Helper::with_agent();
    let line =
        |path: &str| json!({"path": path, "view_box": [0, 0, 10, 10], "frame": [0, 0, 1, 1]});
    let at = json!({"observation_id": "o1", "x": 0.5, "y": 0.5});
    let wrong = [
        ("tap", Value::Null),
        ("tap", json!({})),
        ("tap", json!({"at": {"observation_id": "o1", "x": 0.5}})),
        (
            "tap",
            json!({"at": {"observation_id": "o1", "x": 1.5, "y": 0.5}}),
        ),
        (
            "double_tap",
            json!({"at": {"observation_id": "o1", "x": 0.5, "y": -0.1}}),
        ),
        ("long_press", json!({"at": at, "hold_ms": -5})),
        ("long_press", json!({"at": at, "hold_ms": 3_600_000})),
        ("swipe", json!({"from": at, "to": at})),
        ("swipe", json!({"from": at})),
        ("draw", line("")),
        ("draw", line("M0 0 A5 5 0 0 1 9 9")),
        ("draw", line("M0 0 L5 5 X")),
        ("draw", line("M0 0 L1e999 5")),
        (
            "draw",
            json!({"path": "M0 0 L5 5", "view_box": [0, 0, 0, 0], "frame": [0, 0, 1, 1]}),
        ),
        ("press", json!({"key": "siri"})),
        ("cancel", json!({})),
    ];
    for (id, (tool, args)) in (1..).zip(wrong) {
        helper.call(7, id, tool, args.clone());
        let seen = helper.wait_result(id);
        assert_eq!(
            code(&seen[0]),
            "INVALID_ARGUMENT",
            "{tool} {args}: {seen:#?}"
        );
    }
    helper.call(7, 99, "fly", json!({}));
    assert_eq!(code(&helper.result(99)), "UNSUPPORTED");
}

#[test]
fn a_call_that_cannot_be_read_gets_its_answer_too() {
    let mut helper = Helper::with_agent();
    let path = |points: usize| {
        format!(
            "M0 0 L{}",
            " 1.123456789012345678 9.12345678901234567".repeat(points)
        )
    };
    let line =
        |path: String| json!({"path": path, "view_box": [0, 0, 10, 10], "frame": [0, 0, 1, 1]});
    let deep = (0..200).fold(json!(1), |inner, _| json!([inner]));
    let at = json!({"observation_id": "o1", "x": 0.5, "y": 0.5});
    helper.call(7, 1, "draw", line(path(30_000)));
    helper.call(7, 2, "tap", json!({"at": at, "more": deep}));
    helper.call(7, 3, "draw", line(path(20_001)));
    helper.call(7, 4, "tap", json!({"at": at}));
    let seen = helper.wait_result(4);
    let results = of_type(&seen, "agent.result");
    let ids: Vec<&Value> = results.iter().map(|e| &e["id"]).collect();
    assert_eq!(ids, [1, 2, 3, 4]);
    for (result, advice) in results.iter().zip(["split", "nested too deep", "Split"]) {
        assert_eq!(code(result), "INVALID_ARGUMENT");
        let message = result["error"]["message"].as_str().unwrap();
        assert!(message.contains(advice), "{message}");
    }
    assert_eq!(results[3]["ok"]["sent"], true);
}

#[test]
fn a_drawing_that_takes_too_long_says_to_split_it() {
    let mut helper = Helper::with_agent();
    let path = "M0 0 H10 V10 H0 V0 ".repeat(20);
    let args = json!({"path": path, "view_box": [0, 0, 10, 10], "frame": [0, 0, 1, 1]});
    helper.call(7, 1, "draw", args);
    let seen = helper.wait_result(1);
    assert_eq!(code(&seen[0]), "INVALID_ARGUMENT");
    let advice = seen[0]["error"]["message"].as_str().unwrap();
    assert!(advice.contains("Split it"), "{advice}");
}

#[test]
fn calls_run_one_after_the_other() {
    let mut helper = Helper::with_agent();
    for (id, x) in [(1, 0.1), (2, 0.2), (3, 0.3)] {
        helper.call(
            7,
            id,
            "tap",
            json!({"at": {"observation_id": "o1", "x": x, "y": 0.5}}),
        );
    }
    let seen = helper.wait_result(3);
    let order: Vec<Value> = seen
        .iter()
        .map(|e| match e["t"] == "agent.touch" {
            true => json!([e["phase"], e["x"]]),
            false => e["id"].clone(),
        })
        .collect();
    let expected = json!([
        ["down", 0.1],
        ["up", 0.1],
        1,
        ["down", 0.2],
        ["up", 0.2],
        2,
        ["down", 0.3],
        ["up", 0.3],
        3,
    ]);
    assert_eq!(json!(order), expected);
}

#[test]
fn a_person_takes_over_in_the_middle_of_a_drawing() {
    let mut helper = Helper::with_agent();
    helper.call(7, 1, "draw", long_drawing());
    helper.call(
        7,
        2,
        "tap",
        json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
    );
    helper.wait(|e| is_outside_touch(e, "move"));
    let touched = Instant::now();
    helper.touch("down", 0.5);
    let seen = helper.wait_result(2);
    assert!(touched.elapsed() < AT_ONCE);
    assert_taken_over(&seen, 7, 1);
    assert_eq!(code(seen.last().unwrap()), "HUMAN_TAKEOVER");
    let advice = seen.last().unwrap()["error"]["message"].as_str().unwrap();
    assert!(advice.contains("Do not try again"), "{advice}");

    helper.touch("move", 0.4);
    helper.touch("up", 0.4);
    let after = helper.listen(Duration::from_millis(400));
    assert_eq!(
        after,
        [] as [Value; 0],
        "neither finger nor a second result"
    );

    // Until the person says go on. The old number stays worthless.
    helper.call(
        7,
        3,
        "tap",
        json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
    );
    assert_eq!(code(&helper.result(3)), "HUMAN_TAKEOVER");
    helper.start_agent(8, "act");
    helper.call(
        7,
        4,
        "tap",
        json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
    );
    assert_eq!(code(&helper.result(4)), "HUMAN_TAKEOVER");
    helper.call(
        8,
        5,
        "tap",
        json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
    );
    assert_eq!(helper.result(5)["ok"]["sent"], true);
}

#[test]
fn a_waiting_call_holds_up_neither_the_person_nor_other_commands() {
    let mut helper = Helper::with_agent();
    let hold = json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}, "hold_ms": 9000});
    helper.call(7, 1, "long_press", hold);
    helper.wait(|e| is_outside_touch(e, "down"));
    let began = Instant::now();
    helper.send(json!({"t": "skydive.limits"}));
    helper.wait_type("skydive.limits");
    helper.touch("down", 0.5);
    let mut seen = vec![json!({"t": "agent.touch", "phase": "down"})];
    seen.extend(helper.wait_result(1));
    assert!(began.elapsed() < AT_ONCE);
    assert_taken_over(&seen, 7, 1);
}

#[test]
fn every_human_input_ends_the_grant_also_of_an_agent_that_only_looks() {
    let mut helper = Helper::connected();
    let inputs = [
        json!({"t": "touch", "phase": "down", "x": 0.5, "y": 0.5}),
        json!({"t": "key", "usage": 4, "down": true}),
        json!({"t": "button", "name": "home"}),
        json!({"t": "text", "text": "hello"}),
    ];
    for (grant, input) in (1..).zip(inputs) {
        let level = if grant % 2 == 0 { "act" } else { "view" };
        helper.start_agent(grant, level);
        // Option of a shortcut that is meant for the Mac.
        helper.send(json!({"t": "key", "usage": 0xE2, "down": true}));
        helper.send(json!({"t": "key", "usage": 0xE2, "down": false}));
        let quiet = helper.listen(Duration::from_millis(100));
        assert_eq!(quiet, [] as [Value; 0]);
        helper.send(input.clone());
        assert_eq!(helper.wait_type("agent.revoked"), revoked(grant), "{input}");
        helper.send(json!({"t": "touch", "phase": "up", "x": 0.5, "y": 0.5}));
        helper.call(
            grant,
            grant,
            "tap",
            json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
        );
        assert_eq!(code(&helper.result(grant)), "HUMAN_TAKEOVER", "{input}");
    }
}

#[test]
fn an_agent_that_may_only_look_cannot_act() {
    let mut helper = Helper::connected();
    helper.start_agent(7, "view");
    for (id, tool) in (1..).zip(["tap", "swipe", "draw", "press", "fly"]) {
        helper.call(
            7,
            id,
            tool,
            json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}, "key": "home"}),
        );
        assert_eq!(code(&helper.wait_result(id)[0]), "NOT_PERMITTED", "{tool}");
    }
}

#[test]
fn a_call_can_be_cancelled_while_it_runs_and_while_it_waits() {
    let mut helper = Helper::with_agent();
    let tap = json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}});
    helper.call(7, 1, "draw", long_drawing());
    helper.call(7, 2, "tap", tap.clone());
    helper.call(7, 3, "tap", tap);
    helper.wait(|e| is_outside_touch(e, "move"));

    helper.call(7, 4, "cancel", json!({"id": 2}));
    let seen = helper.wait_result(4);
    let results = of_type(&seen, "agent.result");
    assert_eq!(code(results[0]), "CANCELLED");
    assert_eq!(results[0]["id"], 2);
    assert_eq!(results[1]["ok"], json!({"cancelled": true}));
    assert!(!outside_phases(&seen).contains(&"cancel"), "still drawing");

    let began = Instant::now();
    helper.call(7, 5, "cancel", json!({"id": 1}));
    let seen = helper.wait_result(3);
    assert!(began.elapsed() < AT_ONCE);
    let phases = outside_phases(&seen);
    let end = &phases[phases.len() - 3..];
    assert_eq!(
        end,
        ["cancel", "down", "up"],
        "first up, then the next call"
    );
    let results = of_type(&seen, "agent.result");
    let ids: Vec<&Value> = results.iter().map(|e| &e["id"]).collect();
    assert_eq!(ids, [1, 5, 3]);
    assert_eq!(code(results[0]), "CANCELLED");
    assert_eq!(results[2]["ok"]["sent"], true);

    helper.call(7, 6, "cancel", json!({"id": 1}));
    assert_eq!(helper.result(6)["ok"], json!({"cancelled": false}));
    assert_eq!(helper.listen(Duration::from_millis(300)), [] as [Value; 0]);
}

#[test]
fn stopping_and_starting_again_end_what_runs() {
    let mut helper = Helper::with_agent();
    for (id, next) in [
        (1, json!({"t": "agent.start", "grant": 8, "level": "act"})),
        (2, json!({"t": "agent.stop"})),
    ] {
        helper.call(6 + id, id, "draw", long_drawing());
        helper.wait(|e| is_outside_touch(e, "move"));
        helper.send(next);
        let mut seen = helper.wait_result(id);
        assert_eq!(code(seen.last().unwrap()), "HUMAN_TAKEOVER");
        assert_eq!(seen.last().unwrap()["grant"], 6 + id);
        seen.extend(helper.listen(Duration::from_millis(200)));
        assert_eq!(outside_phases(&seen).last(), Some(&"cancel"));
        // The app did it, so nobody has to tell the app.
        assert!(of_type(&seen, "agent.revoked").is_empty(), "{seen:#?}");
    }
    helper.touch("down", 0.5);
    assert_eq!(helper.listen(Duration::from_millis(200)), [] as [Value; 0]);
}

#[test]
fn a_phone_that_goes_away_ends_the_grant_and_every_call() {
    let mut helper = Helper::spawn();
    helper.wait_type("skydive.account");
    let tap = json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}});
    helper.start_agent(6, "act");
    assert_eq!(helper.wait_type("agent.revoked"), revoked(6));
    helper.call(6, 1, "tap", tap.clone());
    assert_eq!(code(&helper.result(1)), "PHONE_NOT_READY");

    for (last, first) in [
        (json!({"t": "disconnect"}), 10),
        (json!({"t": "connect", "udid": "demo"}), 20),
    ] {
        helper.send(json!({"t": "geometry", "w": 1206, "h": 2622}));
        helper.send(json!({"t": "connect", "udid": "demo"}));
        helper.wait(|e| *e == control("ready"));
        helper.start_agent(first, "act");
        helper.call(first, first, "draw", long_drawing());
        helper.call(first, first + 1, "tap", tap.clone());
        helper.wait(|e| is_outside_touch(e, "move"));
        helper.send(last);
        let seen = helper.wait(|e| *e == control("closed"));
        assert_eq!(outside_phases(&seen).last(), Some(&"cancel"));
        assert_eq!(of_type(&seen, "agent.revoked"), [&revoked(first)]);
        let results = of_type(&seen, "agent.result");
        let codes: Vec<&str> = results.iter().map(|e| code(e)).collect();
        assert_eq!(codes, ["UNKNOWN_OUTCOME", "PHONE_NOT_READY"]);
    }
    helper.wait(|e| *e == control("ready"));
    helper.call(20, 30, "tap", tap);
    assert_eq!(
        code(&helper.result(30)),
        "HUMAN_TAKEOVER",
        "a new connection"
    );
}

#[test]
fn end_of_stdin_in_the_middle_of_a_drawing_lifts_the_finger() {
    let mut helper = Helper::with_agent();
    helper.call(7, 1, "draw", long_drawing());
    helper.call(
        7,
        2,
        "tap",
        json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
    );
    let mut seen = helper.wait(|e| is_outside_touch(e, "move"));
    helper.close_stdin();
    seen.extend(helper.assert_clean_exit());
    assert_eq!(outside_phases(&seen).last(), Some(&"cancel"));
    let results = of_type(&seen, "agent.result");
    let ids: Vec<&Value> = results.iter().map(|e| &e["id"]).collect();
    assert_eq!(ids, [1, 2]);
    assert_phone_released(&seen);
}

#[test]
fn skydive_and_an_outside_agent_never_share_the_phone() {
    let mut helper = Helper::with_agent();
    helper.call(7, 1, "draw", long_drawing());
    helper.wait(|e| is_outside_touch(e, "move"));
    helper.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
    helper.video(1, true);
    let seen = helper.wait(|e| *e == session("ready"));
    assert_taken_over(&seen, 7, 1);

    let tap = json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}});
    helper.call(7, 2, "tap", tap.clone());
    assert_eq!(code(&helper.result(2)), "DEVICE_BUSY");
    helper.start_agent(8, "act");
    assert_eq!(helper.wait_type("agent.revoked"), revoked(8));
    helper.call(8, 3, "tap", tap.clone());
    assert_eq!(code(&helper.result(3)), "DEVICE_BUSY");

    // None of this disturbed Skydive, and a person still pauses it.
    helper.send(json!({"t": "skydive.text", "text": "scroll down"}));
    helper.wait(|e| is_agent_touch(e, "move"));
    helper.touch("down", 0.5);
    let seen = helper.wait(|e| *e == session("paused"));
    assert!(of_type(&seen, "agent.revoked").is_empty(), "{seen:#?}");
    helper.touch("up", 0.5);

    helper.send(json!({"t": "skydive.stop"}));
    helper.wait(|e| *e == session("closed"));
    helper.start_agent(9, "act");
    helper.call(9, 4, "tap", tap);
    assert_eq!(helper.result(4)["ok"]["sent"], true);
}

#[test]
fn ready_says_before_any_grant_whether_the_phone_can_be_read() {
    let mut helper = Helper::connected();
    helper.call(0, 1, "ready", json!({}));
    assert_eq!(helper.result(1)["ok"], json!({}));

    let mut helper = Helper::simulating("runner=missing");
    helper.send(json!({"t": "connect", "udid": "demo-iphone"}));
    helper.wait(|e| *e == control("ready"));
    helper.call(0, 1, "ready", json!({}));
    assert_eq!(code(&helper.result(1)), "RUNNER_REQUIRED");
}

#[test]
fn rest_ends_the_grant_and_tells_nobody_of_a_takeover() {
    let mut helper = Helper::with_agent();
    helper.call(7, 1, "rest", json!({}));
    assert_eq!(helper.result(1)["ok"], json!({}));
    helper.call(7, 2, "press", json!({"key": "home"}));
    assert_eq!(code(&helper.result(2)), "HUMAN_TAKEOVER");
    helper.start_agent(8, "act");
    helper.call(8, 3, "press", json!({"key": "home"}));
    let seen = helper.wait_result(3);
    assert!(of_type(&seen, "agent.revoked").is_empty());
    assert_eq!(seen.last().unwrap()["ok"]["sent"], true);
}

#[test]
fn an_outside_agent_reads_the_screen_and_taps_a_text() {
    let mut helper = Helper::with_agent();
    helper.call(7, 1, "tap_text", json!({"text": "Demo"}));
    assert_eq!(helper.result(1)["ok"]["what"], json!(["Demo opened"]));
    helper.call(7, 2, "observe", json!({}));
    let seen = helper.result(2);
    assert_eq!(seen["ok"]["app"]["name"], "Demo");
    assert!(seen["text"].as_str().unwrap().contains("Count: 0"));
    helper.call(7, 3, "tap_text", json!({"text": "Count"}));
    let tapped = helper.result(3);
    assert_eq!(tapped["ok"]["changed"], true);
    assert_eq!(tapped["ok"]["hit"]["label"], "Count");
    assert!(
        tapped["text"].as_str().unwrap().contains("Count: 1"),
        "{tapped}"
    );
}

#[test]
fn setup_requests_are_answered_and_hold_nothing_up() {
    let mut helper = Helper::connected();
    helper.send(json!({"t": "image.install", "udid": "demo", "dir": "/nowhere", "replace": false}));
    helper.send(json!({"t": "developer_mode.reveal", "udid": "demo"}));
    helper.send(json!({"t": "skydive.limits"}));
    let seen = helper.wait(|e| e["t"] == "image.install");
    assert_eq!(
        seen.last().unwrap(),
        &json!({"t": "image.install", "udid": "demo"})
    );
    for answer in ["developer_mode.reveal", "skydive.limits"] {
        assert!(seen.iter().any(|e| e["t"] == answer), "{answer}: {seen:?}");
    }
}
