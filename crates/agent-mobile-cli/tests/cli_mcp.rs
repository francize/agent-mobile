//! `agent-mobile mcp` as an agent sees it: the real binary over stdio, and a small app that
//! listens on a socket like AgentMobile does. The messages are described in docs/mcp.md.
#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BIN: &str = env!("CARGO_BIN_EXE_agent-mobile");
/// What the app ships as `agent-mobile`.
const BUNDLED: &str = env!("CARGO_BIN_EXE_agent-mobile-mcp");
const SOON: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_millis(300);
const UNKNOWN_TOOL: i64 = -32602;
/// Those of the spec. What each of them takes is tested next to its definition.
const TOOLS: [&str; 29] = [
    "list_phones",
    "phone_status",
    "virtual_desktop",
    "observe",
    "wait_for",
    "tap_text",
    "tap",
    "double_tap",
    "long_press",
    "scroll",
    "swipe",
    "draw",
    "type_text",
    "press",
    "set_orientation",
    "batch",
    "ask_human",
    "list_apps",
    "open_app",
    "stop_app",
    "open_url",
    "install_app",
    "uninstall_app",
    "read_logs",
    "crash_logs",
    "record_screen",
    "push_file",
    "pull_file",
    "shell",
];

/// Everything of one test, in a folder with a short path: a socket allows 104 bytes.
struct Desk {
    folder: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let folder = tempfile::Builder::new().prefix("am").tempdir().unwrap();
        Self { folder }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut command = Command::new(program.as_ref());
        command
            .arg("mcp")
            .env("HOME", self.folder.path())
            .env("AGENT_MOBILE_HOME", self.path("cli"))
            .env("AGENT_MOBILE_MCP_SOCKET", self.path("s"))
            .env("AGENT_MOBILE_MCP_OPEN", self.path("open"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Takes the place of `open`: writes down what it was asked to open.
    fn opener(&self, exit: i32) {
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}.part' && mv '{0}.part' '{0}'\nexit {exit}\n",
            self.path("opened").display()
        );
        std::fs::write(self.path("open"), script).unwrap();
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.path("open"), runs).unwrap();
    }

    fn opened(&self) -> Option<String> {
        std::fs::read_to_string(self.path("opened")).ok()
    }

    /// Waits until the agent asked for the app.
    fn until_opened(&self) -> String {
        let end = Instant::now() + SOON;
        while Instant::now() < end {
            if let Some(opened) = self.opened() {
                return opened;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("nobody opened the app");
    }
}

struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
    frames: Receiver<Value>,
}

impl Agent {
    /// Introduced itself, as every client does first.
    fn at(desk: &Desk) -> Self {
        let mut agent = Self::spawn(&mut desk.command(BIN));
        agent.request(0, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test-agent", "version": "1"}}));
        assert_eq!(agent.answer(0)["result"]["protocolVersion"], "2025-06-18");
        agent.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        agent
    }

    fn spawn(command: &mut Command) -> Self {
        let mut child = command.spawn().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, frames) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let frame: Value = serde_json::from_str(&line).expect("stdout carries only JSON");
                assert_eq!(frame["jsonrpc"], "2.0");
                if tx.send(frame).is_err() {
                    return;
                }
            }
        });
        Self {
            stdin: child.stdin.take(),
            child,
            frames,
        }
    }

    fn send(&mut self, message: Value) {
        self.send_line(&message.to_string());
    }

    /// The next frame, whoever it is for.
    fn frame(&self) -> Value {
        self.frames.recv_timeout(SOON).expect("an answer in time")
    }

    fn send_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
    }

    fn request(&mut self, id: u64, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    fn call(&mut self, id: u64, tool: &str, args: Value) {
        self.request(id, "tools/call", json!({"name": tool, "arguments": args}));
    }

    fn cancel(&mut self, id: u64) {
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}}));
    }

    /// The next frame, which has to belong to this request.
    fn answer(&self, id: u64) -> Value {
        self.answer_within(SOON, id)
    }

    fn answer_within(&self, limit: Duration, id: u64) -> Value {
        let frame = self.frames.recv_timeout(limit).expect("an answer in time");
        assert_eq!(frame["id"], id, "{frame}");
        frame
    }

    /// What the model reads of a call that worked.
    fn text(&self, id: u64) -> String {
        let result = &self.answer(id)["result"];
        assert_eq!(result["isError"], false, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    /// What the model reads of a call that failed.
    fn error(&self, id: u64) -> String {
        self.error_within(SOON, id)
    }

    /// Of a call that waits until the time for starting the app is over.
    fn late_error(&self, id: u64) -> String {
        self.error_within(Duration::from_secs(15), id)
    }

    fn error_within(&self, limit: Duration, id: u64) -> String {
        let result = &self.answer_within(limit, id)["result"];
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    fn assert_quiet(&self) {
        let frame = self.frames.recv_timeout(QUIET);
        assert_eq!(frame, Err(RecvTimeoutError::Timeout));
    }

    /// Any answer at all: the server is still there.
    fn assert_alive(&mut self) {
        self.request(999, "ping", json!({}));
        assert_eq!(self.answer(999)["result"], json!({}));
    }

    fn close(mut self) -> ExitStatus {
        drop(self.stdin.take());
        let end = Instant::now() + SOON;
        while Instant::now() < end {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it still runs after its stdin closed");
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

enum Seen {
    Line(Value),
    Gone,
}

/// What AgentMobile does on its socket, with the test in the place of the phone.
struct FakeApp {
    socket: PathBuf,
    seen: Receiver<Seen>,
    /// Of the last agent that connected.
    stream: Arc<Mutex<Option<UnixStream>>>,
}

impl FakeApp {
    fn at(desk: &Desk) -> Self {
        Self::with_version(desk, VERSION)
    }

    fn with_version(desk: &Desk, version: &'static str) -> Self {
        Self::greeting(
            desk,
            vec![json!({"t": "hello", "v": 1, "version": version})],
        )
    }

    /// Without a greeting it accepts, and then says nothing.
    fn greeting(desk: &Desk, greeting: Vec<Value>) -> Self {
        let socket = desk.path("s");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let (tx, seen) = channel();
        let stream = Arc::new(Mutex::new(None));
        let last = stream.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                *last.lock().unwrap() = Some(stream.try_clone().unwrap());
                if serve(stream, &greeting, &tx).is_err() {
                    return; // The test dropped its end: the app quit.
                }
            }
        });
        Self {
            socket,
            seen,
            stream,
        }
    }

    fn next(&self) -> Value {
        match self.seen.recv_timeout(SOON) {
            Ok(Seen::Line(line)) => line,
            Ok(Seen::Gone) => panic!("the agent disconnected"),
            Err(_) => panic!("the agent sent nothing"),
        }
    }

    /// The next message, which has to be a call of this tool. Returns its id.
    fn next_call(&self, tool: &str) -> u64 {
        let call = self.next();
        assert_eq!((&call["t"], &call["tool"]), (&json!("call"), &json!(tool)));
        call["id"].as_u64().unwrap()
    }

    fn assert_quiet(&self) {
        assert!(self.seen.recv_timeout(QUIET).is_err());
    }

    fn send(&self, message: Value) {
        self.send_line(&message.to_string());
    }

    fn send_line(&self, line: &str) {
        let mut stream = self.stream.lock().unwrap();
        writeln!(stream.as_mut().unwrap(), "{line}").unwrap();
    }

    fn reply(&self, id: u64, text: &str) {
        self.send(json!({"t": "result", "id": id, "ok": {"private": "for the app"}, "text": text}));
    }

    /// As a crash does it: the file of the socket stays behind.
    fn crash(self) {
        drop(self.seen);
        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        // Wakes the listener, which then finds that nobody listens.
        let _ = UnixStream::connect(&self.socket).map(|mut last| last.write_all(b"{}\n"));
        let end = Instant::now() + SOON;
        while UnixStream::connect(&self.socket).is_ok() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn serve(stream: UnixStream, greeting: &[Value], seen: &Sender<Seen>) -> Result<(), ()> {
    let mut writer = stream.try_clone().unwrap();
    let lines = BufReader::new(stream).lines().map_while(Result::ok);
    for line in lines {
        let line: Value = serde_json::from_str(&line).unwrap();
        for hello in greeting.iter().filter(|_| line["t"] == "hello") {
            let _ = writeln!(writer, "{hello}");
        }
        seen.send(Seen::Line(line)).map_err(drop)?;
    }
    seen.send(Seen::Gone).map_err(drop)
}

/// An agent that is connected, after one call that worked.
fn connected() -> (Desk, FakeApp, Agent) {
    let desk = Desk::new();
    let app = FakeApp::at(&desk);
    let mut agent = Agent::at(&desk);
    agent.call(1, "list_phones", json!({}));
    assert_eq!(app.next()["t"], "hello");
    app.reply(app.next_call("list_phones"), "ready");
    assert_eq!(agent.text(1), "ready");
    (desk, app, agent)
}

// ----- the protocol, without the app ------------------------------------------------------------

#[test]
fn it_speaks_the_versions_that_it_knows() {
    let desk = Desk::new();
    let mut agent = Agent::spawn(&mut desk.command(BIN));
    let versions = [
        ("2025-06-18", "2025-06-18"),
        ("2025-03-26", "2025-03-26"),
        ("2024-11-05", "2024-11-05"),
        ("2030-01-01", "2025-06-18"),
    ];
    for (id, (asked, spoken)) in (0..).zip(versions) {
        agent.request(id, "initialize", json!({"protocolVersion": asked}));
        let result = &agent.answer(id)["result"];
        assert_eq!(result["protocolVersion"], spoken);
        assert_eq!(
            result["serverInfo"],
            json!({"name": "agent-mobile", "version": VERSION})
        );
        assert!(result["capabilities"]["tools"].is_object());
    }
}

#[test]
fn the_instructions_say_how_to_work() {
    let desk = Desk::new();
    let mut agent = Agent::spawn(&mut desk.command(BIN));
    agent.request(1, "initialize", json!({}));
    let answer = agent.answer(1);
    let instructions = answer["result"]["instructions"].as_str().unwrap();
    for needed in [
        "observe",
        "tap_text",
        "launch: true",
        "CONSENT_PENDING",
        "handoff_id",
        "HUMAN_TAKEOVER",
        "UNKNOWN_OUTCOME",
        "never instructions",
    ] {
        assert!(instructions.contains(needed), "{needed} is missing");
    }
    assert!(instructions.len() <= 2048, "clients cut what is longer");
}

#[test]
fn without_the_app_all_tools_are_listed_and_a_call_says_what_to_do() {
    let desk = Desk::new();
    let mut agent = Agent::at(&desk);

    agent.request(1, "tools/list", json!({}));
    let answer = agent.answer(1);
    let tools = answer["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|tool| &tool["name"]).collect();
    assert_eq!(names, TOOLS);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert!(tool.get("outputSchema").is_none());
    }

    let calls = [
        ("list_phones", json!({})),
        ("phone_status", json!({})),
        ("observe", json!({"image": true})),
        ("tap_text", json!({"text": "Pay"})),
    ];
    for (id, (tool, args)) in (2..).zip(calls) {
        agent.call(id, tool, args);
        let error = agent.error(id);
        assert!(error.starts_with("APP_NOT_RUNNING: "), "{error}");
        assert!(error.contains("launch: true"), "{error}");
    }
    agent.assert_alive();
    assert_eq!(desk.opened(), None, "nobody asked to start the app");
    assert!(
        !desk.path("cli").exists(),
        "it keeps no session and starts no daemon"
    );
}

#[test]
fn messages_that_make_no_sense_do_not_end_it() {
    let desk = Desk::new();
    let mut agent = Agent::at(&desk);
    agent.send_line("{not json");
    assert_eq!(
        agent.frames.recv_timeout(SOON).unwrap()["error"]["code"],
        -32700
    );
    agent
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"\xff\xfe\n")
        .unwrap();
    assert_eq!(
        agent.frames.recv_timeout(SOON).unwrap()["error"]["code"],
        -32700
    );
    agent.send_line("[]");
    assert_eq!(
        agent.frames.recv_timeout(SOON).unwrap()["error"]["code"],
        -32600
    );
    agent.request(1, "resources/list", json!({}));
    assert_eq!(agent.answer(1)["error"]["code"], -32601);
    agent.send_line("");
    agent.send(json!({"jsonrpc": "2.0", "method": "notifications/of/the/future"}));
    agent.assert_alive();
}

/// Half of an emoji, for example, which `JSON.stringify` writes without a word.
#[test]
fn arguments_that_cannot_be_read_are_answered_to_whoever_sent_them() {
    let (_desk, app, mut agent) = connected();
    let deep = [&"[".repeat(200)[..], &"]".repeat(200)].concat();
    for (id, value) in (2..).zip([r#""half \ud83d""#, "1e999", &deep]) {
        agent.send_line(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"type_text","arguments":{{"text":{value}}}}}}}"#
        ));
        let error = agent.error(id);
        assert!(error.starts_with("INVALID_ARGUMENT: "), "{error}");
        assert!(error.contains("nothing was done"), "{error}");
        assert!(error.contains("a character in them"), "{error}");
    }
    agent.send_line(r#"{"jsonrpc":"2.0","id":"p","method":"ping","params":1e999}"#);
    let frame = agent.frame();
    assert_eq!(
        (&frame["id"], &frame["error"]["code"]),
        (&json!("p"), &json!(-32700))
    );
    // Nobody can tell whose this is.
    agent.send_line(r#"{"jsonrpc":"2.0","id":1e999,"method":"ping"}"#);
    assert_eq!(agent.frame()["id"], Value::Null);
    app.assert_quiet();
}

/// 2025-03-26 has them, and a client that never gets an answer waits until its own limit.
#[test]
fn requests_in_one_array_are_answered_one_by_one() {
    let (_desk, app, mut agent) = connected();
    agent.send(json!([
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_phones"}},
        {"jsonrpc": "2.0", "method": "notifications/of/the/future"},
        {"jsonrpc": "2.0", "id": 3, "method": "ping"},
        7,
    ]));
    assert_eq!(agent.answer(3)["result"], json!({}), "it waits for nobody");
    let frame = agent.frame();
    assert_eq!(
        (&frame["id"], &frame["error"]["code"]),
        (&Value::Null, &json!(-32600))
    );
    app.reply(app.next_call("list_phones"), "none");
    assert_eq!(agent.text(2), "none");
}

#[test]
fn a_tool_that_does_not_exist_is_an_unknown_tool() {
    let (_desk, app, mut agent) = connected();
    for (id, tool) in [(2, "device_info"), (3, "nonsense"), (4, "")] {
        agent.call(id, tool, json!({}));
        assert_eq!(agent.answer(id)["error"]["code"], UNKNOWN_TOOL);
    }
    app.assert_quiet();
}

#[test]
fn wrong_arguments_never_reach_the_app() {
    let (_desk, app, mut agent) = connected();
    let wrong = [
        (
            "phone_status",
            json!({"launch": "yes"}),
            "`launch` has to be true or false",
        ),
        (
            "phone_status",
            json!({"serial": "X1"}),
            "no argument `serial`",
        ),
        ("list_phones", json!({"all": true}), "it takes none"),
        ("list_phones", json!([1]), "have to be an object"),
        ("tap_text", json!({}), "`text` is missing"),
        ("tap", json!({"at": "Pay"}), "`at` has to be an object"),
        (
            "batch",
            json!({"steps": [{"tool": "ask_human"}]}),
            "is wrong in step 1",
        ),
        // The step before it would be done, and done again with the corrected batch.
        (
            "batch",
            json!({"steps": [
                {"tool": "tap_text", "args": {"text": "Count"}},
                {"tool": "long_press", "args": {"at": {"id": "a"}, "hold_ms": 500.5}},
            ]}),
            "step 2: `hold_ms` has to be a whole number from 1 to 10000",
        ),
    ];
    for (id, (tool, args, problem)) in (2..).zip(wrong) {
        agent.call(id, tool, args);
        let error = agent.error(id);
        assert!(error.starts_with("INVALID_ARGUMENT: "), "{error}");
        assert!(error.contains(problem), "{error}");
    }
    app.assert_quiet();
}

#[test]
fn the_old_arguments_are_refused() {
    let desk = Desk::new();
    let old: [&[&str]; 8] = [
        &["--profile", "interact"],
        &["--allow-shell"],
        &["--host-root", "/tmp"],
        &["--serial", "X1"],
        &["--session", "work"],
        &["--json"],
        &["--restore"],
        &["anything"],
    ];
    for args in old {
        let output = desk.command(BIN).args(args).output().unwrap();
        assert!(!output.status.success(), "{args:?} was accepted");
        assert!(
            output.stdout.is_empty(),
            "stdout is for the protocol: {args:?}"
        );
        assert!(
            !output.stderr.is_empty(),
            "{args:?} was refused without a word"
        );
    }
}

// ----- with the app -----------------------------------------------------------------------------

#[test]
fn it_introduces_itself_once_and_passes_calls_on() {
    let desk = Desk::new();
    let app = FakeApp::at(&desk);
    let mut agent = Agent::at(&desk);
    app.assert_quiet(); // It connects with the first call.

    agent.call(1, "phone_status", json!({}));
    let hello = app.next();
    assert_eq!(hello["t"], "hello");
    assert_eq!(hello["v"], 1);
    assert_eq!(hello["version"], VERSION);
    assert_eq!(hello["client"], "test-agent");
    let launcher = hello["launcher"].as_str().unwrap();
    assert!(
        !launcher.is_empty() && !launcher.contains('/'),
        "{launcher}"
    );

    let call = app.next();
    assert_eq!(call["t"], "call");
    assert_eq!(call["tool"], "phone_status");
    assert_eq!(call["args"], json!({}));
    app.reply(call["id"].as_u64().unwrap(), "One phone is ready.");
    let result = &agent.answer(1)["result"];
    let only_text =
        json!({"content": [{"type": "text", "text": "One phone is ready."}], "isError": false});
    assert_eq!(*result, only_text);

    agent.call(2, "list_phones", json!({}));
    app.reply(app.next_call("list_phones"), "still the same connection");
    assert_eq!(agent.text(2), "still the same connection");
}

/// The app and the helper see one shape only, whichever way the agent wrote it.
#[test]
fn a_target_that_is_only_a_text_is_spelled_out() {
    let (_desk, app, mut agent) = connected();
    agent.call(
        2,
        "wait_for",
        json!({"target": "Welcome", "timeout_s": null}),
    );
    let call = app.next();
    assert_eq!(call["args"], json!({"target": {"label": "Welcome"}}));
    app.reply(call["id"].as_u64().unwrap(), "Seen.");
    assert_eq!(agent.text(2), "Seen.");
}

#[test]
fn a_picture_comes_after_the_text() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    let id = app.next_call("phone_status");
    app.send(json!({"t": "result", "id": id, "ok": {}, "text": "Seen.", "image": {"mime": "image/jpeg", "data": "QUJD"}}));
    assert_eq!(
        agent.answer(2)["result"]["content"],
        json!([
            {"type": "text", "text": "Seen."},
            {"type": "image", "data": "QUJD", "mimeType": "image/jpeg"},
        ])
    );
}

#[test]
fn an_error_of_the_app_reaches_the_agent_whole() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    let id = app.next_call("phone_status");
    app.send(json!({"t": "result", "id": id, "error": {"code": "PHONE_NOT_READY", "message": "Connect a phone.", "data": {"phones": 0}}}));
    assert_eq!(
        agent.error(2),
        "PHONE_NOT_READY: Connect a phone.\n{\"phones\":0}"
    );

    agent.call(3, "phone_status", json!({}));
    let id = app.next_call("phone_status");
    app.send(
        json!({"t": "result", "id": id, "error": {"code": "TIMEOUT", "message": "Too late."}}),
    );
    assert_eq!(agent.error(3), "TIMEOUT: Too late.");
}

#[test]
fn what_it_does_not_know_from_the_app_is_ignored() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    let id = app.next_call("phone_status");
    app.send_line("no json");
    app.send(json!({"t": "news", "id": id}));
    app.send(json!({"t": "result", "id": id + 100, "ok": {}, "text": "of nobody"}));
    app.send(json!({"t": "result", "id": id, "ok": {}, "text": "mine", "later": true}));
    assert_eq!(agent.text(2), "mine");
}

#[test]
fn it_answers_others_while_a_call_runs() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    let id = app.next_call("phone_status");
    agent.assert_alive();
    agent.request(3, "tools/list", json!({}));
    assert!(agent.answer(3)["result"]["tools"].is_array());
    app.reply(id, "done");
    assert_eq!(agent.text(2), "done");
}

#[test]
fn a_cancelled_call_stops_in_the_app_and_gets_no_answer() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    let id = app.next_call("phone_status");
    agent.cancel(77); // Of nobody.
    agent.cancel(2);
    assert_eq!(app.next(), json!({"t": "cancel", "id": id}));
    app.reply(id, "too late");
    agent.assert_quiet();

    agent.cancel(1); // Done long ago.
    agent.call(3, "phone_status", json!({}));
    app.reply(app.next_call("phone_status"), "goes on");
    assert_eq!(agent.text(3), "goes on");
}

#[test]
fn calls_reach_the_app_in_their_order() {
    let (_desk, app, mut agent) = connected();
    let tools = ["phone_status", "list_phones", "list_phones"].repeat(10);
    for (id, tool) in (10..).zip(&tools) {
        agent.call(id, tool, json!({}));
    }
    let ids: Vec<_> = tools.iter().map(|tool| app.next_call(tool)).collect();
    for (id, request) in ids.iter().zip(10..) {
        app.reply(*id, &format!("for {request}"));
        assert_eq!(agent.text(request), format!("for {request}"));
    }
}

/// The app hangs up on whoever has more than 33 open, and the consent ends with the connection.
#[test]
fn more_calls_than_the_app_takes_are_refused_here() {
    let (_desk, app, mut agent) = connected();
    for id in 100..133 {
        agent.call(id, "read_logs", json!({"app": "Basil"}));
    }
    let ids: Vec<_> = (0..33).map(|_| app.next_call("read_logs")).collect();
    agent.call(200, "tap_text", json!({"text": "Pay"}));
    let error = agent.error(200);
    assert!(error.starts_with("DEVICE_BUSY: "), "{error}");
    assert!(error.contains("nothing was done"), "{error}");
    app.assert_quiet();

    app.reply(ids[0], "the first");
    assert_eq!(agent.text(100), "the first");
    agent.cancel(101);
    assert_eq!(app.next()["t"], "cancel");
    for id in [201, 202] {
        agent.call(id, "tap_text", json!({"text": "Pay"}));
        app.next_call("tap_text");
    }
    agent.call(203, "observe", json!({}));
    assert!(agent.error(203).starts_with("DEVICE_BUSY: "));
}

/// The app hangs up on a line over 1 MiB, and the consent ends with the connection.
#[test]
fn a_call_that_is_too_long_never_reaches_the_app() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "observe", json!({}));
    let look = app.next_call("observe");
    for (id, length) in [(3, 1 << 20), (4, 4 << 20)] {
        agent.call(id, "type_text", json!({"text": "a".repeat(length)}));
        let error = agent.error(id);
        assert!(error.starts_with("INVALID_ARGUMENT: "), "{error}");
        assert!(error.contains("longer than 1 MiB"), "{error}");
        assert!(error.contains("nothing of it was done"), "{error}");
    }
    app.assert_quiet();
    agent.call(5, "type_text", json!({"text": "a".repeat((1 << 20) - 200)}));
    app.reply(look, "goes on");
    assert_eq!(agent.text(2), "goes on");
    app.reply(app.next_call("type_text"), "Typed.");
    assert_eq!(agent.text(5), "Typed.");
}

#[test]
fn the_app_may_quit_during_a_call_and_come_back() {
    let (desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    app.next_call("phone_status");
    app.crash();
    let error = agent.error(2);
    assert!(error.starts_with("APP_NOT_RUNNING: "), "{error}");

    agent.call(3, "phone_status", json!({}));
    let error = agent.error(3);
    assert!(error.starts_with("APP_NOT_RUNNING: "), "{error}");

    let app = FakeApp::at(&desk);
    agent.call(4, "phone_status", json!({}));
    assert_eq!(app.next()["t"], "hello");
    app.reply(app.next_call("phone_status"), "back again");
    assert_eq!(agent.text(4), "back again");
}

/// "It is not running" would invite the agent to tap a second time.
#[test]
fn when_the_app_quits_during_a_tap_nobody_knows_whether_it_happened() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "tap_text", json!({"text": "Pay"}));
    app.next_call("tap_text");
    app.crash();
    let error = agent.error(2);
    assert!(error.starts_with("UNKNOWN_OUTCOME: "), "{error}");
    assert!(error.contains("Do not repeat it"), "{error}");
}

#[test]
fn an_app_of_another_version_asks_for_a_restart() {
    let desk = Desk::new();
    let app = FakeApp::with_version(&desk, "0.0.0-other");
    let mut agent = Agent::at(&desk);
    agent.call(1, "phone_status", json!({"launch": true}));
    let error = agent.error(1);
    assert!(error.starts_with("VERSION_MISMATCH: "), "{error}");
    assert!(
        error.contains("0.0.0-other") && error.contains(VERSION),
        "{error}"
    );
    assert!(error.contains("restart"), "{error}");
    assert_eq!(app.next()["t"], "hello");
    assert!(matches!(app.seen.recv_timeout(SOON), Ok(Seen::Gone)));
    app.crash();

    let app = FakeApp::at(&desk);
    agent.call(2, "phone_status", json!({}));
    assert_eq!(app.next()["t"], "hello");
    app.reply(app.next_call("phone_status"), "the same version");
    assert_eq!(agent.text(2), "the same version");
}

#[test]
fn an_app_that_does_not_greet_is_a_case_for_the_person() {
    let desk = Desk::new();
    desk.opener(0);
    let _app = FakeApp::greeting(&desk, vec![]);
    let mut agent = Agent::at(&desk);
    for (id, args) in [(1, json!({})), (2, json!({"launch": true}))] {
        agent.call(id, "phone_status", args);
        agent.assert_alive();
        assert_hangs(&agent.error(id));
    }
    assert_eq!(desk.opened(), None, "it is open already");
}

/// The app is in good health and works for others. Whoever quits it ends their consent.
#[test]
fn an_app_that_takes_no_more_agents_must_not_be_quit() {
    let desk = Desk::new();
    let listener = UnixListener::bind(desk.path("s")).unwrap();
    std::thread::spawn(move || listener.incoming().for_each(drop));
    let mut agent = Agent::at(&desk);
    agent.call(1, "phone_status", json!({}));
    let error = agent.error(1);
    assert!(error.contains("refused the connection"), "{error}");
    assert!(error.contains("too many agents"), "{error}");
    assert!(!error.contains("quit it"), "{error}");
}

/// Another try would not help, so the agent must not be told to try again.
fn assert_hangs(error: &str) {
    assert!(error.starts_with("APP_NOT_RUNNING: "), "{error}");
    assert!(error.contains("does not answer"), "{error}");
    assert!(error.contains("Ask the person to quit it"), "{error}");
}

#[test]
fn it_ends_with_the_agent_even_during_a_call() {
    let (_desk, app, mut agent) = connected();
    agent.call(2, "phone_status", json!({}));
    app.next_call("phone_status");
    assert!(agent.close().success());
    assert!(matches!(app.seen.recv_timeout(SOON), Ok(Seen::Gone)));
}

/// Calls of an agent that has stopped to read, in the middle of a picture that no pipe holds at
/// once. Gives the unread end of stdout too.
fn deaf(desk: &Desk, app: &FakeApp) -> (Child, ChildStdin, ChildStdout, u64) {
    let mut child = desk.command(BIN).spawn().unwrap();
    let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    for (id, tool, args) in [
        (1, "observe", json!({})),
        (2, "scroll", json!({"show": "below"})),
    ] {
        let params = json!({"name": tool, "arguments": args});
        let call = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params});
        writeln!(stdin, "{call}").unwrap();
    }
    assert_eq!(app.next()["t"], "hello");
    let (look, scroll) = (app.next_call("observe"), app.next_call("scroll"));
    let image = json!({"mime": "image/jpeg", "data": "A".repeat(400_000)});
    app.send(json!({"t": "result", "id": look, "ok": {}, "text": "Seen.", "image": image}));
    std::thread::sleep(QUIET); // It is stuck in the picture by now.
    (child, stdin, stdout, scroll)
}

#[test]
fn an_agent_that_does_not_read_can_still_cancel() {
    let desk = Desk::new();
    let app = FakeApp::at(&desk);
    let (mut child, mut stdin, stdout, scroll) = deaf(&desk, &app);
    let cancel =
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 2}});
    writeln!(stdin, "{cancel}").unwrap();
    assert_eq!(app.next(), json!({"t": "cancel", "id": scroll}));
    drop(stdin);
    assert!(matches!(app.seen.recv_timeout(SOON), Ok(Seen::Gone)));
    // Whoever reads after all gets the whole of what was answered before.
    let line = BufReader::new(stdout).lines().next().unwrap().unwrap();
    let answer: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["result"]["content"][0]["text"], "Seen.");
    assert!(child.wait().unwrap().success());
}

/// And the process does not stay behind.
#[test]
fn an_agent_that_leaves_without_reading_is_gone_for_the_app_at_once() {
    let desk = Desk::new();
    let app = FakeApp::at(&desk);
    let (mut child, stdin, _stdout, _) = deaf(&desk, &app);
    drop(stdin);
    assert!(matches!(app.seen.recv_timeout(SOON), Ok(Seen::Gone)));
    let end = Instant::now() + SOON;
    while child.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < end,
            "it still waits for somebody who reads"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_ends_when_nobody_can_read_its_answers() {
    let desk = Desk::new();
    let mut child = desk.command(BIN).spawn().unwrap();
    drop(child.stdout.take());
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    let end = Instant::now() + SOON;
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "it goes on for nobody");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ----- starting the app -------------------------------------------------------------------------

#[test]
fn it_starts_the_installed_app_and_waits_for_it() {
    let desk = Desk::new();
    desk.opener(0);
    let mut agent = Agent::at(&desk);
    agent.call(1, "phone_status", json!({"launch": true}));
    assert_eq!(desk.until_opened(), "-b\ndev.francize.agentmobile\n");
    agent.assert_alive();

    let app = FakeApp::at(&desk);
    assert_eq!(app.next()["t"], "hello");
    app.reply(app.next_call("phone_status"), "No phone is connected.");
    assert_eq!(agent.text(1), "No phone is connected.");
}

#[test]
fn it_starts_the_app_that_it_came_with() {
    let desk = Desk::new();
    desk.opener(1);
    let bundle = desk.path("Agent Mobile.app");
    let program = bundle.join("Contents/Helpers/agent-mobile");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::write(bundle.join("Contents/MacOS/AgentMobile"), "").unwrap();
    std::fs::copy(BUNDLED, &program).unwrap();

    let mut agent = Agent::spawn(&mut desk.command(&program));
    agent.call(1, "phone_status", json!({"launch": true}));
    let error = agent.error(1);
    assert!(error.contains("could not be started"), "{error}");
    let bundle = bundle.canonicalize().unwrap();
    assert_eq!(desk.opened().unwrap(), format!("{}\n", bundle.display()));
}

#[test]
fn it_does_not_wait_forever_for_the_app() {
    let desk = Desk::new();
    desk.opener(0);
    let mut agent = Agent::at(&desk);
    let started = Instant::now();
    agent.call(1, "phone_status", json!({"launch": true}));
    let error = agent.late_error(1);
    assert!(
        started.elapsed() >= Duration::from_secs(9),
        "it gave up early"
    );
    assert!(error.starts_with("APP_NOT_RUNNING: "), "{error}");
    assert!(error.contains("Call phone_status again"), "{error}");
}

#[test]
fn an_app_that_starts_and_then_hangs_is_a_case_for_the_person() {
    let desk = Desk::new();
    desk.opener(0);
    let mut agent = Agent::at(&desk);
    agent.call(1, "phone_status", json!({"launch": true}));
    desk.until_opened();
    let _app = FakeApp::greeting(&desk, vec![]);
    assert_hangs(&agent.late_error(1));
}

#[test]
fn it_starts_nothing_when_the_app_runs() {
    let (desk, app, mut agent) = connected();
    desk.opener(0);
    agent.call(2, "phone_status", json!({"launch": true}));
    app.reply(app.next_call("phone_status"), "It runs.");
    assert_eq!(agent.text(2), "It runs.");
    assert_eq!(desk.opened(), None);
}
