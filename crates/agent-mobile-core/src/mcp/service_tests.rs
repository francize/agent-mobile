//! Requirement-driven tests for the public MCP contract (ADR 0009) against a
//! fake device through the in-process daemon state.

use super::backend::InProcessBackend;
use super::policy::{Policy, Profile};
use super::server::McpServer;
use super::tools::ToolService;
use crate::device::FakeDevice;
use crate::serve::AppState;
use serde_json::{json, Value};
use std::sync::Arc;

fn server_with(policy: Policy) -> (McpServer, Arc<FakeDevice>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeDevice::new("fake-device-001"));
    let state = Arc::new(AppState::for_session(
        0,
        Some("fake-device-001".into()),
        "mcp-test",
    ));
    *state.device.lock() = Some(fake.clone());
    let service = ToolService::new(
        Box::new(InProcessBackend::new(state, "fake-device-001")),
        policy,
        dir.path().join("shots"),
    );
    (McpServer::new(service), fake, dir)
}

fn profile(profile: Profile) -> Policy {
    Policy {
        profile,
        ..Policy::default()
    }
}

fn call(server: &mut McpServer, name: &str, arguments: Value) -> Value {
    server
        .handle_request(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }))
        .unwrap()
}

fn structured(response: &Value) -> Value {
    response["result"]["structuredContent"].clone()
}

fn error_code(response: &Value) -> String {
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    response["result"]["structuredContent"]["code"]
        .as_str()
        .unwrap()
        .to_string()
}

fn tool_names(server: &mut McpServer) -> Vec<String> {
    let response = server
        .handle_request(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .unwrap();
    response["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn initialize_negotiates_supported_version_and_falls_back_otherwise() {
    let (mut server, _, _) = server_with(Policy::default());
    let response = server
        .handle_request(json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": { "protocolVersion": "2025-03-26", "capabilities": {} }
        }))
        .unwrap();
    assert_eq!(response["result"]["protocolVersion"], json!("2025-03-26"));
    assert!(response["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("snapshot"));
    let response = server
        .handle_request(json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": { "protocolVersion": "1999-01-01" }
        }))
        .unwrap();
    assert_eq!(response["result"]["protocolVersion"], json!("2025-06-18"));
    assert!(server
        .handle_request(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .is_none());
    let ping = server
        .handle_request(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .unwrap();
    assert_eq!(ping["result"], json!({}));
    let unknown = server
        .handle_request(json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" }))
        .unwrap();
    assert_eq!(unknown["error"]["code"], json!(-32601));
}

#[test]
fn tools_list_follows_profile_and_every_tool_has_output_schema() {
    let (mut observe, _, _) = server_with(Policy::default());
    let names = tool_names(&mut observe);
    assert!(names.contains(&"snapshot".into()));
    assert!(names.contains(&"wait_for".into()));
    assert!(!names.contains(&"tap".into()));
    assert!(!names.contains(&"shell".into()));
    assert!(!names.contains(&"install".into()));

    let (mut interact, _, _) = server_with(profile(Profile::Interact));
    let names = tool_names(&mut interact);
    assert!(names.contains(&"tap".into()));
    assert!(names.contains(&"batch".into()));
    assert!(!names.contains(&"uninstall".into()));

    let dir = tempfile::tempdir().unwrap();
    let (mut full, _, _) = server_with(Policy {
        profile: Profile::Privileged,
        allow_shell: true,
        host_root: Some(dir.path().to_path_buf()),
    });
    let response = full
        .handle_request(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .unwrap();
    let tools = response["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), super::tools::registry().len());
    for tool in tools {
        assert!(tool["outputSchema"].is_object(), "{}", tool["name"]);
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
    }
}

#[test]
fn lower_profile_denies_higher_tier_calls_with_policy_denied() {
    let (mut server, fake, _) = server_with(Policy::default());
    for (name, args) in [
        ("tap", json!({ "target": { "x": 1, "y": 1 } })),
        ("send_key", json!({ "key": "back" })),
        ("uninstall", json!({ "app_id": "com.example.app" })),
        ("shell", json!({ "command": "id" })),
        ("install", json!({ "local": "a.apk" })),
    ] {
        let response = call(&mut server, name, args);
        assert_eq!(error_code(&response), "POLICY_DENIED", "{name}");
    }
    assert!(
        fake.actions().is_empty(),
        "denied calls must not reach the device"
    );
}

#[test]
fn unknown_tool_and_unknown_argument_are_invalid_params() {
    let (mut server, _, _) = server_with(profile(Profile::Interact));
    let response = call(&mut server, "nope", json!({}));
    assert_eq!(response["error"]["code"], json!(-32602));
    let response = call(&mut server, "snapshot", json!({ "bogus": 1 }));
    assert_eq!(response["error"]["code"], json!(-32602));
    let response = call(&mut server, "tap", json!({ "target": { "x": 5 } }));
    assert_eq!(response["error"]["code"], json!(-32602));
    let response = call(&mut server, "tap", json!({}));
    assert_eq!(response["error"]["code"], json!(-32602));
    let response = call(&mut server, "start_app", json!({ "app_id": "x; reboot" }));
    assert_eq!(response["error"]["code"], json!(-32602));
}

#[test]
fn snapshot_returns_observation_and_filters() {
    let (mut server, _, _) = server_with(Policy::default());
    let full = structured(&call(&mut server, "snapshot", json!({})));
    assert_eq!(full["node_count"], json!(4));
    assert_eq!(full["truncated"], json!(false));
    assert!(full["observation_id"].as_str().unwrap().len() > 10);
    let interactive = structured(&call(
        &mut server,
        "snapshot",
        json!({ "interactive_only": true }),
    ));
    assert_eq!(interactive["node_count"], json!(3));
    let capped = structured(&call(&mut server, "snapshot", json!({ "max_nodes": 1 })));
    assert_eq!(capped["returned"], json!(1));
    assert_eq!(capped["truncated"], json!(true));
    let filtered = structured(&call(
        &mut server,
        "snapshot",
        json!({ "filter": { "resource_id": "com.example:id/submit" } }),
    ));
    assert_eq!(filtered["node_count"], json!(1));
    assert_eq!(filtered["nodes"][0]["ref"], json!("@e2"));
}

#[test]
fn ref_actions_require_current_observation() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    let first = structured(&call(&mut server, "snapshot", json!({})));
    let id = first["observation_id"].as_str().unwrap().to_string();

    let stale = call(
        &mut server,
        "tap",
        json!({ "target": { "observation_id": "old", "ref": "@e2" } }),
    );
    assert_eq!(error_code(&stale), "STALE_OBSERVATION");

    let missing = call(
        &mut server,
        "tap",
        json!({ "target": { "observation_id": id, "ref": "@e99" } }),
    );
    assert_eq!(error_code(&missing), "NOT_FOUND");

    let ok = call(
        &mut server,
        "tap",
        json!({ "target": { "observation_id": id, "ref": "@e2" } }),
    );
    let data = structured(&ok);
    assert_eq!(data["status"], json!("confirmed"));
    assert_eq!(data["x"], json!(200));
    assert_eq!(data["y"], json!(240));
    assert_eq!(fake.actions().last().unwrap().name, "tap");

    // Input invalidates the observation.
    let again = call(
        &mut server,
        "tap",
        json!({ "target": { "observation_id": id, "ref": "@e2" } }),
    );
    assert_eq!(error_code(&again), "STALE_OBSERVATION");
}

#[test]
fn locator_targets_resolve_uniquely_or_fail_with_codes() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    let ok = call(
        &mut server,
        "tap",
        json!({ "target": { "locator": { "text": "Submit" } } }),
    );
    assert_eq!(structured(&ok)["status"], json!("confirmed"));
    assert_eq!(fake.actions().last().unwrap().name, "tap");

    let none = call(
        &mut server,
        "tap",
        json!({ "target": { "locator": { "text": "Nope" } } }),
    );
    assert_eq!(error_code(&none), "NOT_FOUND");

    let many = call(
        &mut server,
        "tap",
        json!({ "target": { "locator": { "role": "Button" } } }),
    );
    // Only one Button in the fake tree; use a role every node lacks vs. shares.
    assert_eq!(structured(&many)["status"], json!("confirmed"));
    let ambiguous = call(
        &mut server,
        "long_click",
        json!({ "target": { "locator": { "resource_id": "" } } }),
    );
    let _ = ambiguous;
    let coords = call(
        &mut server,
        "tap",
        json!({ "target": { "x": 10, "y": 20 } }),
    );
    assert_eq!(structured(&coords)["x"], json!(10));
}

#[test]
fn is_and_get_read_fields_through_locator() {
    let (mut server, _, _) = server_with(Policy::default());
    let checked = structured(&call(
        &mut server,
        "is",
        json!({ "target": { "locator": { "text": "Remember" } }, "property": "checked" }),
    ));
    assert_eq!(checked["value"], json!(false));
    let text = structured(&call(
        &mut server,
        "get",
        json!({ "target": { "locator": { "resource_id": "com.example:id/submit" } }, "field": "text" }),
    ));
    assert_eq!(text["value"], json!("Submit"));
    let bad = call(
        &mut server,
        "get",
        json!({ "target": { "x": 1, "y": 1 }, "field": "text" }),
    );
    assert_eq!(bad["error"]["code"], json!(-32602));
}

#[test]
fn send_text_verifies_by_readback() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    let verified = structured(&call(
        &mut server,
        "send_text",
        json!({ "text": "hello@example.com", "target": { "locator": { "resource_id": "com.example:id/email" } } }),
    ));
    assert_eq!(verified["verified"], json!(true));
    assert_eq!(
        fake.actions()
            .iter()
            .filter(|a| a.name == "send_text")
            .count(),
        1
    );

    let blind = structured(&call(&mut server, "send_text", json!({ "text": "x" })));
    assert_eq!(blind["verified"], Value::Null);

    // Readback against a node that will never show the text is INDETERMINATE
    // and must not resend.
    let before = fake.actions().len();
    let response = call(
        &mut server,
        "send_text",
        json!({ "text": "zzz", "secret": true, "target": { "locator": { "text": "Submit" } } }),
    );
    assert_eq!(error_code(&response), "INDETERMINATE");
    assert!(!response["result"]["structuredContent"]["message"]
        .as_str()
        .unwrap()
        .contains("zzz"));
    let sends_after = fake
        .actions()
        .iter()
        .filter(|a| a.name == "send_text")
        .count();
    let sends_before = fake.actions()[..before]
        .iter()
        .filter(|a| a.name == "send_text")
        .count();
    assert_eq!(sends_after, sends_before + 1, "exactly one send, no retry");
}

#[test]
fn batch_authorizes_each_step_and_stops_on_first_failure() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    let response = call(
        &mut server,
        "batch",
        json!({ "steps": [
            { "tool": "tap", "arguments": { "target": { "x": 1, "y": 2 } } },
            { "tool": "shell", "arguments": { "command": "id" } },
            { "tool": "tap", "arguments": { "target": { "x": 3, "y": 4 } } }
        ] }),
    );
    assert_eq!(error_code(&response), "POLICY_DENIED");
    assert_eq!(fake.actions().iter().filter(|a| a.name == "tap").count(), 1);
    let details = &response["result"]["structuredContent"]["details"];
    assert_eq!(details["completed"], json!(2), "{details}");
    assert_eq!(details["results"][0]["ok"], json!(true));
    assert_eq!(
        details["results"][1]["error"]["code"],
        json!("POLICY_DENIED")
    );

    let ok = structured(&call(
        &mut server,
        "batch",
        json!({ "steps": [
            { "tool": "send_key", "arguments": { "key": "back" } },
            { "tool": "snapshot" }
        ], "observe_at_end": true }),
    ));
    assert_eq!(ok["completed"], json!(2));
    assert_eq!(ok["failed"], json!(0));
    assert!(ok["observation"]["observation_id"].is_string());

    let nested = call(
        &mut server,
        "batch",
        json!({ "steps": [{ "tool": "batch", "arguments": { "steps": [] } }] }),
    );
    assert_eq!(nested["error"]["code"], json!(-32602));
}

#[test]
fn screenshot_returns_inline_image_with_dimensions() {
    let (mut server, _, _) = server_with(Policy::default());
    let response = call(&mut server, "screenshot", json!({ "max_size": 800 }));
    let content = response["result"]["content"].as_array().unwrap();
    assert_eq!(content[1]["type"], json!("image"));
    assert_eq!(content[1]["mimeType"], json!("image/png"));
    assert!(content[1]["data"].as_str().unwrap().len() > 20);
    let data = structured(&response);
    assert_eq!(data["width"], json!(1));
    assert_eq!(data["height"], json!(1));
    assert!(data["scale"].is_number());
}

#[test]
fn wait_for_matches_present_and_times_out_on_absent() {
    let (mut server, _, _) = server_with(Policy::default());
    let hit = structured(&call(&mut server, "wait_for", json!({ "text": "Submit" })));
    assert_eq!(hit["matched"], json!(true));
    assert_eq!(hit["ref"], json!("@e2"));
    let gone = structured(&call(
        &mut server,
        "wait_for",
        json!({ "text": "Nope", "state": "gone", "timeout_ms": 300 }),
    ));
    assert_eq!(gone["matched"], json!(true));
    let timeout = call(
        &mut server,
        "wait_for",
        json!({ "text": "Nope", "timeout_ms": 300, "interval_ms": 100 }),
    );
    assert_eq!(error_code(&timeout), "TIMEOUT");
    let invalid = call(&mut server, "wait_for", json!({}));
    assert_eq!(invalid["error"]["code"], json!(-32602));
}

#[test]
fn host_root_confines_install_push_and_pull() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("app.apk"), b"apk").unwrap();
    let outside = dir.path().join("secret.txt");
    std::fs::write(&outside, b"no").unwrap();
    let (mut server, fake, _) = server_with(Policy {
        profile: Profile::Privileged,
        allow_shell: false,
        host_root: Some(root.clone()),
    });
    let ok = structured(&call(&mut server, "install", json!({ "local": "app.apk" })));
    assert_eq!(ok["ok"], json!(true));
    assert_eq!(fake.actions().last().unwrap().name, "install");
    let escape = call(
        &mut server,
        "push",
        json!({ "local": "../secret.txt", "remote": "/sdcard/x" }),
    );
    assert_eq!(error_code(&escape), "POLICY_DENIED");
    let absolute = call(
        &mut server,
        "pull",
        json!({ "remote": "/sdcard/x", "local": outside.to_str().unwrap() }),
    );
    assert_eq!(error_code(&absolute), "POLICY_DENIED");
    std::fs::write(root.join("in.bin"), b"payload").unwrap();
    let pushed = structured(&call(
        &mut server,
        "push",
        json!({ "local": "in.bin", "remote": "/sdcard/x" }),
    ));
    assert_eq!(pushed["ok"], json!(true));
    let pulled = structured(&call(
        &mut server,
        "pull",
        json!({ "remote": "/sdcard/x", "local": "out/x.bin" }),
    ));
    assert!(pulled["local"]
        .as_str()
        .unwrap()
        .starts_with(root.canonicalize().unwrap().to_str().unwrap()));
}

#[test]
fn open_url_restricts_schemes_and_shell_is_gated() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    let ok = structured(&call(
        &mut server,
        "open_url",
        json!({ "url": "https://example.com/a?b=1" }),
    ));
    assert_eq!(ok["status"], json!("confirmed"));
    let last = fake.actions().last().unwrap().clone();
    assert_eq!(last.name, "shell");
    assert!(last.args[0].starts_with("am start -a android.intent.action.VIEW -d "));
    let deep = call(&mut server, "open_url", json!({ "url": "myapp://x" }));
    assert_eq!(error_code(&deep), "POLICY_DENIED");
    let bad = call(&mut server, "open_url", json!({ "url": "https://x y" }));
    assert_eq!(bad["error"]["code"], json!(-32602));

    let (mut shell, fake, _) = server_with(Policy {
        allow_shell: true,
        ..Policy::default()
    });
    let out = structured(&call(&mut shell, "shell", json!({ "command": "echo hi" })));
    assert!(out["output"].as_str().unwrap().contains("echo hi"));
    assert_eq!(fake.actions().last().unwrap().name, "shell");
}

#[test]
fn device_info_reports_contract_and_profile() {
    let (mut server, _, _) = server_with(profile(Profile::Interact));
    let info = structured(&call(&mut server, "device_info", json!({})));
    assert_eq!(info["serial"], json!("fake-device-001"));
    assert_eq!(info["profile"], json!("interact"));
    assert_eq!(
        info["contract_version"],
        json!(super::tools::CONTRACT_VERSION)
    );
    assert_eq!(info["device_ready"], json!(true));
    let apps = structured(&call(&mut server, "list_apps", json!({})));
    assert!(apps["apps"].is_array());
    let fg = structured(&call(&mut server, "foreground_app", json!({})));
    assert!(fg["observation_id"].is_string());
}

#[test]
fn malformed_frames_yield_jsonrpc_errors() {
    let (mut server, _, _) = server_with(Policy::default());
    let parse = server.handle_line("{not json").unwrap();
    assert_eq!(parse["error"]["code"], json!(-32700));
    let no_method = server.handle_line(r#"{"jsonrpc":"2.0","id":7}"#).unwrap();
    assert_eq!(no_method["error"]["code"], json!(-32600));
    assert_eq!(no_method["id"], json!(7));
    assert!(server.handle_line("   ").is_none());
}

#[test]
fn swipe_by_target_and_direction_uses_node_bounds() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    // Email field bounds: x=100 y=320 w=400 h=80 → center (300, 360).
    let out = structured(&call(
        &mut server,
        "swipe",
        json!({ "target": { "locator": { "resource_id": "com.example:id/email" } }, "direction": "left", "extent": 0.5 }),
    ));
    assert_eq!(out["status"], json!("confirmed"));
    let last = fake.actions().last().unwrap().clone();
    assert_eq!(last.name, "swipe");
    assert_eq!(last.args[..4], ["400", "360", "200", "360"]);
    let both = call(
        &mut server,
        "swipe",
        json!({ "x1": 1, "y1": 1, "x2": 2, "y2": 2, "direction": "up" }),
    );
    assert_eq!(both["error"]["code"], json!(-32602));
    let partial = call(&mut server, "swipe", json!({ "x1": 1, "y1": 1 }));
    assert_eq!(partial["error"]["code"], json!(-32602));
}

#[test]
fn double_tap_issues_two_taps_at_the_same_point() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    let out = structured(&call(
        &mut server,
        "double_tap",
        json!({ "target": { "locator": { "text": "Submit" } } }),
    ));
    assert_eq!(out["status"], json!("confirmed"));
    let taps: Vec<_> = fake
        .actions()
        .into_iter()
        .filter(|a| a.name == "tap")
        .collect();
    assert_eq!(taps.len(), 2);
    assert_eq!(taps[0].args, taps[1].args);
}

#[test]
fn diff_snapshot_reports_changes_and_replaces_observation() {
    let (mut server, fake, _) = server_with(Policy::default());
    let first = structured(&call(&mut server, "snapshot", json!({})));
    let first_id = first["observation_id"].as_str().unwrap().to_string();
    let mut tree = fake.find_node("@e1").unwrap();
    tree.children.pop();
    tree.children[0].text = Some("Send".into());
    fake.set_control_tree(tree);
    let diff = structured(&call(&mut server, "diff_snapshot", json!({})));
    assert_ne!(diff["observation_id"], json!(first_id));
    assert_eq!(diff["removed"], json!(["@e4"]));
    assert_eq!(diff["changed"], json!(["@e2"]));
    assert_eq!(diff["added"], json!([]));
    let stale = call(
        &mut server,
        "get",
        json!({ "target": { "observation_id": first_id, "ref": "@e2" }, "field": "text" }),
    );
    assert_eq!(error_code(&stale), "STALE_OBSERVATION");
}

#[test]
fn logcat_filter_and_orientation_are_validated_before_the_shell() {
    let (mut server, fake, _) = server_with(profile(Profile::Privileged));
    let bad = call(&mut server, "logcat", json!({ "filter": "Tag:D; reboot" }));
    assert_eq!(bad["error"]["code"], json!(-32602));
    let ok = structured(&call(
        &mut server,
        "logcat",
        json!({ "lines": 5, "filter": "MyTag:D *:S" }),
    ));
    assert!(ok["output"]
        .as_str()
        .unwrap()
        .contains("logcat -d -t 5 MyTag:D *:S"));

    let turned = structured(&call(
        &mut server,
        "set_orientation",
        json!({ "orientation": "landscape" }),
    ));
    assert_eq!(turned["status"], json!("confirmed"));
    let last = fake.actions().last().unwrap().clone();
    assert_eq!(last.name, "shell");
    assert!(last.args[0].contains("user_rotation 1"));
    let bad = call(
        &mut server,
        "set_orientation",
        json!({ "orientation": "sideways" }),
    );
    assert_eq!(bad["error"]["code"], json!(-32602));
}

fn list_row_tree() -> crate::device::ControlNode {
    use crate::device::{ControlNode, Rect};
    let leaf = |r: &str, class: &str, text: Option<&str>, clickable: bool, y: i32| ControlNode {
        r#ref: r.into(),
        class: Some(class.into()),
        text: text.map(str::to_string),
        resource_id: None,
        content_desc: None,
        bounds: Some(Rect {
            x: 0,
            y,
            w: 1080,
            h: 100,
        }),
        clickable,
        enabled: true,
        visible: true,
        checked: None,
        children: vec![],
    };
    let mut row = leaf("@e2", "android.widget.FrameLayout", None, true, 100);
    row.children = vec![
        leaf(
            "@e3",
            "android.widget.TextView",
            Some("蓝牙 AVRCP 版本"),
            false,
            100,
        ),
        leaf(
            "@e4",
            "android.widget.TextView",
            Some("开发者选项"),
            false,
            150,
        ),
    ];
    let mut field = leaf("@e5", "EditText", Some("信号测试"), true, 300);
    field.resource_id = Some("com.example:id/search".into());
    let mut root = leaf("@e1", "android.widget.FrameLayout", None, false, 0);
    root.children = vec![row, field];
    root
}

#[test]
fn unnamed_clickable_rows_get_aggregated_labels() {
    let (mut server, fake, _) = server_with(Policy::default());
    fake.set_control_tree(list_row_tree());
    let snap = structured(&call(
        &mut server,
        "snapshot",
        json!({ "interactive_only": true }),
    ));
    let row = snap["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["ref"] == "@e2")
        .unwrap();
    assert_eq!(row["name"], Value::Null);
    assert_eq!(row["label"], json!("蓝牙 AVRCP 版本 / 开发者选项"));
    let hit = structured(&call(&mut server, "wait_for", json!({ "text": "AVRCP" })));
    assert_eq!(hit["ref"], json!("@e2"));
}

#[test]
fn send_text_clears_existing_text_and_verifies_equality() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    fake.set_control_tree(list_row_tree());
    let out = structured(&call(
        &mut server,
        "send_text",
        json!({ "text": "蓝牙", "target": { "locator": { "resource_id": "com.example:id/search" } } }),
    ));
    assert_eq!(out["verified"], json!(true), "{out}");
    assert_eq!(out["cleared_chars"], json!(4));
    let actions = fake.actions();
    let clear = actions.iter().find(|a| a.name == "shell").unwrap();
    assert_eq!(clear.args[0], "input keyevent 123 67 67 67 67");
    let send_index = actions.iter().position(|a| a.name == "send_text").unwrap();
    let clear_index = actions.iter().position(|a| a.name == "shell").unwrap();
    assert!(clear_index < send_index, "clear must precede typing");

    let bad = call(
        &mut server,
        "send_text",
        json!({ "text": "x", "clear": true }),
    );
    assert_eq!(bad["error"]["code"], json!(-32602));
}

#[test]
fn send_text_without_clear_verifies_suffix_only() {
    let (mut server, fake, _) = server_with(profile(Profile::Interact));
    fake.set_control_tree(list_row_tree());
    // The fake replaces the field text, so an appended expectation fails
    // unless clear is false and the field ends with the sent text.
    let out = structured(&call(
        &mut server,
        "send_text",
        json!({ "text": "蓝牙", "clear": false, "target": { "locator": { "resource_id": "com.example:id/search" } } }),
    ));
    assert_eq!(out["verified"], json!(true), "{out}");
    assert_eq!(out["cleared_chars"], json!(0));
    // The only shell call is the IME record; no clearing keyevents were sent.
    assert!(fake
        .actions()
        .iter()
        .all(|a| a.name != "shell" || !a.args[0].starts_with("input keyevent")));
}
