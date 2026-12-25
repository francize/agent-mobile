//! `agent-mobile mcp` over real stdio with the fake device: stdout must carry
//! only JSON-RPC frames, the daemon must be auto-started, and a second server
//! on the same serial must be refused.

use assert_cmd::Command;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command as StdCommand, Stdio};

fn home() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn mcp_command(home: &std::path::Path, extra: &[&str]) -> StdCommand {
    let bin = assert_cmd::cargo::cargo_bin("agent-mobile");
    let mut cmd = StdCommand::new(bin);
    cmd.env("AGENT_MOBILE_FAKE_DEVICE", "1")
        .env("AGENT_MOBILE_HOME", home)
        .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "60000")
        .env("HOME", home)
        .arg("mcp")
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn close_daemon(home: &std::path::Path, session: &str) {
    let mut cmd = Command::cargo_bin("agent-mobile").expect("binary");
    cmd.env("AGENT_MOBILE_FAKE_DEVICE", "1")
        .env("AGENT_MOBILE_HOME", home)
        .env("HOME", home)
        .args(["--session", session, "close"]);
    let _ = cmd.output();
}

#[test]
fn stdio_server_answers_initialize_list_and_call_with_clean_stdout() {
    let home = home();
    let mut child = mcp_command(home.path(), &["--profile", "interact"])
        .spawn()
        .expect("spawn mcp");
    let mut stdin = child.stdin.take().unwrap();
    let frames = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"snapshot","arguments":{"interactive_only":true}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"tap","arguments":{"target":{"locator":{"text":"Submit"}}}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"shell","arguments":{"command":"id"}}}"#,
    ];
    for frame in frames {
        writeln!(stdin, "{frame}").unwrap();
    }
    stdin.flush().unwrap();
    drop(stdin);

    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut responses: Vec<Value> = Vec::new();
    for line in stdout.lines() {
        let line = line.unwrap();
        let value: Value = serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("non-JSON line on stdout: {line:?} ({error})"));
        responses.push(value);
    }
    let status = child.wait().unwrap();
    assert!(status.success(), "mcp exited with {status}");
    assert_eq!(responses.len(), 5, "{responses:?}");
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-06-18");
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "tap"));
    assert!(!tools.iter().any(|tool| tool["name"] == "shell"));
    let snapshot = &responses[2]["result"]["structuredContent"];
    assert!(snapshot["observation_id"].is_string());
    assert_eq!(snapshot["node_count"], 3);
    assert_eq!(
        responses[3]["result"]["structuredContent"]["status"],
        "confirmed"
    );
    assert_eq!(responses[4]["result"]["isError"], true);
    assert_eq!(
        responses[4]["result"]["structuredContent"]["code"],
        "POLICY_DENIED"
    );

    close_daemon(home.path(), "mcp-fake-device-001");
}

#[test]
fn second_server_on_same_device_is_refused_with_device_busy() {
    let home = home();
    let mut first = mcp_command(home.path(), &[]).spawn().expect("spawn first");
    let mut first_stdin = first.stdin.take().unwrap();
    writeln!(first_stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    first_stdin.flush().unwrap();
    // Wait for the first server to answer, proving it holds the lease.
    let mut first_stdout = BufReader::new(first.stdout.take().unwrap());
    let mut line = String::new();
    first_stdout.read_line(&mut line).unwrap();
    assert!(line.contains("\"result\""), "{line}");

    let second = mcp_command(home.path(), &[])
        .spawn()
        .expect("spawn second")
        .wait_with_output()
        .unwrap();
    assert!(!second.status.success());
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(stderr.contains("DEVICE_BUSY"), "{stderr}");

    drop(first_stdin);
    let status = first.wait().unwrap();
    assert!(status.success());
    close_daemon(home.path(), "mcp-fake-device-001");
}

#[test]
fn unknown_profile_is_rejected_before_binding() {
    let home = home();
    let output = mcp_command(home.path(), &["--profile", "root"])
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown profile"));
}
