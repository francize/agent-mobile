use assert_cmd::Command;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;
use tungstenite::Message;

fn start_runner() -> (String, mpsc::Receiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut socket = tungstenite::accept(stream).unwrap();
                if let Ok(Message::Text(text)) = socket.read() {
                    if let Ok(request) = serde_json::from_str::<Value>(&text) {
                        tx.send(request.clone()).unwrap();
                        let result = match request["method"].as_str() {
                            Some("/runner/screenshot") => json!({
                                "base64": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
                            }),
                            Some("/runner/getUITree") => json!({
                                "elem_info": {
                                    "type": "Application",
                                    "rect": {"left": 0, "top": 0, "width": 500, "height": 1000},
                                    "identifier": "app",
                                    "label": "Mock",
                                    "enabled": true,
                                    "visible": true
                                },
                                "children": []
                            }),
                            _ => json!({"ok": true}),
                        };
                        socket
                            .send(Message::Text(
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": request["id"],
                                    "result": result
                                })
                                .to_string()
                                .into(),
                            ))
                            .unwrap();
                    }
                }
            });
        }
    });
    (endpoint, rx)
}

fn ios_command(home: &std::path::Path, endpoint: &str) -> Command {
    let mut command = Command::cargo_bin("agent-mobile").unwrap();
    command
        .env("AGENT_MOBILE_HOME", home)
        .env("AGENT_MOBILE_IOS_RUNNER_ENDPOINT", endpoint)
        .env("AGENT_MOBILE_IOS_SERIAL", "ios-local-001")
        .env("AGENT_MOBILE_IOS_SCREEN_WIDTH", "1000")
        .env("AGENT_MOBILE_IOS_SCREEN_HEIGHT", "2000")
        .env("AGENT_MOBILE_IOS_SCREEN_SCALE", "2")
        .env("AGENT_MOBILE_IOS_MOCK_HOST", "1")
        .env("AGENT_MOBILE_IDLE_TIMEOUT_MS", "60000");
    command
}

fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

fn start_stale_discovery_daemon(
    home: &std::path::Path,
) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let daemon_dir = home.join("daemons").join("default");
    std::fs::create_dir_all(&daemon_dir).unwrap();
    let port_file = daemon_dir.join("daemon.port");
    std::fs::write(&port_file, port.to_string()).unwrap();
    let (stop_tx, stop_rx) = mpsc::channel();
    let handle = std::thread::spawn(move || loop {
        if stop_rx.try_recv().is_ok() {
            break;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                // On macOS it takes this over from the listener.
                stream.set_nonblocking(false).unwrap();
                let mut request = [0_u8; 4096];
                let read = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..read]);
                let (body, should_stop) = if request.starts_with("GET /status ") {
                    (
                        json!({
                            "service": "agent-mobile",
                            "session": "default",
                            "serial": null,
                        }),
                        false,
                    )
                } else if request.contains("\"verb\":\"close\"") {
                    let _ = std::fs::remove_file(&port_file);
                    (json!({"success": true, "data": {"closed": true}}), true)
                } else {
                    (json!({"success": true, "data": {"devices": []}}), false)
                };
                let body = body.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
                if should_stop {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("stale daemon accept: {error}"),
        }
    });
    (stop_tx, handle)
}

#[test]
fn devices_discovery_uses_the_current_binary_when_a_stale_daemon_exists() {
    let home = tempfile::tempdir().unwrap();
    let (endpoint, _requests) = start_runner();
    let (stop, stale_daemon) = start_stale_discovery_daemon(home.path());

    let devices = ios_command(home.path(), &endpoint)
        .args(["devices", "--json"])
        .assert()
        .success();

    let _ = stop.send(());
    stale_daemon.join().unwrap();
    // The command replaced it with one of its own.
    let _ = ios_command(home.path(), &endpoint).arg("close").assert();
    let devices = parse_json(&devices.get_output().stdout);
    assert!(
        devices["data"]["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|device| device["serial"] == "ios-local-001"),
        "device discovery used the stale daemon response: {devices}"
    );
}

#[test]
fn configured_ios_runner_is_visible_and_drivable_through_cli_json() {
    let home = tempfile::tempdir().unwrap();
    let (endpoint, requests) = start_runner();

    let devices = ios_command(home.path(), &endpoint)
        .args(["devices", "--json"])
        .assert()
        .success();
    let devices = parse_json(&devices.get_output().stdout);
    let ios = devices["data"]["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["serial"] == "ios-local-001")
        .expect("configured iOS device");
    assert_eq!(ios["platform"], "Ios");

    let tap = ios_command(home.path(), &endpoint)
        .args(["--serial", "ios-local-001", "tap", "500,500", "--json"])
        .assert()
        .success();
    assert_eq!(parse_json(&tap.get_output().stdout)["success"], true);
    let request = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(request["method"], "/runner/tap");
    assert_eq!(request["params"]["x"], 0.5);
    assert_eq!(request["params"]["y"], 0.25);

    let _ = ios_command(home.path(), &endpoint)
        .args(["close", "--json"])
        .assert();
}

#[test]
fn ios_runner_launch_is_owned_by_the_persistent_session_daemon() {
    let home = tempfile::tempdir().unwrap();
    let (endpoint, _requests) = start_runner();
    let session = "ios-launch-owner";

    let launch = ios_command(home.path(), &endpoint)
        .args([
            "--session",
            session,
            "--serial",
            "ios-local-001",
            "ios",
            "runner",
            "launch",
            "--json",
        ])
        .assert()
        .success();
    let launch = parse_json(&launch.get_output().stdout);
    assert_eq!(launch["success"], true, "{launch}");

    let port_file = home
        .path()
        .join("daemons")
        .join(session)
        .join("daemon.port");
    assert!(
        port_file.is_file(),
        "launch must leave the session daemon owning the Runner attachment"
    );

    let _ = ios_command(home.path(), &endpoint)
        .args(["--session", session, "close", "--json"])
        .assert();
}

#[test]
fn ios_runner_build_dry_run_exposes_byo_signing_plan() {
    let home = tempfile::tempdir().unwrap();
    let (endpoint, _requests) = start_runner();
    let mut command = ios_command(home.path(), &endpoint);
    command.env(
        "AGENT_MOBILE_IOS_BUNDLE_ID_PREFIX",
        "com.example.agent-mobile",
    );
    let output = command
        .args([
            "ios",
            "runner",
            "build",
            "--team-id",
            "TEAM123",
            "--dry-run",
            "--json",
        ])
        .assert()
        .success();
    let value = parse_json(&output.get_output().stdout);
    assert_eq!(value["success"], true, "{value}");
    assert_eq!(value["data"]["signing"]["mode"], "automatic");
    assert_eq!(value["data"]["signing"]["team_id"], "TEAM123");
    assert_eq!(
        value["data"]["bundle_ids"]["runner_app"],
        "com.example.agent-mobile.runner.tests.xctrunner"
    );
    assert!(value["data"]["command"]
        .as_array()
        .unwrap()
        .iter()
        .any(|arg| arg == "-allowProvisioningUpdates"));
}

/// docs/runner.md has people call them like this.
#[test]
fn a_dry_run_and_the_doctor_show_what_they_found_without_json_too() {
    let home = tempfile::tempdir().unwrap();
    let (endpoint, _requests) = start_runner();
    let printed = |args: &[&str]| {
        let output = ios_command(home.path(), &endpoint)
            .args(args)
            .assert()
            .success();
        String::from_utf8(output.get_output().stdout.clone()).unwrap()
    };
    let dry_run = [
        "ios",
        "runner",
        "build",
        "--team-id",
        "TEAM123",
        "--dry-run",
    ];
    let plan = printed(&dry_run);
    assert!(
        plan.contains("xcodebuild") && plan.contains("TEAM123"),
        "{plan}"
    );
    assert!(!plan.contains("iOS Runner built"), "{plan}");

    let found = printed(&["--serial", "ios-local-001", "ios", "doctor"]);
    for name in ["developer_mode", "runner_installed"] {
        assert!(found.contains(name), "{name} in {found}");
    }
}

#[test]
fn all_ios_cli_action_verbs_use_the_mock_host_with_json_exit_contracts() {
    let home = tempfile::tempdir().unwrap();
    let (endpoint, requests) = start_runner();
    let session = "ios-all-actions";
    let screenshot = home.path().join("mock-screen.png");
    let app = home.path().join("Demo.app");

    let commands = vec![
        vec!["tap".into(), "500,500".into()],
        vec![
            "long_click".into(),
            "250,1000".into(),
            "--duration_ms".into(),
            "750".into(),
        ],
        vec![
            "swipe".into(),
            "100".into(),
            "200".into(),
            "900".into(),
            "1800".into(),
            "--duration_ms".into(),
            "320".into(),
        ],
        vec![
            "drag".into(),
            "100".into(),
            "200".into(),
            "900".into(),
            "1800".into(),
            "--duration_ms".into(),
            "320".into(),
        ],
        vec!["send_text".into(), "hello iOS".into()],
        vec!["send_key".into(), "home".into()],
        vec!["screenshot".into(), screenshot.display().to_string()],
        vec!["get_control_tree".into()],
        vec!["start_app".into(), "com.example.demo".into()],
        vec!["stop_app".into(), "com.example.demo".into()],
        vec!["install".into(), app.display().to_string()],
        vec!["uninstall".into(), "com.example.demo".into()],
    ];

    for args in commands {
        let output = ios_command(home.path(), &endpoint)
            .args(["--session", session, "--serial", "ios-local-001"])
            .args(&args)
            .arg("--json")
            .assert()
            .success();
        let value = parse_json(&output.get_output().stdout);
        assert_eq!(value["success"], true, "args={args:?}: {value}");
    }
    assert!(screenshot.is_file());

    let expected_methods = [
        "/runner/tap",
        "/runner/longPress",
        "/runner/drag",
        "/runner/drag",
        "/runner/typeText",
        "/runner/pressButton",
        "/runner/screenshot",
        "/runner/getUITree",
        "/runner/launchApp",
        "/runner/terminateApp",
    ];
    for expected in expected_methods {
        let request = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(request["method"], expected);
    }

    for args in [
        vec!["shell", "id"],
        vec!["push", "local.txt", "/remote.txt"],
        vec!["pull", "/remote.txt", "local.txt"],
    ] {
        let output = ios_command(home.path(), &endpoint)
            .args(["--session", session, "--serial", "ios-local-001"])
            .args(&args)
            .arg("--json")
            .assert()
            .failure();
        let value = parse_json(&output.get_output().stdout);
        assert_eq!(value["success"], false, "args={args:?}: {value}");
        assert_eq!(value["code"], "unsupported", "args={args:?}: {value}");
    }

    let _ = ios_command(home.path(), &endpoint)
        .args(["--session", session, "close", "--json"])
        .assert();
}
