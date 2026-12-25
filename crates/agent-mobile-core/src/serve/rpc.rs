//! HTTP RPC for CLI verbs against the daemon-held Device.

use super::AppState;
use crate::cli::{
    run_batch_command, run_devices_json, run_diff_snapshot, run_drag, run_get_from_snapshot,
    run_install, run_is_from_snapshot, run_long_click, run_long_click_from_snapshot, run_pull,
    run_push, run_screenshot, run_send_key, run_send_text, run_shell, run_start_app, run_stop_app,
    run_stream, run_swipe, run_tap, run_tap_from_snapshot, run_uninstall,
};
use crate::device::Device;
use crate::json_out::{json_device_err, json_err, json_ok};
use crate::snapshot::{build_snapshot, snapshot_to_json, SnapshotData};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub verb: String,
    #[serde(default)]
    pub params: Value,
}

fn capture_snapshot(state: &AppState, device: &dyn Device) -> Value {
    let before = device.foreground_scope();
    match device.get_control_tree() {
        Ok(tree) => {
            let snapshot = build_snapshot(tree);
            let mut value = snapshot_to_json(&snapshot);
            // Optional native provenance is never guessed from tree labels. If
            // unavailable, deterministic CLI snapshots still work; clients can
            // require provenance before autonomous input.
            match (before, device.foreground_scope()) {
                (Ok(Some(before)), Ok(Some(after))) => {
                    if before != after {
                        return json_err("foreground changed during snapshot; observe again");
                    }
                    value["foreground"] = json!(after);
                }
                (Err(error), _) | (_, Err(error)) => {
                    // Surface the reason so the host can report missing evidence
                    // instead of a generic policy denial.
                    value["foreground_error"] = json!(error.to_string());
                }
                _ => {}
            }
            *state.last_snapshot.lock() = Some(snapshot);
            json_ok(value)
        }
        Err(error) => json_err(error.to_string()),
    }
}

fn cached_snapshot(state: &AppState) -> Result<SnapshotData, Value> {
    state.last_snapshot.lock().clone().ok_or_else(|| {
        json_err("no cached snapshot for this session; run snapshot before using a ref")
    })
}

fn is_ref_target(target: &str) -> bool {
    target.strip_prefix('@').is_some_and(|value| {
        value.strip_prefix('e').is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

/// Refresh one cached ref from the current tree by stable identity. This keeps
/// the ref name stable while ensuring reads and actions use current properties
/// and bounds instead of accidentally reusing the same numeric index.
fn current_snapshot_for_ref(
    state: &AppState,
    device: &dyn Device,
    target: &str,
) -> Result<SnapshotData, Value> {
    let mut cached = cached_snapshot(state)?;
    let key = target.trim_start_matches('@');
    let old = cached
        .refs
        .get(key)
        .cloned()
        .ok_or_else(|| json_err(format!("unknown ref {target}; run snapshot again")))?;
    let tree = device
        .get_control_tree()
        .map_err(|error| json_err(error.to_string()))?;
    let current = build_snapshot(tree);
    let mut candidates: Vec<_> = current
        .refs
        .iter()
        .filter(|(_, candidate)| {
            if let Some(resource_id) = old.resource_id.as_deref() {
                return candidate.resource_id.as_deref() == Some(resource_id);
            }
            candidate.role == old.role && candidate.name == old.name
        })
        .collect();
    if candidates.len() > 1 && old.bounds.is_some() {
        candidates.retain(|(_, candidate)| candidate.bounds == old.bounds);
    }
    // A button may be several nested ones of the same size, and a tap hits the same point in each of them.
    let are_twins = old.bounds.is_some()
        && candidates
            .iter()
            .all(|(_, candidate)| candidate.role == old.role && candidate.name == old.name);
    let same_ref = candidates.iter().find(|(other, _)| *other == key);
    let fresh = match (candidates.as_slice(), same_ref) {
        ([(_, only)], _) => (*only).clone(),
        ([_, ..], Some((_, twin))) | ([(_, twin), ..], None) if are_twins => (*twin).clone(),
        ([], _) => {
            return Err(json_err(format!(
                "ref {target} is no longer present; run snapshot again"
            )))
        }
        _ => {
            return Err(json_err(format!(
                "ref {target} is ambiguous in the current tree; run snapshot again"
            )))
        }
    };
    if fresh.role != old.role || fresh.name != old.name || fresh.resource_id != old.resource_id {
        return Err(json_err(format!(
            "ref {target} belongs to a changed control; run snapshot again"
        )));
    }
    cached.refs.insert(key.to_string(), fresh);
    Ok(cached)
}

fn execute_batch_with_session(
    state: &AppState,
    device: &dyn Device,
    commands: &[Vec<String>],
    bail: bool,
) -> Value {
    let mut results = Vec::new();
    let mut any_failed = false;
    for args in commands {
        let command = args
            .first()
            .map(|value| value.replace('-', "_"))
            .unwrap_or_default();
        let result = match command.as_str() {
            "snapshot" | "get_control_tree" => capture_snapshot(state, device),
            "tap" if args.len() >= 2 => execute_rpc(
                state,
                RpcRequest {
                    verb: "tap".into(),
                    params: json!({"target": args[1]}),
                },
            ),
            "long_click" if args.len() >= 2 => match args.get(2) {
                Some(raw) => match raw.parse::<u64>() {
                    Ok(duration_ms) => execute_rpc(
                        state,
                        RpcRequest {
                            verb: "long_click".into(),
                            params: json!({"target": args[1], "duration_ms": duration_ms}),
                        },
                    ),
                    Err(_) => json_err(format!("invalid duration_ms: {raw}")),
                },
                None => execute_rpc(
                    state,
                    RpcRequest {
                        verb: "long_click".into(),
                        params: json!({"target": args[1], "duration_ms": 500}),
                    },
                ),
            },
            "is" if args.len() >= 3 => execute_rpc(
                state,
                RpcRequest {
                    verb: "is".into(),
                    params: json!({"property": args[1], "target": args[2]}),
                },
            ),
            "get" if args.len() >= 3 => execute_rpc(
                state,
                RpcRequest {
                    verb: "get".into(),
                    params: json!({"field": args[1], "target": args[2]}),
                },
            ),
            "stream" if args.len() >= 2 => execute_rpc(
                state,
                RpcRequest {
                    verb: "stream".into(),
                    params: json!({"action": args[1]}),
                },
            ),
            _ => run_batch_command(device, args),
        };
        let success = result
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        any_failed |= !success;
        results.push(result);
        if bail && !success {
            break;
        }
    }
    let count = results.len();
    let data = json!({"results": results, "count": count});
    if any_failed {
        json!({
            "success": false,
            "error": "one or more batch commands failed",
            "data": data,
        })
    } else {
        json_ok(data)
    }
}

/// Execute a verb on the daemon's shared device.
pub fn execute_rpc(state: &AppState, req: RpcRequest) -> Value {
    let verb = req.verb.as_str();
    let p = &req.params;

    // Lifecycle and discovery commands do not require an attached device.
    if verb == "close" {
        return json_ok(json!({"closed": true, "session": state.session}));
    }
    // The authenticated HTTP RPC handler holds command_lock around this read,
    // ordering it after in-flight input and disconnected-owner cleanup. It never
    // releases a pointer or claims that reopening a socket did so.
    if verb == "input_quiescence" {
        return json_ok(json!({"quiescent": state.pending_gesture.lock().is_none()}));
    }
    if verb == "devices" {
        return run_devices_json();
    }

    let device = match state.ensure_device() {
        Ok(d) => d,
        Err(e) => return json_err(e),
    };

    match verb {
        "snapshot" | "get_control_tree" => capture_snapshot(state, device.as_ref()),
        "tap" => {
            let target = p.get("target").and_then(|v| v.as_str()).unwrap_or("");
            if is_ref_target(target) {
                match current_snapshot_for_ref(state, device.as_ref(), target) {
                    Ok(snapshot) => run_tap_from_snapshot(device.as_ref(), &snapshot, target),
                    Err(error) => error,
                }
            } else {
                run_tap(device.as_ref(), target)
            }
        }
        "long_click" => {
            let target = p.get("target").and_then(|v| v.as_str()).unwrap_or("");
            let duration_ms = p.get("duration_ms").and_then(|v| v.as_u64()).unwrap_or(500);
            if is_ref_target(target) {
                match current_snapshot_for_ref(state, device.as_ref(), target) {
                    Ok(snapshot) => run_long_click_from_snapshot(
                        device.as_ref(),
                        &snapshot,
                        target,
                        duration_ms,
                    ),
                    Err(error) => error,
                }
            } else {
                run_long_click(device.as_ref(), target, duration_ms)
            }
        }
        "swipe" => {
            let x1 = p.get("x1").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y1 = p.get("y1").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let x2 = p.get("x2").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y2 = p.get("y2").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let duration_ms = p.get("duration_ms").and_then(|v| v.as_u64()).unwrap_or(300);
            run_swipe(device.as_ref(), x1, y1, x2, y2, duration_ms)
        }
        "drag" => {
            let x1 = p.get("x1").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y1 = p.get("y1").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let x2 = p.get("x2").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y2 = p.get("y2").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let duration_ms = p.get("duration_ms").and_then(|v| v.as_u64()).unwrap_or(300);
            run_drag(device.as_ref(), x1, y1, x2, y2, duration_ms)
        }
        "send_text" => {
            let text = p.get("text").and_then(|v| v.as_str()).unwrap_or("");
            run_send_text(device.as_ref(), text)
        }
        "send_key" => {
            let key = p.get("key").and_then(|v| v.as_str()).unwrap_or("");
            run_send_key(device.as_ref(), key)
        }
        "screenshot" => {
            let path = p.get("path").and_then(|v| v.as_str()).unwrap_or("");
            match p.get("max_size").and_then(Value::as_u64) {
                Some(max_size) if max_size > 0 => {
                    match device.screenshot_scaled(path, max_size.min(u32::MAX as u64) as u32) {
                        Ok(s) => {
                            json_ok(json!({ "path": s.path, "width": s.width, "height": s.height }))
                        }
                        Err(e) => json_err(e.to_string()),
                    }
                }
                _ => run_screenshot(device.as_ref(), path),
            }
        }
        "start_app" => {
            let package = p.get("package").and_then(|v| v.as_str()).unwrap_or("");
            run_start_app(device.as_ref(), package)
        }
        "stop_app" => {
            let package = p.get("package").and_then(|v| v.as_str()).unwrap_or("");
            run_stop_app(device.as_ref(), package)
        }
        "install" => {
            let path = p.get("path").and_then(|v| v.as_str()).unwrap_or("");
            run_install(device.as_ref(), path)
        }
        "uninstall" => {
            let package = p.get("package").and_then(|v| v.as_str()).unwrap_or("");
            run_uninstall(device.as_ref(), package)
        }
        "shell" => {
            let command = p.get("command").and_then(|v| v.as_str()).unwrap_or("");
            run_shell(device.as_ref(), command)
        }
        "push" => {
            let local = p.get("local").and_then(|v| v.as_str()).unwrap_or("");
            let remote = p.get("remote").and_then(|v| v.as_str()).unwrap_or("");
            run_push(device.as_ref(), local, remote)
        }
        "pull" => {
            let remote = p.get("remote").and_then(|v| v.as_str()).unwrap_or("");
            let local = p.get("local").and_then(|v| v.as_str()).unwrap_or("");
            run_pull(device.as_ref(), remote, local)
        }
        "is" => {
            let property = p.get("property").and_then(|v| v.as_str()).unwrap_or("");
            let target = p.get("target").and_then(|v| v.as_str()).unwrap_or("");
            if !is_ref_target(target) {
                json_err("is requires an @eN ref from snapshot")
            } else {
                match current_snapshot_for_ref(state, device.as_ref(), target) {
                    Ok(snapshot) => run_is_from_snapshot(&snapshot, property, target),
                    Err(error) => error,
                }
            }
        }
        "get" => {
            let field = p.get("field").and_then(|v| v.as_str()).unwrap_or("");
            let target = p.get("target").and_then(|v| v.as_str()).unwrap_or("");
            if !is_ref_target(target) {
                json_err("get requires an @eN ref from snapshot")
            } else {
                match current_snapshot_for_ref(state, device.as_ref(), target) {
                    Ok(snapshot) => run_get_from_snapshot(&snapshot, field, target),
                    Err(error) => error,
                }
            }
        }
        "diff_snapshot" => {
            let baseline = p.get("baseline").cloned();
            let result = run_diff_snapshot(device.as_ref(), baseline.as_ref());
            if let Some(current) = result.get("data").and_then(|data| data.get("current")) {
                if let Ok(snapshot) = serde_json::from_value::<SnapshotData>(current.clone()) {
                    *state.last_snapshot.lock() = Some(snapshot);
                }
            }
            result
        }
        "stream" => {
            let action = p.get("action").and_then(|v| v.as_str()).unwrap_or("status");
            // The API worker holds `command_lock`, which is also used when a
            // viewer producer detaches. Clearing explicit ownership must not
            // stop a stream that a live H.264 viewer still owns.
            let result = if action == "disable" && state.video_modes().1 {
                json_ok(json!({ "stream": "disabled" }))
            } else {
                run_stream(device.as_ref(), action)
            };
            if result.get("success").and_then(Value::as_bool) == Some(true) {
                match action {
                    "enable" => state
                        .explicit_stream_enabled
                        .store(true, std::sync::atomic::Ordering::SeqCst),
                    "disable" => state
                        .explicit_stream_enabled
                        .store(false, std::sync::atomic::Ordering::SeqCst),
                    _ => {}
                }
            }
            result
        }
        "batch" => {
            let commands: Vec<Vec<String>> = p
                .get("commands")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let bail = p.get("bail").and_then(|v| v.as_bool()).unwrap_or(false);
            execute_batch_with_session(state, device.as_ref(), &commands, bail)
        }
        "ping" => {
            if let Err(error) = device.ensure_ready() {
                return json_device_err(&error);
            }
            json!({
                "success": true,
                "data": {
                    "pong": true,
                    "command_count": state.command_count.load(std::sync::atomic::Ordering::SeqCst),
                    "device_serial": device.serial(),
                }
            })
        }
        other => json_err(format!("unknown rpc verb: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{ControlNode, FakeDevice, Rect};
    use std::sync::Arc;

    fn shifting_tree(reversed: bool) -> ControlNode {
        let node = |name: &str, x: i32| ControlNode {
            r#ref: String::new(),
            class: Some("Button".into()),
            text: Some(name.into()),
            resource_id: None,
            content_desc: None,
            bounds: Some(Rect {
                x,
                y: 20,
                w: 100,
                h: 40,
            }),
            clickable: true,
            enabled: true,
            visible: true,
            checked: None,
            children: vec![],
        };
        let mut children = vec![node("first", 100), node("second", 700)];
        if reversed {
            children.reverse();
        }
        ControlNode {
            r#ref: String::new(),
            class: Some("Root".into()),
            text: None,
            resource_id: None,
            content_desc: None,
            bounds: None,
            clickable: false,
            enabled: true,
            visible: true,
            checked: None,
            children,
        }
    }

    #[test]
    fn input_quiescence_requires_the_owned_manual_gesture_to_end() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let read = || {
            execute_rpc(
                &state,
                RpcRequest {
                    verb: "input_quiescence".into(),
                    params: json!({}),
                },
            )
        };
        assert_eq!(read()["data"]["quiescent"], true);
        let down = super::super::control::handle_control_text(
            &state,
            r#"{"type":"touch_down","x":10,"y":20}"#,
        );
        assert_eq!(down["ok"], true);
        assert_eq!(read()["data"]["quiescent"], false);
        let cancel = super::super::control::handle_control_text(
            &state,
            r#"{"type":"touch_cancel","x":10,"y":20}"#,
        );
        assert_eq!(cancel["ok"], true);
        assert_eq!(read()["data"]["quiescent"], true);
    }

    #[test]
    fn rpc_tap_on_fake_device() {
        // serial "fake-*" selects FakeDevice without mutating process-wide env (avoids test races).
        let state = AppState::new(0, Some("fake-device-001".into()));
        let snapshot = execute_rpc(
            &state,
            RpcRequest {
                verb: "snapshot".into(),
                params: json!({}),
            },
        );
        assert_eq!(snapshot["success"], true, "{snapshot}");
        let r1 = execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "@e2"}),
            },
        );
        assert_eq!(r1["success"], true, "{r1}");
        let r2 = execute_rpc(
            &state,
            RpcRequest {
                verb: "ping".into(),
                params: json!({}),
            },
        );
        assert_eq!(r2["success"], true, "{r2}");
        assert_eq!(r2["data"]["device_serial"], "fake-device-001");
        assert!(state.device.lock().is_some());
    }

    #[test]
    fn stream_rpc_tracks_explicit_intent_separately_from_viewers() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let enable = execute_rpc(
            &state,
            RpcRequest {
                verb: "stream".into(),
                params: json!({"action": "enable"}),
            },
        );
        assert_eq!(enable["success"], true, "{enable}");
        assert!(state
            .explicit_stream_enabled
            .load(std::sync::atomic::Ordering::SeqCst));

        let disable = execute_rpc(
            &state,
            RpcRequest {
                verb: "stream".into(),
                params: json!({"action": "disable"}),
            },
        );
        assert_eq!(disable["success"], true, "{disable}");
        assert!(!state
            .explicit_stream_enabled
            .load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn batch_stream_rpc_tracks_explicit_intent_separately_from_viewers() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let enable = execute_rpc(
            &state,
            RpcRequest {
                verb: "batch".into(),
                params: json!({"commands": [["stream", "enable"]], "bail": true}),
            },
        );
        assert_eq!(enable["success"], true, "{enable}");
        assert!(state
            .explicit_stream_enabled
            .load(std::sync::atomic::Ordering::SeqCst));

        let disable = execute_rpc(
            &state,
            RpcRequest {
                verb: "batch".into(),
                params: json!({"commands": [["stream", "disable"]], "bail": true}),
            },
        );
        assert_eq!(disable["success"], true, "{disable}");
        assert!(!state
            .explicit_stream_enabled
            .load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn disabling_explicit_stream_preserves_a_live_viewer_stream() {
        let fake = FakeDevice::default();
        fake.stream_start().unwrap();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(Arc::new(fake.clone()));
        state
            .explicit_stream_enabled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let viewer = state.begin_video_producer();
        state.set_video_mode(viewer, super::super::VideoMode::H264);

        let disable = execute_rpc(
            &state,
            RpcRequest {
                verb: "stream".into(),
                params: json!({"action": "disable"}),
            },
        );

        assert_eq!(disable["success"], true, "{disable}");
        assert!(!state
            .explicit_stream_enabled
            .load(std::sync::atomic::Ordering::SeqCst));
        assert!(fake.stream_enabled());
        assert!(!fake
            .actions()
            .iter()
            .any(|action| action.name == "stream_stop"));
    }

    #[test]
    fn ref_actions_require_a_snapshot_but_coordinates_do_not() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let stale_ref = execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "@e2"}),
            },
        );
        assert_eq!(stale_ref["success"], false, "{stale_ref}");
        assert!(stale_ref["error"]
            .as_str()
            .unwrap_or_default()
            .contains("run snapshot"));

        let coordinate = execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "10,20"}),
            },
        );
        assert_eq!(coordinate["success"], true, "{coordinate}");
    }

    #[test]
    fn changed_tree_invalidates_cached_refs_until_the_next_snapshot() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        assert_eq!(
            execute_rpc(
                &state,
                RpcRequest {
                    verb: "snapshot".into(),
                    params: json!({}),
                },
            )["success"],
            true
        );
        assert_eq!(
            execute_rpc(
                &state,
                RpcRequest {
                    verb: "send_text".into(),
                    params: json!({"text": "changed@example.com"}),
                },
            )["success"],
            true
        );

        let current = execute_rpc(
            &state,
            RpcRequest {
                verb: "get".into(),
                params: json!({"field": "text", "target": "@e3"}),
            },
        );
        assert_eq!(current["success"], false, "{current}");
        assert!(current["error"]
            .as_str()
            .unwrap_or_default()
            .contains("run snapshot again"));

        let refreshed = execute_rpc(
            &state,
            RpcRequest {
                verb: "snapshot".into(),
                params: json!({}),
            },
        );
        assert_eq!(refreshed["success"], true, "{refreshed}");
        let current = execute_rpc(
            &state,
            RpcRequest {
                verb: "get".into(),
                params: json!({"field": "text", "target": "@e3"}),
            },
        );
        assert_eq!(current["data"]["value"], "changed@example.com");
    }

    #[test]
    fn stale_ref_cannot_target_a_replacement_control_at_the_same_bounds() {
        let fake = FakeDevice::default();
        let mut original = shifting_tree(false);
        original.children[0].text = Some("Delete".into());
        original.children[0].resource_id = Some("com.example:id/action".into());
        fake.set_control_tree(original.clone());
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(Arc::new(fake.clone()));

        let snapshot = execute_rpc(
            &state,
            RpcRequest {
                verb: "snapshot".into(),
                params: json!({}),
            },
        );
        assert_eq!(snapshot["data"]["refs"]["e2"]["name"], "Delete");

        let mut replacement = original;
        replacement.children[0].text = Some("Confirm".into());
        fake.set_control_tree(replacement);
        let tap = execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "@e2"}),
            },
        );

        assert_eq!(tap["success"], false, "{tap}");
        assert!(tap["error"]
            .as_str()
            .unwrap_or_default()
            .contains("run snapshot again"));
        assert!(!fake.actions().iter().any(|action| action.name == "tap"));
    }

    /// A button of React Native: several nested ones that are the same.
    fn nested_twins(checked: [bool; 3]) -> ControlNode {
        let mut root = shifting_tree(false);
        let mut button = root.children[0].clone();
        button.text = Some("Login".into());
        let twins = checked.map(|checked| ControlNode {
            checked: Some(checked),
            ..button.clone()
        });
        let nest = |inside: ControlNode, mut around: ControlNode| {
            around.children = vec![inside];
            around
        };
        let nested = twins.into_iter().rev().reduce(nest).unwrap();
        root.children[0] = nested;
        root
    }

    #[test]
    fn a_control_inside_one_that_looks_the_same_can_be_used() {
        let fake = FakeDevice::default();
        fake.set_control_tree(nested_twins([false, true, false]));
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(Arc::new(fake.clone()));
        let ask = |verb: &str, params: Value| {
            let verb = verb.into();
            execute_rpc(&state, RpcRequest { verb, params })
        };
        let snapshot = ask("snapshot", json!({}));
        assert_eq!(snapshot["data"]["refs"]["e4"]["name"], "Login");
        for (target, checked) in [("@e2", false), ("@e3", true), ("@e4", false)] {
            let read = ask("is", json!({"property": "checked", "target": target}));
            assert_eq!(read["data"]["value"], checked, "{target}: {read}");
            let tap = ask("tap", json!({"target": target}));
            assert_eq!(tap["success"], true, "{tap}");
        }
        let actions = fake.actions();
        assert_eq!(
            actions.iter().filter(|action| action.name == "tap").count(),
            3
        );

        // Of two that are not the same nobody knows which one is meant.
        let mut other = nested_twins([false, true, false]);
        for (button, name) in [(0, "Login"), (1, "Pay")] {
            other.children[button].text = Some(name.into());
            other.children[button].children.clear();
            other.children[button].bounds = None;
            other.children[button].resource_id = Some("com.example:id/action".into());
        }
        fake.set_control_tree(other);
        ask("snapshot", json!({}));
        let tap = ask("tap", json!({"target": "@e2"}));
        assert!(
            tap["error"].as_str().unwrap().contains("ambiguous"),
            "{tap}"
        );
    }

    #[test]
    fn unrelated_control_changes_do_not_invalidate_a_stable_ref() {
        let fake = FakeDevice::default();
        let mut original = shifting_tree(false);
        original.children[0].resource_id = Some("com.example:id/submit".into());
        original.children[1].resource_id = Some("com.example:id/input".into());
        fake.set_control_tree(original.clone());
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(Arc::new(fake.clone()));

        let snapshot = execute_rpc(
            &state,
            RpcRequest {
                verb: "snapshot".into(),
                params: json!({}),
            },
        );
        assert_eq!(snapshot["data"]["refs"]["e2"]["name"], "first");

        let mut changed = original;
        changed.children[1].text = Some("independently changed".into());
        fake.set_control_tree(changed);
        let tap = execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "@e2"}),
            },
        );

        assert_eq!(tap["success"], true, "{tap}");
        assert!(fake.actions().iter().any(|action| action.name == "tap"));
    }

    #[test]
    fn ref_actions_use_the_last_snapshot_even_if_tree_order_changes() {
        let fake = FakeDevice::default();
        fake.set_control_tree(shifting_tree(false));
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(Arc::new(fake.clone()));

        let snapshot = execute_rpc(
            &state,
            RpcRequest {
                verb: "snapshot".into(),
                params: json!({}),
            },
        );
        assert_eq!(snapshot["data"]["refs"]["e2"]["name"], "first");

        fake.set_control_tree(shifting_tree(true));
        let tap = execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "@e2"}),
            },
        );
        assert_eq!(tap["success"], true, "{tap}");
        let action = fake
            .actions()
            .into_iter()
            .rev()
            .find(|action| action.name == "tap")
            .unwrap();
        assert_eq!(action.args, ["150", "40"]);
    }

    #[test]
    fn snapshot_inside_batch_populates_the_session_ref_cache() {
        let fake = FakeDevice::default();
        fake.set_control_tree(shifting_tree(false));
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(Arc::new(fake.clone()));

        let batch = execute_rpc(
            &state,
            RpcRequest {
                verb: "batch".into(),
                params: json!({"commands": [["snapshot"]], "bail": true}),
            },
        );
        assert_eq!(batch["success"], true, "{batch}");

        fake.set_control_tree(shifting_tree(true));
        execute_rpc(
            &state,
            RpcRequest {
                verb: "tap".into(),
                params: json!({"target": "@e2"}),
            },
        );
        let action = fake
            .actions()
            .into_iter()
            .rev()
            .find(|action| action.name == "tap")
            .unwrap();
        assert_eq!(action.args, ["150", "40"]);
    }
}
