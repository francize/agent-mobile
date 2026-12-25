//! Drives the real binary with `--simulate`: a pretend phone and a scripted Skydive peer.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const SOON: Duration = Duration::from_secs(10);
const EXIT: Duration = Duration::from_secs(3);

struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<Value>,
}

impl Helper {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mirror-helper"))
            .arg("--simulate")
            .env("RUST_LOG", "warn,webrtc=error") // Its warnings on every close hide ours.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, events) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let event = serde_json::from_str(&line).expect("stdout carries only JSON");
                if tx.send(event).is_err() {
                    return;
                }
            }
        });
        Self {
            stdin: child.stdin.take(),
            child,
            events,
        }
    }

    /// Greeting read, control ready.
    fn connected() -> Self {
        let mut helper = Self::spawn();
        helper.wait_type("skydive.account");
        helper.send(json!({"t": "geometry", "w": 1206, "h": 2622}));
        helper.send(json!({"t": "connect", "udid": "demo"}));
        helper.wait(|e| *e == control("ready"));
        helper
    }

    /// Control ready, Skydive ready, video flowing.
    fn with_skydive() -> Self {
        let mut helper = Self::connected();
        helper.start_skydive();
        helper
    }

    fn start_skydive(&mut self) {
        self.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
        self.video(1, true);
        self.wait(|e| *e == session("ready"));
    }

    fn write(&mut self, bytes: &[u8]) {
        self.stdin.as_mut().unwrap().write_all(bytes).unwrap();
    }

    fn send(&mut self, command: Value) {
        self.write(format!("{command}\n").as_bytes());
    }

    fn video(&mut self, ts: u64, key: bool) {
        // Newlines inside the payload must not end it.
        let payload = b"\0\0\0\x01\x65\n{}\n\0synthetic\n";
        self.send(json!({"t": "video", "ts": ts, "key": key, "len": payload.len()}));
        self.write(payload);
    }

    fn touch(&mut self, phase: &str, y: f64) {
        self.send(json!({"t": "touch", "phase": phase, "x": 0.5, "y": y}));
    }

    /// All events up to and including the first match.
    fn wait(&self, matches: impl Fn(&Value) -> bool) -> Vec<Value> {
        let deadline = Instant::now() + SOON;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => seen.push(event),
                Err(error) => panic!("{error}, after {seen:#?}"),
            }
            if matches(seen.last().unwrap()) {
                return seen;
            }
        }
    }

    fn wait_type(&self, t: &str) -> Value {
        self.wait(|e| e["t"] == t).pop().unwrap()
    }

    /// Everything that still comes within `time`.
    fn listen(&self, time: Duration) -> Vec<Value> {
        let deadline = Instant::now() + time;
        let left = || deadline.saturating_duration_since(Instant::now());
        std::iter::from_fn(|| self.events.recv_timeout(left()).ok()).collect()
    }

    fn close_stdin(&mut self) {
        self.stdin = None;
    }

    fn signal(&self, name: &str) {
        let pid = self.child.id().to_string();
        assert!(
            Command::new("/bin/kill")
                .args([name, &pid])
                .status()
                .unwrap()
                .success()
        );
    }

    /// Waits for exit code 0 and returns the events sent on the way out.
    fn assert_clean_exit(&mut self) -> Vec<Value> {
        let (status, seen) = self.finish();
        assert_eq!(status.code(), Some(0), "{status}");
        seen
    }

    fn finish(&mut self) -> (ExitStatus, Vec<Value>) {
        let deadline = Instant::now() + EXIT;
        let mut seen = Vec::new();
        loop {
            match self.events.recv_timeout(Duration::from_millis(20)) {
                Ok(event) => seen.push(event),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(5)),
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                seen.extend(self.listen(Duration::from_millis(200)));
                return (status, seen);
            }
            assert!(Instant::now() < deadline, "still running after {EXIT:?}");
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn control(state: &str) -> Value {
    json!({"t": "control", "state": state})
}

fn session(state: &str) -> Value {
    json!({"t": "skydive.session", "state": state})
}

fn is_agent_touch(event: &Value, phase: &str) -> bool {
    event["t"] == "skydive.touch" && event["phase"] == phase
}

/// Panics unless the agent finger was down and then left the screen.
fn assert_agent_lifted(events: &[Value]) {
    let last = of_type(events, "skydive.touch").pop();
    let lifted = last.is_some_and(|e| e["phase"] == "up" || e["phase"] == "cancel");
    assert!(lifted, "{events:#?}");
}

/// The control session reports `closed` only after it lifted every finger and key.
fn assert_phone_released(events: &[Value]) {
    assert_eq!(of_type(events, "control"), [&control("closed")]);
}

fn of_type<'a>(events: &'a [Value], t: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["t"] == t).collect()
}

#[test]
fn greets_with_hello_then_devices_then_account() {
    let helper = Helper::spawn();
    let greeting = helper.wait(|e| e["t"] == "skydive.account");
    assert_eq!(
        greeting[0],
        json!({"t": "hello", "protocol": 1, "version": VERSION})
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

    // Overtakes a connect that waits for the old session to close.
    helper.send(json!({"t": "connect", "udid": "demo"}));
    helper.wait(|e| *e == control("ready"));
    helper.send(json!({"t": "connect", "udid": "demo"}));
    helper.send(json!({"t": "disconnect"}));
    assert_eq!(helper.wait_type("control"), control("closed"));
    assert_eq!(helper.listen(Duration::from_millis(300)), [] as [Value; 0]);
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
