//! The real binary with `--simulate`: a pretend phone and a scripted Skydive peer.

// Not every test file needs all of it.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SOON: Duration = Duration::from_secs(10);
pub const EXIT: Duration = Duration::from_secs(3);

pub struct Helper {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub events: Receiver<Value>,
}

impl Helper {
    pub fn spawn() -> Self {
        Self::simulating("")
    }

    /// `words` as in docs/development.md.
    pub fn simulating(words: &str) -> Self {
        // The warnings of webrtc on every close hide ours.
        Self::logging(words, "warn,webrtc=error", Stdio::inherit())
    }

    pub fn logging(words: &str, level: &str, log: Stdio) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mirror-helper"))
            .arg("--simulate")
            .env("AGENT_MOBILE_SIM", words)
            .env("RUST_LOG", level)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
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
    pub fn connected() -> Self {
        let mut helper = Self::spawn();
        helper.wait_type("skydive.account");
        helper.send(json!({"t": "geometry", "w": 1206, "h": 2622}));
        helper.send(json!({"t": "connect", "udid": "demo"}));
        helper.wait(|e| *e == control("ready"));
        helper
    }

    /// Control ready, Skydive ready, video flowing.
    pub fn with_skydive() -> Self {
        let mut helper = Self::connected();
        helper.start_skydive();
        helper
    }

    pub fn start_skydive(&mut self) {
        self.send(json!({"t": "skydive.start", "w": 488, "h": 1056}));
        self.video(1, true);
        self.wait(|e| *e == session("ready"));
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.stdin.as_mut().unwrap().write_all(bytes).unwrap();
    }

    pub fn send(&mut self, command: Value) {
        self.write(format!("{command}\n").as_bytes());
    }

    pub fn video(&mut self, ts: u64, key: bool) {
        // Newlines inside the payload must not end it.
        let payload = b"\0\0\0\x01\x65\n{}\n\0synthetic\n";
        self.send(json!({"t": "video", "ts": ts, "key": key, "len": payload.len()}));
        self.write(payload);
    }

    pub fn touch(&mut self, phase: &str, y: f64) {
        self.send(json!({"t": "touch", "phase": phase, "x": 0.5, "y": y}));
    }

    /// Control ready, and an outside agent that may act.
    pub fn with_agent() -> Self {
        let mut helper = Self::connected();
        helper.start_agent(7, "act");
        helper
    }

    pub fn start_agent(&mut self, grant: u64, level: &str) {
        self.send(json!({"t": "agent.start", "grant": grant, "level": level}));
    }

    pub fn call(&mut self, grant: u64, id: u64, tool: &str, args: Value) {
        self.send(json!({"t": "agent.call", "id": id, "grant": grant, "tool": tool, "args": args}));
    }

    /// Everything up to the result of this call, which comes last.
    pub fn wait_result(&self, id: u64) -> Vec<Value> {
        self.wait(|e| e["t"] == "agent.result" && e["id"] == id)
    }

    pub fn result(&self, id: u64) -> Value {
        self.wait_result(id).pop().unwrap()
    }

    /// All events up to and including the first match.
    pub fn wait(&self, matches: impl Fn(&Value) -> bool) -> Vec<Value> {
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

    pub fn wait_type(&self, t: &str) -> Value {
        self.wait(|e| e["t"] == t).pop().unwrap()
    }

    /// Everything that still comes within `time`.
    pub fn listen(&self, time: Duration) -> Vec<Value> {
        let deadline = Instant::now() + time;
        let left = || deadline.saturating_duration_since(Instant::now());
        std::iter::from_fn(|| self.events.recv_timeout(left()).ok()).collect()
    }

    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    #[cfg(unix)]
    pub fn signal(&self, name: &str) {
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
    pub fn assert_clean_exit(&mut self) -> Vec<Value> {
        let (status, seen) = self.finish();
        assert_eq!(status.code(), Some(0), "{status}");
        seen
    }

    pub fn finish(&mut self) -> (ExitStatus, Vec<Value>) {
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

pub fn control(state: &str) -> Value {
    json!({"t": "control", "state": state})
}

pub fn session(state: &str) -> Value {
    json!({"t": "skydive.session", "state": state})
}

pub fn is_agent_touch(event: &Value, phase: &str) -> bool {
    event["t"] == "skydive.touch" && event["phase"] == phase
}

/// Panics unless the agent finger was down and then left the screen.
pub fn assert_agent_lifted(events: &[Value]) {
    let last = of_type(events, "skydive.touch").pop();
    let lifted = last.is_some_and(|e| e["phase"] == "up" || e["phase"] == "cancel");
    assert!(lifted, "{events:#?}");
}

/// The control session reports `closed` only after it lifted every finger and key.
pub fn assert_phone_released(events: &[Value]) {
    assert_eq!(of_type(events, "control"), [&control("closed")]);
}

pub fn of_type<'a>(events: &'a [Value], t: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["t"] == t).collect()
}
