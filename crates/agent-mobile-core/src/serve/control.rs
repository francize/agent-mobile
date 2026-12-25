//! Neutral control WebSocket: reverse control, control tree, inspect.
//!
//! Pointer samples are held until release and sent as one coarse gesture
//! through `Device` (ADB `input` on Android, the XCTest Runner on iOS).
//!
//! Inspect ON pauses reverse control.

use super::{AppState, TreeMode};
use crate::adb::AdbClient;
use crate::cli::{run_snapshot, use_fake_device};
use crate::device::{
    ensure_webview_debug_and_list_tabs, find_webview_containers, snapshot_webview, Platform, Rect,
};
use crate::snapshot::{build_snapshot, snapshot_to_json};
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Default, Clone)]
pub struct ControlState {
    pub last_action: Option<String>,
    pub action_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMsg {
    /// Continuous touch stream. Coords are **device pixels**.
    TouchDown {
        x: i32,
        y: i32,
    },
    TouchMove {
        x: i32,
        y: i32,
    },
    TouchUp {
        x: i32,
        y: i32,
    },
    TouchCancel {
        x: i32,
        y: i32,
    },
    Tap {
        x: i32,
        y: i32,
    },
    LongClick {
        x: i32,
        y: i32,
        #[serde(default = "default_dur")]
        duration_ms: u64,
    },
    Swipe {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[serde(default = "default_dur")]
        duration_ms: u64,
    },
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[serde(default = "default_dur")]
        duration_ms: u64,
    },
    SendText {
        text: String,
    },
    SendKey {
        key: String,
    },
    #[serde(rename = "get_control_tree")]
    FetchControlTree,
    /// IDE-like driver type: accessibility | webview
    SetTreeMode {
        mode: String,
    },
    ListWebviewTabs,
    ListWebviewContainers,
    SetWebviewTab {
        tab_id: String,
    },
    SetWebviewContainer {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        #[serde(default)]
        r#ref: Option<String>,
    },
    InspectOn,
    InspectOff,
    Ping,
}

#[derive(Debug, Clone, Deserialize)]
struct ControlRequestEnvelope {
    id: u64,
    device_serial: String,
    event: ControlMsg,
}

fn default_dur() -> u64 {
    300
}

pub async fn handle_control_socket(socket: WebSocket, state: AppState) {
    let owner = state.begin_control_client();
    let (mut sender, mut receiver) = socket.split();
    // Fresh UI session: clear stuck inspect from prior clients so reverse control works.
    *state.inspect_on.lock() = false;
    *state.reverse_control_paused.lock() = false;
    state.touch();

    let (dw, dh) = state.device_size();
    let _ = sender
        .send(Message::Text(
            json!({
                "type": "hello",
                "service": "agent-mobile-control",
                "inspect_on": false,
                "reverse_control_paused": false,
                "device_serial": state.serial(),
                "device_size": {"w": dw, "h": dh},
                "tree_mode": state.tree_mode.lock().as_str(),
            })
            .to_string()
            .into(),
        ))
        .await;

    while let Some(Ok(msg)) = receiver.next().await {
        match msg {
            Message::Text(t) => {
                state.touch();
                let worker_state = state.clone();
                let text = t.to_string();
                let reply = tokio::task::spawn_blocking(move || {
                    handle_control_wire_text_for_owner(&worker_state, &text, owner)
                })
                .await
                .unwrap_or_else(|error| {
                    json!({"ok": false, "error": format!("control worker failed: {error}")})
                });
                if sender
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    release_touch_for_disconnected_client(&state, owner);
}

#[cfg(test)]
pub fn handle_control_text(state: &AppState, text: &str) -> Value {
    handle_control_text_for_owner(state, text, 0)
}

fn handle_control_text_for_owner(state: &AppState, text: &str, owner: u64) -> Value {
    let _command_guard = state.command_lock.lock();
    let msg: Result<ControlMsg, _> = serde_json::from_str(text);
    let msg = match msg {
        Ok(m) => m,
        Err(e) => {
            if text.trim() == "ping" {
                return json!({"type":"pong"});
            }
            return json!({"ok": false, "error": format!("bad control message: {e}")});
        }
    };

    handle_control_msg_for_owner(state, msg, owner)
}

#[cfg(test)]
fn handle_control_wire_text(state: &AppState, text: &str) -> Value {
    handle_control_wire_text_for_owner(state, text, 0)
}

fn handle_control_wire_text_for_owner(state: &AppState, text: &str, owner: u64) -> Value {
    let value: Result<Value, _> = serde_json::from_str(text);
    let request_id = value
        .as_ref()
        .ok()
        .and_then(|value| value.get("id"))
        .and_then(Value::as_u64);
    if request_id.is_none() {
        return handle_control_text_for_owner(state, text, owner);
    }

    let request: ControlRequestEnvelope = match serde_json::from_str(text) {
        Ok(request) => request,
        Err(error) => {
            return json!({
                "ok": false,
                "request_id": request_id,
                "error": format!("bad correlated control message: {error}"),
            });
        }
    };

    let _command_guard = state.command_lock.lock();
    if state.serial().as_deref() != Some(request.device_serial.as_str()) {
        return json!({
            "ok": false,
            "request_id": request.id,
            "error": "control request targeted a different device",
        });
    }

    let mut reply = handle_control_msg_for_owner(state, request.event, owner);
    match &mut reply {
        Value::Object(object) => {
            object
                .entry("ok".to_string())
                .or_insert_with(|| Value::Bool(true));
            object.insert("request_id".to_string(), Value::from(request.id));
            reply
        }
        value => json!({
            "ok": true,
            "request_id": request.id,
            "data": value,
        }),
    }
}

fn handle_control_msg_for_owner(state: &AppState, msg: ControlMsg, owner: u64) -> Value {
    match msg {
        ControlMsg::InspectOn => {
            *state.inspect_on.lock() = true;
            *state.reverse_control_paused.lock() = true;
            json!({"ok": true, "type": "inspect_on", "reverse_control_paused": true})
        }
        ControlMsg::InspectOff => {
            *state.inspect_on.lock() = false;
            *state.reverse_control_paused.lock() = false;
            json!({"ok": true, "type": "inspect_off", "reverse_control_paused": false})
        }
        ControlMsg::Ping => json!({"type":"pong"}),
        ControlMsg::SetTreeMode { mode } => {
            let m = TreeMode::parse(&mode);
            *state.tree_mode.lock() = m;
            if m == TreeMode::Accessibility {
                clear_webview_forward(state);
            }
            json!({"ok": true, "type": "tree_mode", "mode": m.as_str()})
        }
        ControlMsg::ListWebviewTabs => list_webview_tabs_msg(state),
        ControlMsg::ListWebviewContainers => list_webview_containers_msg(state),
        ControlMsg::SetWebviewTab { tab_id } => {
            *state.webview_tab_id.lock() = Some(tab_id.clone());
            json!({"ok": true, "type": "webview_tab", "tab_id": tab_id})
        }
        ControlMsg::SetWebviewContainer { x, y, w, h, r#ref } => {
            *state.webview_container.lock() = Some(Rect { x, y, w, h });
            json!({
                "ok": true,
                "type": "webview_container",
                "bounds": {"x": x, "y": y, "w": w, "h": h},
                "ref": r#ref,
            })
        }
        ControlMsg::FetchControlTree => get_control_tree_msg(state),
        other => {
            if *state.reverse_control_paused.lock() {
                return json!({
                    "ok": false,
                    "error": "reverse control paused (inspect mode)",
                    "inspect_on": true
                });
            }
            dispatch_reverse_control(state, other, owner)
        }
    }
}

fn clear_webview_forward(state: &AppState) {
    let serial = state.serial();
    if let (Some(serial), Some(port)) = (serial.as_ref(), state.webview_forward_port.lock().take())
    {
        let adb = AdbClient::default();
        let _ = adb.remove_forward(serial, port);
    }
}

fn list_webview_tabs_msg(state: &AppState) -> Value {
    let Some(serial) = state.serial() else {
        return json!({"ok": false, "error": "no device serial"});
    };
    if use_fake_device() {
        return json!({"ok": true, "type": "webview_tabs", "tabs": []});
    }
    clear_webview_forward(state);
    let adb = AdbClient::default();
    // Auto-wait / diagnose (cannot truly force-enable without inject; see ensure_webview_debug_and_list_tabs).
    match ensure_webview_debug_and_list_tabs(&adb, &serial) {
        Ok((port, sock, tabs)) => {
            *state.webview_forward_port.lock() = Some(port);
            if state.webview_tab_id.lock().is_none() {
                if let Some(t) = tabs.first() {
                    *state.webview_tab_id.lock() = Some(t.id.clone());
                }
            }
            json!({
                "ok": true,
                "type": "webview_tabs",
                "socket": sock,
                "port": port,
                "tabs": tabs,
            })
        }
        Err(e) => json!({"ok": false, "error": e, "type": "webview_tabs"}),
    }
}

fn list_webview_containers_msg(state: &AppState) -> Value {
    if use_fake_device() || state.serial().is_none() {
        return json!({"ok": true, "type": "webview_containers", "containers": []});
    }
    match state.ensure_device() {
        Ok(dev) => match dev.get_control_tree() {
            Ok(tree) => {
                let containers = find_webview_containers(&tree);
                if state.webview_container.lock().is_none() {
                    if let Some(c) = containers.first() {
                        *state.webview_container.lock() = Some(c.bounds);
                    }
                }
                json!({"ok": true, "type": "webview_containers", "containers": containers})
            }
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        },
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn get_control_tree_msg(state: &AppState) -> Value {
    let mode = *state.tree_mode.lock();
    match mode {
        TreeMode::Accessibility => {
            if use_fake_device() || state.serial().is_some() {
                match state.ensure_device() {
                    Ok(dev) => {
                        let snap = run_snapshot(dev.as_ref());
                        json!({
                            "ok": true,
                            "type": "control_tree",
                            "mode": "accessibility",
                            "data": snap.get("data"),
                        })
                    }
                    Err(e) => json!({"ok": false, "error": e}),
                }
            } else {
                json!({"ok": false, "error": "no device"})
            }
        }
        TreeMode::WebView => {
            let Some(serial) = state.serial() else {
                return json!({"ok": false, "error": "no device serial"});
            };
            if use_fake_device() {
                return json!({"ok": false, "error": "webview tree not available on fake device"});
            }
            // Ensure containers for bounds if missing
            if state.webview_container.lock().is_none() {
                let _ = list_webview_containers_msg(state);
            }
            let tab_id = state.webview_tab_id.lock().clone();
            let container = *state.webview_container.lock();
            // If no forward yet, list tabs first
            if state.webview_forward_port.lock().is_none() {
                let tabs = list_webview_tabs_msg(state);
                if tabs.get("ok") != Some(&json!(true)) {
                    return tabs;
                }
            }
            let adb = AdbClient::default();
            // Prefer existing tab; re-open tabs if needed
            let tab_id_ref = tab_id.as_deref();
            match snapshot_webview(&adb, &serial, tab_id_ref, container) {
                Ok((tree, tab, port)) => {
                    *state.webview_forward_port.lock() = Some(port);
                    *state.webview_tab_id.lock() = Some(tab.id.clone());
                    let snap = build_snapshot(tree);
                    let data = snapshot_to_json(&snap);
                    json!({
                        "ok": true,
                        "type": "control_tree",
                        "mode": "webview",
                        "tab": tab,
                        "data": data,
                    })
                }
                Err(e) => json!({
                    "ok": false,
                    "error": e,
                    "mode": "webview",
                }),
            }
        }
    }
}

fn dispatch_reverse_control(state: &AppState, msg: ControlMsg, owner: u64) -> Value {
    let action_label = format!("{msg:?}");
    let is_ios = state
        .ensure_device()
        .map(|device| device.platform() == Platform::Ios)
        .unwrap_or(false);
    let result = if is_ios {
        dispatch_ios_reverse_control(state, &msg, owner)
    } else {
        match &msg {
            ControlMsg::TouchDown { x, y } => inject_touch(state, owner, "down", *x, *y),
            ControlMsg::TouchMove { x, y } => inject_touch(state, owner, "move", *x, *y),
            ControlMsg::TouchUp { x, y } => inject_touch(state, owner, "up", *x, *y),
            ControlMsg::TouchCancel { .. } => cancel_touch(state, owner),
            ControlMsg::Tap { x, y } => inject_tap(state, *x, *y),
            ControlMsg::LongClick { x, y, duration_ms } => {
                inject_long_click(state, *x, *y, *duration_ms)
            }
            ControlMsg::Swipe {
                x1,
                y1,
                x2,
                y2,
                duration_ms,
            }
            | ControlMsg::Drag {
                x1,
                y1,
                x2,
                y2,
                duration_ms,
            } => inject_swipe(state, *x1, *y1, *x2, *y2, *duration_ms),
            ControlMsg::SendText { text } => inject_text(state, text),
            ControlMsg::SendKey { key } => inject_key(state, key),
            _ => Ok(json!({})),
        }
    };

    {
        let mut c = state.control.lock();
        c.action_count += 1;
        c.last_action = Some(action_label);
    }

    match result {
        Ok(data) => json!({
            "ok": true,
            "data": data,
            "input_path": state.input_path.lock().clone(),
        }),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IosPointerGesture {
    Tap {
        x: i32,
        y: i32,
    },
    LongPress {
        x: i32,
        y: i32,
        duration_ms: u64,
    },
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    },
}

fn classify_ios_pointer_gesture(
    start: (i32, i32),
    end: (i32, i32),
    duration_ms: u64,
) -> IosPointerGesture {
    let dx = i64::from(end.0) - i64::from(start.0);
    let dy = i64::from(end.1) - i64::from(start.1);
    let moved = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy)) >= 12_i64.pow(2);
    if moved {
        IosPointerGesture::Drag {
            x1: start.0,
            y1: start.1,
            x2: end.0,
            y2: end.1,
            duration_ms: duration_ms.clamp(50, 60_000),
        }
    } else if duration_ms >= 500 {
        IosPointerGesture::LongPress {
            x: start.0,
            y: start.1,
            duration_ms: duration_ms.min(60_000),
        }
    } else {
        IosPointerGesture::Tap {
            x: start.0,
            y: start.1,
        }
    }
}

fn dispatch_ios_reverse_control(
    state: &AppState,
    msg: &ControlMsg,
    owner: u64,
) -> Result<Value, String> {
    let device = state.ensure_device()?;
    let result = match msg {
        ControlMsg::TouchDown { x, y } => {
            track_gesture(state, owner, "down", *x, *y)?;
            json!({"touch": "down", "deferred": true, "via": "ios-runner"})
        }
        ControlMsg::TouchMove { x, y } => {
            track_gesture(state, owner, "move", *x, *y)?;
            json!({"touch": "move", "ignored": true, "via": "ios-runner"})
        }
        ControlMsg::TouchUp { x, y } => {
            track_gesture(state, owner, "up", *x, *y)?;
            let gesture = state
                .pending_gesture
                .lock()
                .take()
                .ok_or_else(|| "iOS touch has no active pointer".to_string())?;
            let duration_ms = u64::try_from(gesture.started_at.elapsed().as_millis())
                .unwrap_or(u64::MAX)
                .max(1);
            match classify_ios_pointer_gesture(gesture.start, (*x, *y), duration_ms) {
                IosPointerGesture::Tap { x, y } => {
                    device.tap(x, y).map_err(|error| error.to_string())?;
                    json!({"touch": "up", "tapped": [x, y], "via": "ios-runner"})
                }
                IosPointerGesture::LongPress { x, y, duration_ms } => {
                    device
                        .long_click(x, y, duration_ms)
                        .map_err(|error| error.to_string())?;
                    json!({"touch": "up", "long_clicked": [x, y], "duration_ms": duration_ms, "via": "ios-runner"})
                }
                IosPointerGesture::Drag {
                    x1,
                    y1,
                    x2,
                    y2,
                    duration_ms,
                } => {
                    device
                        .drag(x1, y1, x2, y2, duration_ms)
                        .map_err(|error| error.to_string())?;
                    json!({"touch": "up", "dragged": [x1, y1, x2, y2], "duration_ms": duration_ms, "via": "ios-runner"})
                }
            }
        }
        ControlMsg::TouchCancel { .. } => {
            let mut active = state.pending_gesture.lock();
            if active
                .as_ref()
                .is_some_and(|gesture| gesture.owner != owner)
            {
                return Err("touch gesture belongs to another control client".into());
            }
            active.take();
            json!({"touch": "cancel", "via": "ios-runner"})
        }
        ControlMsg::Tap { x, y } => {
            device.tap(*x, *y).map_err(|error| error.to_string())?;
            json!({"tapped": [x, y], "via": "ios-runner"})
        }
        ControlMsg::LongClick { x, y, duration_ms } => {
            device
                .long_click(*x, *y, *duration_ms)
                .map_err(|error| error.to_string())?;
            json!({"long_clicked": [x, y], "duration_ms": duration_ms, "via": "ios-runner"})
        }
        ControlMsg::Swipe {
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        }
        | ControlMsg::Drag {
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        } => {
            device
                .drag(*x1, *y1, *x2, *y2, *duration_ms)
                .map_err(|error| error.to_string())?;
            json!({"dragged": [x1, y1, x2, y2], "duration_ms": duration_ms, "via": "ios-runner"})
        }
        ControlMsg::SendText { text } => {
            device.send_text(text).map_err(|error| error.to_string())?;
            json!({"sent": text, "via": "ios-runner"})
        }
        ControlMsg::SendKey { key } => {
            device.send_key(key).map_err(|error| error.to_string())?;
            json!({"key": key, "via": "ios-runner"})
        }
        _ => json!({}),
    };
    set_path(state, "ios-runner");
    Ok(result)
}

fn set_path(state: &AppState, path: &str) {
    *state.input_path.lock() = path.into();
}

fn inject_touch(
    state: &AppState,
    owner: u64,
    phase: &str,
    x: i32,
    y: i32,
) -> Result<Value, String> {
    track_gesture(state, owner, phase, x, y)?;
    if phase != "up" {
        return Ok(json!({"touch": phase, "x": x, "y": y, "via": "deferred"}));
    }
    let gesture = state
        .pending_gesture
        .lock()
        .take()
        .ok_or_else(|| "touch gesture has no active pointer".to_string())?;
    let (x1, y1) = gesture.start;
    let elapsed = u64::try_from(gesture.started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
    if gesture.moved {
        return inject_swipe(state, x1, y1, x, y, elapsed.clamp(50, 60_000));
    }
    if elapsed >= 500 {
        return inject_long_click(state, x1, y1, elapsed.min(60_000));
    }
    inject_tap(state, x1, y1)
}

fn track_gesture(state: &AppState, owner: u64, phase: &str, x: i32, y: i32) -> Result<(), String> {
    let mut gesture = state.pending_gesture.lock();
    match phase {
        "down" => {
            if gesture.as_ref().is_some_and(|active| active.owner != owner) {
                return Err("a touch gesture is already active".to_string());
            }
            // Nothing reached the device yet, so a repeated down simply restarts.
            *gesture = Some(super::PendingGesture {
                owner,
                start: (x, y),
                started_at: std::time::Instant::now(),
                moved: false,
            });
        }
        "move" | "up" => {
            let current = gesture
                .as_mut()
                .ok_or_else(|| "touch gesture has no active pointer".to_string())?;
            if current.owner != owner {
                return Err("touch gesture belongs to another control client".to_string());
            }
            let dx = i64::from(x) - i64::from(current.start.0);
            let dy = i64::from(y) - i64::from(current.start.1);
            let distance_squared = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy));
            current.moved |= distance_squared >= 12_i64.pow(2);
        }
        _ => return Err(format!("unknown touch phase {phase}")),
    }
    Ok(())
}

fn cancel_touch(state: &AppState, owner: u64) -> Result<Value, String> {
    let mut active = state.pending_gesture.lock();
    if active
        .as_ref()
        .is_some_and(|gesture| gesture.owner != owner)
    {
        return Err("touch gesture belongs to another control client".to_string());
    }
    active.take();
    Ok(json!({"touch": "cancel"}))
}

/// Drop the disconnected client's held gesture; nothing was sent to the device.
fn release_touch_for_disconnected_client(state: &AppState, owner: u64) {
    let mut active = state.pending_gesture.lock();
    if active
        .as_ref()
        .is_some_and(|gesture| gesture.owner == owner)
    {
        active.take();
    }
}

fn inject_tap(state: &AppState, x: i32, y: i32) -> Result<Value, String> {
    let device = state.ensure_device()?;
    device.tap(x, y).map_err(|error| error.to_string())?;
    set_path(state, "device");
    Ok(json!({"tapped": [x, y], "via": "device"}))
}

fn inject_long_click(state: &AppState, x: i32, y: i32, duration_ms: u64) -> Result<Value, String> {
    let device = state.ensure_device()?;
    device
        .long_click(x, y, duration_ms)
        .map_err(|error| error.to_string())?;
    set_path(state, "device");
    Ok(json!({"long_clicked": [x, y], "duration_ms": duration_ms, "via": "device"}))
}

fn inject_swipe(
    state: &AppState,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u64,
) -> Result<Value, String> {
    let device = state.ensure_device()?;
    device
        .swipe(x1, y1, x2, y2, duration_ms)
        .map_err(|error| error.to_string())?;
    set_path(state, "device");
    Ok(json!({"swiped": [x1, y1, x2, y2], "duration_ms": duration_ms, "via": "device"}))
}

fn inject_text(state: &AppState, text: &str) -> Result<Value, String> {
    let device = state.ensure_device()?;
    device.send_text(text).map_err(|error| error.to_string())?;
    set_path(state, "device");
    Ok(json!({"sent": text, "via": "device"}))
}

fn inject_key(state: &AppState, key: &str) -> Result<Value, String> {
    let device = state.ensure_device()?;
    device.send_key(key).map_err(|error| error.to_string())?;
    set_path(state, "device");
    Ok(json!({"key": key, "via": "device"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_pointer_classifier_is_coarse_and_release_driven() {
        assert_eq!(
            classify_ios_pointer_gesture((10, 20), (12, 22), 120),
            IosPointerGesture::Tap { x: 10, y: 20 }
        );
        assert_eq!(
            classify_ios_pointer_gesture((10, 20), (10, 20), 700),
            IosPointerGesture::LongPress {
                x: 10,
                y: 20,
                duration_ms: 700,
            }
        );
        assert_eq!(
            classify_ios_pointer_gesture((10, 20), (100, 200), 350),
            IosPointerGesture::Drag {
                x1: 10,
                y1: 20,
                x2: 100,
                y2: 200,
                duration_ms: 350,
            }
        );
    }

    #[test]
    fn inspect_pauses_reverse_control() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let r = handle_control_text(&state, r#"{"type":"inspect_on"}"#);
        assert_eq!(r["ok"], true);
        assert!(*state.reverse_control_paused.lock());
        let r = handle_control_text(&state, r#"{"type":"tap","x":1,"y":2}"#);
        assert_eq!(r["ok"], false);
        let r = handle_control_text(&state, r#"{"type":"inspect_off"}"#);
        assert_eq!(r["ok"], true);
        let r = handle_control_text(&state, r#"{"type":"tap","x":1,"y":2}"#);
        assert_eq!(r["ok"], true, "{r}");
    }

    #[test]
    fn control_msg_serde() {
        let m: ControlMsg = serde_json::from_str(r#"{"type":"send_text","text":"hi"}"#).unwrap();
        match m {
            ControlMsg::SendText { text } => assert_eq!(text, "hi"),
            _ => panic!(),
        }
        let t: ControlMsg = serde_json::from_str(r#"{"type":"touch_down","x":10,"y":20}"#).unwrap();
        match t {
            ControlMsg::TouchDown { x, y } => {
                assert_eq!(x, 10);
                assert_eq!(y, 20);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn correlated_control_requests_echo_ids_and_enforce_the_bound_device() {
        let state = AppState::new(0, Some("fake-device-001".into()));

        let accepted = handle_control_wire_text(
            &state,
            r#"{"id":41,"device_serial":"fake-device-001","event":{"type":"tap","x":1,"y":2}}"#,
        );
        assert_eq!(accepted["ok"], true, "{accepted}");
        assert_eq!(accepted["request_id"], 41, "{accepted}");

        let rejected = handle_control_wire_text(
            &state,
            r#"{"id":42,"device_serial":"other-device","event":{"type":"tap","x":3,"y":4}}"#,
        );
        assert_eq!(rejected["ok"], false, "{rejected}");
        assert_eq!(rejected["request_id"], 42, "{rejected}");
        assert!(rejected["error"]
            .as_str()
            .unwrap()
            .contains("different device"));

        let legacy = handle_control_text(&state, r#"{"type":"ping"}"#);
        assert_eq!(legacy["type"], "pong");
        assert!(legacy.get("request_id").is_none());
    }

    #[test]
    fn touch_down_is_held_until_release() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let r = handle_control_text(&state, r#"{"type":"touch_down","x":5,"y":6}"#);
        assert_eq!(r["ok"], true, "{r}");
    }

    #[test]
    fn touch_gesture_becomes_one_swipe() {
        let fake = crate::device::FakeDevice::default();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(std::sync::Arc::new(fake.clone()));

        for message in [
            r#"{"type":"touch_down","x":10,"y":20}"#,
            r#"{"type":"touch_move","x":30,"y":50}"#,
            r#"{"type":"touch_up","x":80,"y":100}"#,
        ] {
            let response = handle_control_text(&state, message);
            assert_eq!(response["ok"], true, "{response}");
        }

        let actions = fake.actions();
        assert_eq!(
            actions
                .iter()
                .filter(|action| action.name == "swipe")
                .count(),
            1,
            "{actions:?}"
        );
        assert_eq!(
            actions.iter().filter(|action| action.name == "tap").count(),
            0,
            "{actions:?}"
        );
        let swipe = actions
            .iter()
            .find(|action| action.name == "swipe")
            .unwrap();
        assert_eq!(&swipe.args[..4], ["10", "20", "80", "100"]);
    }

    #[test]
    fn stationary_pending_gesture_preserves_long_press_duration() {
        let fake = crate::device::FakeDevice::default();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(std::sync::Arc::new(fake.clone()));

        let down = handle_control_text(&state, r#"{"type":"touch_down","x":40,"y":50}"#);
        assert_eq!(down["ok"], true, "{down}");
        std::thread::sleep(std::time::Duration::from_millis(520));
        let up = handle_control_text(&state, r#"{"type":"touch_up","x":40,"y":50}"#);
        assert_eq!(up["ok"], true, "{up}");

        let actions = fake.actions();
        assert_eq!(
            actions
                .iter()
                .filter(|action| action.name == "long_click")
                .count(),
            1,
            "{actions:?}"
        );
        assert_eq!(
            actions.iter().filter(|action| action.name == "tap").count(),
            0,
            "{actions:?}"
        );
    }

    #[test]
    fn tiny_release_jitter_remains_a_tap() {
        let fake = crate::device::FakeDevice::default();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(std::sync::Arc::new(fake.clone()));

        let down = handle_control_text(&state, r#"{"type":"touch_down","x":40,"y":50}"#);
        assert_eq!(down["ok"], true, "{down}");
        let up = handle_control_text(&state, r#"{"type":"touch_up","x":41,"y":50}"#);
        assert_eq!(up["ok"], true, "{up}");

        let actions = fake.actions();
        assert_eq!(
            actions.iter().filter(|action| action.name == "tap").count(),
            1,
            "{actions:?}"
        );
        assert_eq!(
            actions
                .iter()
                .filter(|action| action.name == "swipe")
                .count(),
            0,
            "{actions:?}"
        );
    }

    #[test]
    fn cancelling_a_held_gesture_does_not_inject_an_action() {
        let fake = crate::device::FakeDevice::default();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(std::sync::Arc::new(fake.clone()));

        let down = handle_control_text(&state, r#"{"type":"touch_down","x":40,"y":50}"#);
        assert_eq!(down["ok"], true, "{down}");
        let cancel = handle_control_text(&state, r#"{"type":"touch_cancel","x":40,"y":50}"#);
        assert_eq!(cancel["ok"], true, "{cancel}");

        let actions = fake.actions();
        assert!(
            !actions
                .iter()
                .any(|action| { matches!(action.name.as_str(), "tap" | "long_click" | "swipe") }),
            "{actions:?}"
        );
    }

    #[test]
    fn extreme_fallback_coordinates_cannot_overflow_the_move_threshold() {
        let fake = crate::device::FakeDevice::default();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(std::sync::Arc::new(fake.clone()));

        let down = handle_control_text(&state, r#"{"type":"touch_down","x":0,"y":0}"#);
        assert_eq!(down["ok"], true, "{down}");
        let up = handle_control_text(&state, r#"{"type":"touch_up","x":50000,"y":50000}"#);
        assert_eq!(up["ok"], true, "{up}");
        assert_eq!(
            fake.actions()
                .iter()
                .filter(|action| action.name == "swipe")
                .count(),
            1
        );
    }

    #[test]
    fn a_disconnected_control_client_drops_only_its_own_gesture() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let down =
            handle_control_text_for_owner(&state, r#"{"type":"touch_down","x":40,"y":50}"#, 77);
        assert_eq!(down["ok"], true, "{down}");

        release_touch_for_disconnected_client(&state, 88);
        assert!(state.pending_gesture.lock().is_some());
        let blocked =
            handle_control_text_for_owner(&state, r#"{"type":"touch_down","x":1,"y":2}"#, 88);
        assert_eq!(blocked["ok"], false, "{blocked}");

        release_touch_for_disconnected_client(&state, 77);
        let next =
            handle_control_text_for_owner(&state, r#"{"type":"touch_down","x":1,"y":2}"#, 88);
        assert_eq!(next["ok"], true, "{next}");
    }
}
