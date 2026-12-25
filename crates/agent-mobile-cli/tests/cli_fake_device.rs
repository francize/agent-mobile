//! Integration tests: real CLI binary + FakeDevice via client-daemon.

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::io::{BufRead, Read, Write};
use std::time::{Duration, Instant};

/// Ends the daemons of a test, however it came out. They would run on until their idle time.
struct Home(tempfile::TempDir);

impl Drop for Home {
    fn drop(&mut self) {
        let sessions = std::fs::read_dir(self.0.path().join("daemons"));
        for session in sessions.into_iter().flatten().flatten() {
            if session.path().join("daemon.port").exists() {
                let _ = base_cmd(self.0.path())
                    .arg("--session")
                    .arg(session.file_name())
                    .arg("close")
                    .output();
            }
        }
    }
}

fn with_home() -> (Home, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    (Home(dir), path)
}

fn base_cmd(home: &std::path::Path) -> Command {
    let mut c = Command::cargo_bin("agent-mobile").expect("binary");
    c.env("AGENT_MOBILE_FAKE_DEVICE", "1");
    c.env("AGENT_MOBILE_HOME", home);
    // Parallel all-target runs can leave a multi-command test descheduled for
    // more than 15 seconds. Keep its session alive while the test is active;
    // the dedicated idle-timeout test overrides this with a short deadline.
    c.env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "60000");
    c
}

fn parse_json(stdout: &[u8]) -> Value {
    serde_json::from_slice(stdout).unwrap_or_else(|e| {
        panic!(
            "json parse failed: {e}; stdout={}",
            String::from_utf8_lossy(stdout)
        )
    })
}

fn daemon_port_file(home: &std::path::Path, session: &str) -> std::path::PathBuf {
    home.join("daemons").join(session).join("daemon.port")
}

fn daemon_port(home: &std::path::Path, session: &str) -> u16 {
    std::fs::read_to_string(daemon_port_file(home, session))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn wait_for_daemon(home: &std::path::Path, session: &str) -> u16 {
    let port_file = daemon_port_file(home, session);
    for _ in 0..100 {
        if port_file.exists() {
            return daemon_port(home, session);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("sidecar did not publish {port_file:?}");
}

fn wait_for_child_exit(
    child: &mut std::process::Child,
    timeout: Duration,
) -> std::process::ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("poll sidecar") {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("sidecar did not exit");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn close_session(home: &std::path::Path, session: &str) {
    let _ = base_cmd(home)
        .args(["--session", session, "close", "--json"])
        .assert()
        .success();
}

fn run_json(home: &std::path::Path, session: &str, args: &[&str]) -> Value {
    let mut command = base_cmd(home);
    command.args(["--session", session]);
    command.args(args);
    command.arg("--json");
    let assert = command.assert().success();
    let value = parse_json(&assert.get_output().stdout);
    assert_eq!(value["success"], true, "args={args:?}: {value}");
    value
}

#[test]
fn help_lists_verbs() {
    let mut c = Command::cargo_bin("agent-mobile").unwrap();
    c.arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("tap"))
        .stdout(predicate::str::contains("snapshot"))
        .stdout(predicate::str::contains("batch"))
        .stdout(predicate::str::contains("serve"))
        .stdout(predicate::str::contains("mcp"))
        .stdout(predicate::str::contains("skills").not())
        .stdout(predicate::str::contains("doctor"))
        .stdout(predicate::str::contains("close"));
}

#[test]
fn devices_json_envelope() {
    let (_dir, home) = with_home();
    let assert = base_cmd(&home)
        .args(["devices", "--json"])
        .assert()
        .success();
    let v = parse_json(&assert.get_output().stdout);
    assert_eq!(v["success"], true);
    assert!(!v["data"]["devices"].as_array().unwrap().is_empty());
}

#[test]
fn snapshot_has_e_refs() {
    let (_dir, home) = with_home();
    let assert = base_cmd(&home)
        .args(["snapshot", "--json"])
        .assert()
        .success();
    let v = parse_json(&assert.get_output().stdout);
    assert_eq!(v["success"], true);
    let snap = v["data"]["snapshot"].as_str().unwrap();
    assert!(
        snap.contains("@e"),
        "snapshot should contain @e refs: {snap}"
    );
    assert!(v["data"]["refs"].as_object().unwrap().contains_key("e1"));
}

#[test]
fn tap_and_batch_json() {
    let (_dir, home) = with_home();
    base_cmd(&home)
        .args(["snapshot", "--json"])
        .assert()
        .success();
    let assert = base_cmd(&home)
        .args(["tap", "@e2", "--json"])
        .assert()
        .success();
    let v = parse_json(&assert.get_output().stdout);
    assert_eq!(v["success"], true);
    assert_eq!(v["data"]["tapped"], true);

    let assert = base_cmd(&home)
        .args(["batch", "--stdin-json", "--json"])
        .write_stdin(r#"[["snapshot"],["tap","@e2"],["is","visible","@e2"]]"#)
        .assert()
        .success();
    let v = parse_json(&assert.get_output().stdout);
    assert_eq!(v["success"], true);
    assert!(v["data"]["count"].as_u64().unwrap() >= 3);
    close_session(&home, "default");
}

#[test]
fn session_and_doctor() {
    let (_dir, home) = with_home();
    let assert = base_cmd(&home)
        .args(["--session", "work", "session", "info", "--json"])
        .assert()
        .success();
    let v = parse_json(&assert.get_output().stdout);
    assert_eq!(v["success"], true);
    assert_eq!(v["data"]["session"]["name"], "work");

    let assert = base_cmd(&home)
        .args(["doctor", "--json"])
        .assert()
        .success();
    let v = parse_json(&assert.get_output().stdout);
    assert_eq!(v["success"], true);
    assert_eq!(v["data"]["fake_device_mode"], true);
}

#[test]
fn consistent_snapshot_twice() {
    let (_dir, home) = with_home();
    for _ in 0..2 {
        let assert = base_cmd(&home)
            .args(["snapshot", "--json"])
            .assert()
            .success();
        let v = parse_json(&assert.get_output().stdout);
        assert_eq!(v["success"], true);
        assert!(v["data"]["refs"].as_object().unwrap().contains_key("e2"));
    }
}

/// Client-daemon: two CLI processes share one daemon device (command_count grows).
#[test]
fn client_daemon_shares_connection() {
    let (_dir, home) = with_home();
    // First command auto-starts daemon
    base_cmd(&home)
        .args(["snapshot", "--json"])
        .assert()
        .success();
    let port_file = daemon_port_file(&home, "default");
    assert!(
        port_file.exists(),
        "daemon.port should exist after CLI auto-start"
    );
    let port1: u16 = std::fs::read_to_string(&port_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_ne!(port1, 0, "bound port must not be 0");

    // Second process reuses same daemon (same AGENT_MOBILE_HOME port file)
    base_cmd(&home)
        .args(["tap", "@e2", "--json"])
        .assert()
        .success();
    let port2: u16 = std::fs::read_to_string(&port_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(port1, port2, "daemon should be reused across CLI processes");

    let status = std::process::Command::new("curl")
        .args(["-sS", &format!("http://127.0.0.1:{port2}/status")])
        .output()
        .expect("curl status");
    assert!(status.status.success(), "status http failed");
    let st: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(st["ok"], true);
    assert_eq!(
        st["port"].as_u64().unwrap() as u16,
        port2,
        "status.port must match actual bind port (not 0)"
    );
    let count = st["command_count"].as_u64().unwrap();
    assert!(
        count >= 2,
        "shared daemon command_count should be >= 2 after two taps, got {count}"
    );
    close_session(&home, "default");
}

/// Whoever runs a command reads its output to the end, and may have given it more open files than
/// it asked for: between two threads that start a process each, a pipe of one ends up with the
/// other. The daemon outlives the command, so it must not keep any of them open.
#[cfg(target_os = "macos")]
#[test]
fn the_daemon_keeps_no_file_of_whoever_started_it() {
    let (_dir, home) = with_home();
    let started = Instant::now();
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", r#"exec "$0" snapshot --json 9>&1"#])
        .arg(Command::cargo_bin("agent-mobile").unwrap().get_program())
        .env("AGENT_MOBILE_FAKE_DEVICE", "1")
        .env("AGENT_MOBILE_HOME", &home)
        .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "15000")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the output ended only with the daemon"
    );
    assert!(daemon_port_file(&home, "default").exists());
    close_session(&home, "default");
}

/// Whoever started `serve` may be gone, or close the pipe that it logs to.
fn serve_without_a_reader(home: &std::path::Path, idle_ms: &str) -> std::process::Child {
    let program = Command::cargo_bin("agent-mobile").unwrap();
    let mut child = std::process::Command::new(program.get_program())
        .env("AGENT_MOBILE_FAKE_DEVICE", "1")
        .env("AGENT_MOBILE_HOME", home)
        .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", idle_ms)
        .args(["serve", "--port", "0", "--owner-stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let log = child.stderr.take().unwrap();
    let started = std::io::BufReader::new(log).lines().next();
    assert!(started.unwrap().unwrap().contains("listening"));
    child
}

#[test]
fn a_daemon_whose_log_nobody_reads_still_ends_when_idle() {
    let (_dir, home) = with_home();
    let mut child = serve_without_a_reader(&home, "1000");
    let _owner = child.stdin.take();
    let status = wait_for_child_exit(&mut child, Duration::from_secs(8));
    assert!(status.success(), "{status}");
    assert!(!daemon_port_file(&home, "default").exists());
}

#[test]
fn a_daemon_whose_log_nobody_reads_still_ends_with_its_owner() {
    let (_dir, home) = with_home();
    let mut child = serve_without_a_reader(&home, "0");
    drop(child.stdin.take());
    let status = wait_for_child_exit(&mut child, Duration::from_secs(8));
    assert!(status.success(), "{status}");
    assert!(!daemon_port_file(&home, "default").exists());
}

/// Idle timeout shuts down the daemon.
#[test]
fn idle_timeout_shuts_down_daemon() {
    let (_dir, home) = with_home();
    let mut c = Command::cargo_bin("agent-mobile").unwrap();
    c.env("AGENT_MOBILE_FAKE_DEVICE", "1");
    c.env("AGENT_MOBILE_HOME", &home);
    c.env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "400");
    c.args(["devices", "--json"]).assert().success();

    let port_file = daemon_port_file(&home, "default");
    assert!(port_file.exists());
    // Wait past idle timeout + watchdog
    std::thread::sleep(Duration::from_millis(1200));
    // Port file cleared or status fails
    let still_alive = if port_file.exists() {
        let port: u16 = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        if port == 0 {
            false
        } else {
            std::process::Command::new("curl")
                .args([
                    "-sS",
                    "--max-time",
                    "1",
                    &format!("http://127.0.0.1:{port}/status"),
                ])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
    } else {
        false
    };
    assert!(
        !still_alive,
        "daemon should stop after AGENT_MOBILE_IDLE_TIMEOUT_MS"
    );
}

#[test]
fn sessions_have_isolated_daemons_and_close_independently() {
    let (_dir, home) = with_home();

    for session in ["alpha", "beta"] {
        base_cmd(&home)
            .args(["--session", session, "snapshot", "--json"])
            .assert()
            .success();
    }

    let alpha_port = daemon_port(&home, "alpha");
    let beta_port = daemon_port(&home, "beta");
    assert_ne!(alpha_port, beta_port, "sessions must not share a daemon");

    for (session, port) in [("alpha", alpha_port), ("beta", beta_port)] {
        let status = std::process::Command::new("curl")
            .args(["-sS", &format!("http://127.0.0.1:{port}/status")])
            .output()
            .unwrap();
        assert!(status.status.success());
        let value: Value = serde_json::from_slice(&status.stdout).unwrap();
        assert_eq!(value["session"], session);
    }

    close_session(&home, "alpha");
    std::thread::sleep(Duration::from_millis(250));
    assert!(!daemon_port_file(&home, "alpha").exists());
    let beta_status = std::process::Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "1",
            &format!("http://127.0.0.1:{beta_port}/status"),
        ])
        .output()
        .unwrap();
    assert!(
        beta_status.status.success(),
        "closing alpha must not stop beta"
    );
    close_session(&home, "beta");
}

#[test]
fn batch_preserves_quoted_arguments_and_bails_on_invalid_coordinates() {
    let (_dir, home) = with_home();

    let assert = base_cmd(&home)
        .args(["batch", "send_text 'hello world'", "snapshot", "--json"])
        .assert()
        .success();
    let value = parse_json(&assert.get_output().stdout);
    assert_eq!(value["data"]["results"][0]["data"]["text"], "hello world");

    let assert = base_cmd(&home)
        .args(["batch", "shell printf '%s\\n' 'hello world'", "--json"])
        .assert()
        .success();
    let value = parse_json(&assert.get_output().stdout);
    assert_eq!(
        value["data"]["results"][0]["data"]["output"],
        "fake-shell-ok: printf '%s\\n' 'hello world'"
    );

    let assert = base_cmd(&home)
        .args(["batch", "--bail", "--json"])
        .write_stdin(r#"[["swipe","not-a-number","0","10","20"],["snapshot"]]"#)
        .assert()
        .failure();
    let value = parse_json(&assert.get_output().stdout);
    assert_eq!(value["success"], false);
    assert_eq!(value["data"]["count"], 1);
    assert!(value["data"]["results"][0]["error"]
        .as_str()
        .unwrap()
        .contains("not-a-number"));
    close_session(&home, "default");
}

#[test]
fn batch_snapshot_is_the_state_save_baseline() {
    let (_dir, home) = with_home();
    let session = "batch-state";
    run_json(&home, session, &["batch", "snapshot"]);
    run_json(&home, session, &["state", "save", "after-batch"]);
    let loaded = run_json(&home, session, &["state", "load", "after-batch"]);
    assert!(
        loaded["data"]["value"]["refs"]["e2"].is_object(),
        "{loaded}"
    );
    assert!(loaded["data"]["value"]["snapshot"]
        .as_str()
        .unwrap_or_default()
        .contains("@e2"));
    close_session(&home, session);
}

#[test]
fn browser_websockets_reject_non_loopback_origins() {
    let (_dir, home) = with_home();
    let session = "origin-guard";
    run_json(&home, session, &["snapshot"]);
    let port = daemon_port(&home, session);
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let request = format!(
        "GET /ws/control HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: https://evil.example\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut bytes = [0_u8; 4096];
    let read = stream.read(&mut bytes).unwrap();
    let response = String::from_utf8_lossy(&bytes[..read]);
    assert!(response.starts_with("HTTP/1.1 403"), "{response}");
    assert!(!response
        .to_ascii_lowercase()
        .contains("access-control-allow-origin: *"));
    close_session(&home, session);
}

#[test]
fn restore_reinstates_a_saved_snapshot_baseline() {
    let (_dir, home) = with_home();
    let session = "restore-demo";

    base_cmd(&home)
        .args(["--session", session, "snapshot", "--json"])
        .assert()
        .success();
    base_cmd(&home)
        .args(["--session", session, "state", "save", "before", "--json"])
        .assert()
        .success();
    base_cmd(&home)
        .args([
            "--session",
            session,
            "send_text",
            "changed@example.com",
            "--json",
        ])
        .assert()
        .success();
    base_cmd(&home)
        .args(["--session", session, "snapshot", "--json"])
        .assert()
        .success();

    let assert = base_cmd(&home)
        .args([
            "--session",
            session,
            "--restore",
            "before",
            "diff",
            "snapshot",
            "--json",
        ])
        .assert()
        .success();
    let value = parse_json(&assert.get_output().stdout);
    assert!(value["data"]["changed"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item == "@e3"));

    base_cmd(&home)
        .args([
            "--session",
            session,
            "--restore",
            "does-not-exist",
            "devices",
            "--json",
        ])
        .assert()
        .failure()
        .stdout(predicate::str::contains("does-not-exist"));
    close_session(&home, session);
}

#[test]
fn concurrent_clients_share_exactly_one_session_daemon() {
    let (_dir, home) = with_home();
    let program = Command::cargo_bin("agent-mobile")
        .unwrap()
        .get_program()
        .to_owned();
    let mut children = Vec::new();
    for _ in 0..8 {
        children.push(
            std::process::Command::new(&program)
                .env("AGENT_MOBILE_FAKE_DEVICE", "1")
                .env("AGENT_MOBILE_HOME", &home)
                .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "15000")
                .args(["--session", "race", "snapshot", "--json"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let port = daemon_port(&home, "race");
    let status = std::process::Command::new("curl")
        .args(["-sS", &format!("http://127.0.0.1:{port}/status")])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(value["session"], "race");
    assert!(
        value["command_count"].as_u64().unwrap() >= 8,
        "all concurrent clients must reach one daemon: {value}"
    );
    close_session(&home, "race");
}

#[test]
fn concurrent_session_creation_returns_one_stable_id() {
    let (_dir, home) = with_home();
    let program = Command::cargo_bin("agent-mobile")
        .unwrap()
        .get_program()
        .to_owned();
    let mut children = Vec::new();
    for _ in 0..64 {
        children.push(
            std::process::Command::new(&program)
                .env("AGENT_MOBILE_FAKE_DEVICE", "1")
                .env("AGENT_MOBILE_HOME", &home)
                .args(["--session", "simultaneous", "session", "id", "--json"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    let mut ids = std::collections::BTreeSet::new();
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value = parse_json(&output.stdout);
        ids.insert(value["data"]["id"].as_str().unwrap().to_string());
    }
    assert_eq!(ids.len(), 1, "one named session produced IDs: {ids:?}");
}

#[test]
fn read_only_lifecycle_commands_do_not_create_phantom_sessions() {
    let (_dir, home) = with_home();
    let listed = run_json(&home, "default", &["session", "list"]);
    assert_eq!(
        listed["data"]["sessions"].as_array().unwrap().len(),
        0,
        "{listed}"
    );

    let closed = run_json(&home, "typo", &["close"]);
    assert_eq!(closed["data"]["closed"], false, "{closed}");
    let listed = run_json(&home, "default", &["session", "list"]);
    assert_eq!(
        listed["data"]["sessions"].as_array().unwrap().len(),
        0,
        "{listed}"
    );
}

#[test]
fn session_info_reflects_bound_device_and_stream_state() {
    let (_dir, home) = with_home();
    let session = "metadata";
    let mut snapshot = base_cmd(&home);
    snapshot.args([
        "--session",
        session,
        "--serial",
        "fake-device-special",
        "snapshot",
        "--json",
    ]);
    snapshot.assert().success();
    run_json(&home, session, &["stream", "enable"]);
    let info = run_json(&home, session, &["session", "info"]);
    assert_eq!(
        info["data"]["session"]["device_serial"], "fake-device-special",
        "{info}"
    );
    assert_eq!(info["data"]["session"]["stream_enabled"], true, "{info}");
    close_session(&home, session);
    let stopped = run_json(&home, session, &["session", "info"]);
    assert_eq!(
        stopped["data"]["session"]["stream_enabled"], false,
        "{stopped}"
    );
}

#[test]
fn rejected_device_rebind_does_not_overwrite_session_metadata() {
    let (_dir, home) = with_home();
    let session = "binding-metadata";
    let mut first = base_cmd(&home);
    first.args([
        "--session",
        session,
        "--serial",
        "fake-device-A",
        "snapshot",
        "--json",
    ]);
    first.assert().success();

    let mut rejected = base_cmd(&home);
    rejected.args([
        "--session",
        session,
        "--serial",
        "fake-device-B",
        "snapshot",
        "--json",
    ]);
    rejected.assert().failure();

    let listed = run_json(&home, "default", &["session", "list"]);
    let info = listed["data"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == session)
        .unwrap();
    assert_eq!(info["device_serial"], "fake-device-A", "{info}");
    close_session(&home, session);
}

/// After `close` the daemon still ends the Runner on the iPhone, which may take seconds, and holds its lock until then.
#[test]
fn a_command_waits_for_the_daemon_before_it_to_end() {
    let (_dir, home) = with_home();
    let session = "one-after-the-other";
    run_json(&home, session, &["snapshot"]);
    close_session(&home, session);
    let lock = daemon_port_file(&home, session).with_file_name("daemon.run.lock");
    let lock = std::fs::File::options().write(true).open(lock).unwrap();
    lock.lock().unwrap();
    let ending = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(7));
        lock.unlock().unwrap();
    });
    run_json(&home, session, &["snapshot"]);
    assert!(ending.is_finished(), "nobody else may hold the lock");
    close_session(&home, session);
}

/// Ctrl-C during a slow start must not keep the next command from starting it.
#[test]
fn a_start_that_was_given_up_does_not_keep_others_waiting() {
    let (_dir, home) = with_home();
    let session = "given-up";
    let left_behind = daemon_port_file(&home, session).with_file_name("daemon.start.lock");
    std::fs::create_dir_all(left_behind.parent().unwrap()).unwrap();
    std::fs::write(&left_behind, "1").unwrap();
    let begun = Instant::now();
    run_json(&home, session, &["snapshot"]);
    assert!(begun.elapsed() < Duration::from_secs(5));
    close_session(&home, session);
}

#[test]
fn duplicate_manual_serve_for_a_session_is_rejected() {
    let (_dir, home) = with_home();
    let session = "single-owner";
    run_json(&home, session, &["snapshot"]);
    let original_port = daemon_port(&home, session);

    base_cmd(&home)
        .args([
            "--session",
            session,
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            "0",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already has a running daemon"));

    assert_eq!(daemon_port(&home, session), original_port);
    let status = run_json(&home, session, &["snapshot"]);
    assert_eq!(status["success"], true);
    close_session(&home, session);
}

#[test]
fn manual_sidecar_auth_token_protects_api_and_keeps_root_json() {
    let (_dir, home) = with_home();
    let session = "client-auth";
    let program = Command::cargo_bin("agent-mobile")
        .unwrap()
        .get_program()
        .to_owned();
    let child = std::process::Command::new(&program)
        .env("AGENT_MOBILE_FAKE_DEVICE", "1")
        .env("AGENT_MOBILE_HOME", &home)
        .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "15000")
        .env("AGENT_MOBILE_AUTH_TOKEN", "client-secret")
        .env("AGENT_MOBILE_VIDEO_AUTH_TOKEN", "video-secret")
        .args([
            "--session",
            session,
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            "0",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let port_file = daemon_port_file(&home, session);
    for _ in 0..100 {
        if port_file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(port_file.exists(), "authenticated sidecar did not start");
    let port = daemon_port(&home, session);
    let base = format!("http://127.0.0.1:{port}");

    let root = std::process::Command::new("curl")
        .args(["-sS", &format!("{base}/")])
        .output()
        .unwrap();
    assert!(root.status.success());
    let root: Value = serde_json::from_slice(&root.stdout).unwrap();
    assert_eq!(root["kind"], "device-sidecar");
    assert_eq!(root["auth_required"], true);

    let unauthorized = std::process::Command::new("curl")
        .args(["-sS", "-w", "\n%{http_code}", &format!("{base}/api/status")])
        .output()
        .unwrap();
    assert!(unauthorized.status.success());
    assert!(String::from_utf8_lossy(&unauthorized.stdout).ends_with("\n401"));

    let authorized = std::process::Command::new("curl")
        .args([
            "-sS",
            "-H",
            "Authorization: Bearer client-secret",
            &format!("{base}/api/status"),
        ])
        .output()
        .unwrap();
    assert!(authorized.status.success());
    let status: Value = serde_json::from_slice(&authorized.stdout).unwrap();
    assert_eq!(status["service"], "agent-mobile");

    let close = std::process::Command::new("curl")
        .args([
            "-sS",
            "-H",
            "Authorization: Bearer client-secret",
            "-H",
            "Content-Type: application/json",
            "-d",
            r#"{"verb":"close","params":{}}"#,
            &format!("{base}/api/rpc"),
        ])
        .output()
        .unwrap();
    assert!(close.status.success());
    let close: Value = serde_json::from_slice(&close.stdout).unwrap();
    assert_eq!(close["success"], true);

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn owner_pipe_eof_releases_the_fixed_session_for_a_new_app_owner() {
    let (_dir, home) = with_home();
    let session = "owner-session";
    let program = Command::cargo_bin("agent-mobile")
        .unwrap()
        .get_program()
        .to_owned();

    let spawn_owner = |token: &str| {
        std::process::Command::new(&program)
            .env("AGENT_MOBILE_FAKE_DEVICE", "1")
            .env("AGENT_MOBILE_HOME", &home)
            .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "0")
            .env("AGENT_MOBILE_AUTH_TOKEN", token)
            .env("AGENT_MOBILE_VIDEO_AUTH_TOKEN", format!("{token}-video"))
            .args([
                "--session",
                session,
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--owner-stdin",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn client-owned sidecar")
    };

    let mut first = spawn_owner("first-app-secret");
    let first_port = wait_for_daemon(&home, session);
    assert_ne!(first_port, 0);
    drop(first.stdin.take());
    let first_status = wait_for_child_exit(&mut first, Duration::from_secs(5));
    assert!(first_status.success(), "first owner exit: {first_status}");
    assert!(
        !daemon_port_file(&home, session).exists(),
        "owner shutdown must clear fixed-session metadata"
    );

    let mut second = spawn_owner("second-app-secret");
    let second_port = wait_for_daemon(&home, session);
    let authorized = std::process::Command::new("curl")
        .args([
            "-sS",
            "-H",
            "Authorization: Bearer second-app-secret",
            &format!("http://127.0.0.1:{second_port}/api/status"),
        ])
        .output()
        .expect("authenticate to relaunched sidecar");
    assert!(authorized.status.success());
    let status: Value = serde_json::from_slice(&authorized.stdout).unwrap();
    assert_eq!(status["session"], session);

    drop(second.stdin.take());
    let second_status = wait_for_child_exit(&mut second, Duration::from_secs(5));
    assert!(
        second_status.success(),
        "second owner exit: {second_status}"
    );
}

#[test]
fn forced_process_death_releases_fixed_session_run_lock_for_immediate_restart() {
    let (_dir, home) = with_home();
    let session = "owner-crash";
    let program = Command::cargo_bin("agent-mobile")
        .unwrap()
        .get_program()
        .to_owned();

    let spawn_owner = |token: &str| {
        std::process::Command::new(&program)
            .env("AGENT_MOBILE_FAKE_DEVICE", "1")
            .env("AGENT_MOBILE_HOME", &home)
            .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "0")
            .env("AGENT_MOBILE_AUTH_TOKEN", token)
            .env("AGENT_MOBILE_VIDEO_AUTH_TOKEN", format!("{token}-video"))
            .args([
                "--session",
                session,
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--owner-stdin",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn client-owned sidecar")
    };
    let is_authorized = |token: &str| {
        let Ok(port) = std::fs::read_to_string(daemon_port_file(&home, session)) else {
            return false;
        };
        let output = std::process::Command::new("curl")
            .args([
                "-sS",
                "-H",
                &format!("Authorization: Bearer {token}"),
                &format!("http://127.0.0.1:{}/api/status", port.trim()),
            ])
            .output();
        output.is_ok_and(|output| {
            output.status.success()
                && serde_json::from_slice::<Value>(&output.stdout)
                    .is_ok_and(|status| status["session"] == session)
        })
    };

    let mut first = spawn_owner("crashed-app-secret");
    wait_for_daemon(&home, session);
    assert!(is_authorized("crashed-app-secret"));
    first.kill().expect("force-kill first sidecar");
    let first_status = first.wait().expect("reap force-killed sidecar");
    assert!(
        !first_status.success(),
        "forced process termination should be observable as a crash"
    );
    assert!(
        home.join("daemons")
            .join(session)
            .join("daemon.run.lock")
            .exists(),
        "the crash reproduction requires the persistent lock path"
    );

    let restart_started = Instant::now();
    let mut second = spawn_owner("replacement-app-secret");
    let deadline = restart_started + Duration::from_secs(5);
    loop {
        if is_authorized("replacement-app-secret") {
            break;
        }
        if let Some(status) = second.try_wait().expect("poll replacement sidecar") {
            let mut stderr = String::new();
            if let Some(mut pipe) = second.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            panic!("replacement sidecar exited before recovery ({status}): {stderr}");
        }
        if Instant::now() >= deadline {
            let _ = second.kill();
            panic!("replacement sidecar did not recover the fixed session within five seconds");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        restart_started.elapsed() < Duration::from_secs(10),
        "recovery must not rely on the legacy ten-second stale-file timeout"
    );

    drop(second.stdin.take());
    let second_status = wait_for_child_exit(&mut second, Duration::from_secs(5));
    assert!(
        second_status.success(),
        "replacement owner exit: {second_status}"
    );
}

#[test]
fn serve_rejects_an_empty_auth_token() {
    let (_dir, home) = with_home();
    base_cmd(&home)
        .args(["serve", "--auth-token", ""])
        .assert()
        .failure()
        .stderr(predicate::str::contains("auth token must not be empty"));
}

#[test]
fn serve_rejects_a_video_credential_without_an_app_credential() {
    let (_dir, home) = with_home();
    base_cmd(&home)
        .args(["serve", "--video-auth-token", "video-secret"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "video auth token requires an app auth token",
        ));
}

#[test]
fn serve_rejects_a_non_loopback_bind_with_or_without_authentication() {
    let (_dir, home) = with_home();
    base_cmd(&home)
        .args(["serve", "--host", "0.0.0.0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "the device server may only bind to a loopback address",
        ));
    base_cmd(&home)
        .args(["serve", "--host", "0.0.0.0", "--auth-token", "app-secret"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "the device server may only bind to a loopback address",
        ));
}

#[test]
fn every_v1_cli_verb_reaches_the_fake_device_contract() {
    let (_dir, home) = with_home();
    let session = "all-verbs";
    let files = tempfile::tempdir().unwrap();
    let screenshot = files.path().join("screen.png");
    let push_local = files.path().join("push.txt");
    let pull_local = files.path().join("pull.txt");
    std::fs::write(&push_local, b"roundtrip").unwrap();

    run_json(&home, session, &["snapshot"]);
    run_json(&home, session, &["tap", "@e2"]);
    run_json(&home, session, &["long_click", "@e2"]);
    run_json(&home, session, &["swipe", "10", "20", "30", "40"]);
    run_json(&home, session, &["drag", "10", "20", "30", "40"]);
    run_json(&home, session, &["send_text", "hello world"]);
    run_json(&home, session, &["send_key", "back"]);
    run_json(
        &home,
        session,
        &["screenshot", screenshot.to_str().unwrap()],
    );
    assert!(screenshot.exists());
    run_json(&home, session, &["get_control_tree"]);
    run_json(&home, session, &["start_app", "com.example"]);
    run_json(&home, session, &["stop_app", "com.example"]);
    run_json(&home, session, &["install", "example.apk"]);
    run_json(&home, session, &["uninstall", "com.example"]);
    let shell = run_json(&home, session, &["shell", "echo", "hello"]);
    assert!(shell["data"]["output"]
        .as_str()
        .unwrap()
        .contains("echo hello"));
    run_json(
        &home,
        session,
        &["push", push_local.to_str().unwrap(), "/sdcard/push.txt"],
    );
    run_json(
        &home,
        session,
        &["pull", "/sdcard/push.txt", pull_local.to_str().unwrap()],
    );
    assert_eq!(std::fs::read(&pull_local).unwrap(), b"roundtrip");
    assert_eq!(
        run_json(&home, session, &["is", "visible", "@e2"])["data"]["value"],
        true
    );
    assert_eq!(
        run_json(&home, session, &["get", "text", "@e2"])["data"]["value"],
        "Submit"
    );
    run_json(&home, session, &["diff", "snapshot"]);
    run_json(&home, session, &["stream", "enable"]);
    assert_eq!(
        run_json(&home, session, &["stream", "status"])["data"]["enabled"],
        true
    );
    run_json(&home, session, &["stream", "disable"]);
    run_json(&home, session, &["state", "save", "baseline"]);
    let state = run_json(&home, session, &["state", "load", "baseline"]);
    assert_eq!(state["data"]["key"], "baseline");
    close_session(&home, session);
}

#[test]
fn removed_plugin_subcommands_are_rejected() {
    // `mcp` returned as the public server in ADR 0009; `skills` stays removed.
    let (_dir, home) = with_home();
    base_cmd(&home)
        .arg("skills")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}
