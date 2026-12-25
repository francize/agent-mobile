//! Shared CLI execution helpers (verbs → Device → JSON).

use crate::device::{
    default_ios_host, list_android_devices, AndroidDevice, Device, DeviceError, FakeDevice,
    IosDevice,
};
use crate::json_out::{json_device_err, json_err, json_ok};
use crate::session::SessionStore;
use crate::snapshot::{build_snapshot, flatten_refs, snapshot_to_json, RefInfo, SnapshotData};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

pub fn use_fake_device() -> bool {
    std::env::var("AGENT_MOBILE_FAKE_DEVICE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// When true, CLI verbs go direct to a local Device (tests / AGENT_MOBILE_DIRECT=1).
pub fn use_direct_device() -> bool {
    std::env::var("AGENT_MOBILE_DIRECT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Open a device in-process (used by the daemon and by direct mode).
pub fn open_device_local(serial: Option<&str>) -> Result<Arc<dyn Device>, DeviceError> {
    let wants_fake = use_fake_device()
        || serial
            .map(|s| s == "fake" || s.starts_with("fake-device"))
            .unwrap_or(false);
    if wants_fake {
        let serial = serial.unwrap_or("fake-device-001");
        let serial = if serial == "fake" {
            "fake-device-001"
        } else {
            serial
        };
        return Ok(Arc::new(FakeDevice::new(serial)));
    }
    // An explicit serial can name either platform, so resolve it against iOS
    // before retaining the historical Android fallback below.
    if let Some(serial) = serial {
        if let Ok(host) = default_ios_host() {
            if let Ok(ios_devices) = host.list_devices() {
                if let Some(selected) = ios_devices
                    .iter()
                    .find(|device| device.serial == serial && device.state == "device")
                {
                    return Ok(Arc::new(IosDevice::with_host(
                        selected.serial.clone(),
                        host,
                    )?));
                }
            }
        }
        let adb = crate::adb::AdbClient::default();
        adb.devices()
            .map_err(|error| DeviceError::msg(error.to_string()))?;
        return Ok(Arc::new(AndroidDevice::new(serial)));
    }

    // Keep the pre-iOS default: an attached Android device wins when the user
    // did not select a serial. iOS discovery is the fallback, not a new default.
    let adb = crate::adb::AdbClient::default();
    let android_devices = adb.devices();
    if let Ok(devices) = &android_devices {
        if let Some(selected) = devices.iter().find(|device| device.state == "device") {
            return Ok(Arc::new(AndroidDevice::new(selected.serial.clone())));
        }
    }

    let mut ios_error = None;
    if let Ok(host) = default_ios_host() {
        match host.list_devices() {
            Ok(ios_devices) => {
                if let Some(selected) = ios_devices.iter().find(|device| device.state == "device") {
                    return Ok(Arc::new(IosDevice::with_host(
                        selected.serial.clone(),
                        host,
                    )?));
                }
            }
            Err(error) => ios_error = Some(error),
        }
    }
    if let Err(error) = android_devices {
        let mut message = error.to_string();
        if let Some(ios_error) = ios_error {
            message.push_str(&format!("; iOS discovery: {ios_error}"));
        }
        return Err(DeviceError::msg(message));
    }
    Err(DeviceError::msg(
        "no device connected; set --serial or AGENT_MOBILE_FAKE_DEVICE=1",
    ))
}

/// Preferred CLI path: open local device only when direct mode is forced.
/// Prefer `crate::serve::daemon_rpc` for client-daemon reuse.
pub fn open_device(serial: Option<&str>) -> Result<Arc<dyn Device>, DeviceError> {
    open_device_local(serial)
}

/// Run a verb via daemon RPC (auto-starts daemon). Falls back to local on failure
/// only when `AGENT_MOBILE_DIRECT=1`.
pub fn run_via_daemon(verb: &str, params: Value, serial: Option<&str>, session: &str) -> Value {
    use crate::serve::{daemon_rpc, RpcRequest};
    match daemon_rpc(
        RpcRequest {
            verb: verb.into(),
            params,
        },
        serial,
        session,
    ) {
        Ok(v) => v,
        Err(e) => {
            if use_direct_device() {
                // direct fallback for constrained environments
                match open_device_local(serial) {
                    Ok(dev) => match verb {
                        "snapshot" => run_snapshot(dev.as_ref()),
                        "tap" => {
                            let t = "".to_string();
                            let _ = t;
                            json_err(format!(
                                "daemon unavailable ({e}); direct incomplete for {verb}"
                            ))
                        }
                        _ => json_err(format!("daemon unavailable: {e}")),
                    },
                    Err(de) => json_err(format!("daemon unavailable ({e}); local: {de}")),
                }
            } else {
                json_err(format!("daemon rpc failed: {e}"))
            }
        }
    }
}

/// Parse coordinate or `@eN` ref. For refs, needs a device that can resolve — FakeDevice path.
pub fn parse_target(device: &dyn Device, target: &str) -> Result<(i32, i32), DeviceError> {
    if let Some((x, y)) = parse_xy(target) {
        return Ok((x, y));
    }
    // ref path via downcast-like: get tree and search
    let tree = device.get_control_tree()?;
    let snap = build_snapshot(tree);
    parse_target_from_snapshot(&snap, target)
}

pub fn parse_target_from_snapshot(
    snapshot: &SnapshotData,
    target: &str,
) -> Result<(i32, i32), DeviceError> {
    if let Some((x, y)) = parse_xy(target) {
        return Ok((x, y));
    }
    let info = snapshot_ref(snapshot, target)
        .ok_or_else(|| DeviceError::msg(format!("unknown ref {target}")))?;
    let b = info
        .bounds
        .ok_or_else(|| DeviceError::msg(format!("ref {target} has no bounds")))?;
    Ok((b.x + b.w / 2, b.y + b.h / 2))
}

fn snapshot_ref<'a>(snapshot: &'a SnapshotData, target: &str) -> Option<&'a RefInfo> {
    let raw = target.trim().trim_start_matches('@');
    let key = if raw.starts_with('e') {
        raw.to_string()
    } else {
        format!("e{raw}")
    };
    snapshot.refs.get(&key)
}

fn parse_xy(s: &str) -> Option<(i32, i32)> {
    let s = s.trim();
    if s.contains(',') {
        let mut p = s.split(',');
        let x = p.next()?.trim().parse().ok()?;
        let y = p.next()?.trim().parse().ok()?;
        return Some((x, y));
    }
    // two tokens "x y"
    let mut p = s.split_whitespace();
    let x = p.next()?.parse().ok()?;
    let y = p.next()?.parse().ok()?;
    if p.next().is_none() {
        Some((x, y))
    } else {
        None
    }
}

pub fn run_devices_json() -> Value {
    if use_fake_device() {
        return json_ok(json!({
            "devices": [{
                "serial": "fake-device-001",
                "state": "device",
                "platform": "Fake",
                "model": "FakePhone"
            }]
        }));
    }
    let mut devices = Vec::new();
    let mut errors = Vec::new();
    let mut successful_backends = 0_u8;
    match list_android_devices() {
        Ok(list) => {
            successful_backends += 1;
            devices.extend(list);
        }
        Err(error) => errors.push(error.to_string()),
    }
    match default_ios_host() {
        Ok(host) => match host.list_devices() {
            Ok(list) => {
                successful_backends += 1;
                devices.extend(list);
            }
            Err(error) => errors.push(error.to_string()),
        },
        Err(error) => errors.push(error.to_string()),
    }
    discovered_devices_json(devices, errors, successful_backends)
}

fn discovered_devices_json(
    devices: Vec<crate::device::DeviceInfo>,
    errors: Vec<String>,
    successful_backends: u8,
) -> Value {
    if successful_backends == 0 {
        json_err(errors.join("; "))
    } else {
        json_ok(json!({ "devices": devices }))
    }
}

pub fn run_snapshot(device: &dyn Device) -> Value {
    match device.get_control_tree() {
        Ok(tree) => {
            let snap = build_snapshot(tree);
            json_ok(snapshot_to_json(&snap))
        }
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_tap(device: &dyn Device, target: &str) -> Value {
    match parse_target(device, target).and_then(|(x, y)| device.tap(x, y).map(|_| (x, y))) {
        Ok((x, y)) => json_ok(json!({ "tapped": true, "x": x, "y": y })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_tap_from_snapshot(device: &dyn Device, snapshot: &SnapshotData, target: &str) -> Value {
    match parse_target_from_snapshot(snapshot, target)
        .and_then(|(x, y)| device.tap(x, y).map(|_| (x, y)))
    {
        Ok((x, y)) => json_ok(json!({ "tapped": true, "x": x, "y": y })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_long_click(device: &dyn Device, target: &str, duration_ms: u64) -> Value {
    match parse_target(device, target)
        .and_then(|(x, y)| device.long_click(x, y, duration_ms).map(|_| (x, y)))
    {
        Ok((x, y)) => {
            json_ok(json!({ "long_clicked": true, "x": x, "y": y, "duration_ms": duration_ms }))
        }
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_long_click_from_snapshot(
    device: &dyn Device,
    snapshot: &SnapshotData,
    target: &str,
    duration_ms: u64,
) -> Value {
    match parse_target_from_snapshot(snapshot, target)
        .and_then(|(x, y)| device.long_click(x, y, duration_ms).map(|_| (x, y)))
    {
        Ok((x, y)) => {
            json_ok(json!({ "long_clicked": true, "x": x, "y": y, "duration_ms": duration_ms }))
        }
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_swipe(
    device: &dyn Device,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u64,
) -> Value {
    match device.swipe(x1, y1, x2, y2, duration_ms) {
        Ok(()) => json_ok(json!({ "swiped": true, "x1": x1, "y1": y1, "x2": x2, "y2": y2 })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_drag(
    device: &dyn Device,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u64,
) -> Value {
    match device.drag(x1, y1, x2, y2, duration_ms) {
        Ok(()) => json_ok(json!({ "dragged": true, "x1": x1, "y1": y1, "x2": x2, "y2": y2 })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_send_text(device: &dyn Device, text: &str) -> Value {
    match device.send_text(text) {
        Ok(()) => json_ok(json!({ "sent": true, "text": text })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_send_key(device: &dyn Device, key: &str) -> Value {
    match device.send_key(key) {
        Ok(()) => json_ok(json!({ "sent": true, "key": key })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_screenshot(device: &dyn Device, path: &str) -> Value {
    match device.screenshot(path) {
        Ok(s) => json_ok(json!({ "path": s.path, "width": s.width, "height": s.height })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_get_control_tree(device: &dyn Device) -> Value {
    run_snapshot(device)
}

pub fn run_start_app(device: &dyn Device, package: &str) -> Value {
    match device.start_app(package) {
        Ok(()) => json_ok(json!({ "started": package })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_stop_app(device: &dyn Device, package: &str) -> Value {
    match device.stop_app(package) {
        Ok(()) => json_ok(json!({ "stopped": package })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_install(device: &dyn Device, path: &str) -> Value {
    match device.install_app(path) {
        Ok(()) => json_ok(json!({ "installed": path })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_uninstall(device: &dyn Device, package: &str) -> Value {
    match device.uninstall_app(package) {
        Ok(()) => json_ok(json!({ "uninstalled": package })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_shell(device: &dyn Device, command: &str) -> Value {
    match device.shell(command) {
        Ok(out) => json_ok(json!({ "output": out })),
        Err(e) => json_device_err(&e),
    }
}

pub fn run_push(device: &dyn Device, local: &str, remote: &str) -> Value {
    match device.push(local, remote) {
        Ok(()) => json_ok(json!({ "pushed": true, "local": local, "remote": remote })),
        Err(e) => json_device_err(&e),
    }
}

pub fn run_pull(device: &dyn Device, remote: &str, local: &str) -> Value {
    match device.pull(remote, local) {
        Ok(()) => json_ok(json!({ "pulled": true, "remote": remote, "local": local })),
        Err(e) => json_device_err(&e),
    }
}

pub fn run_is(device: &dyn Device, prop: &str, target: &str) -> Value {
    let tree = match device.get_control_tree() {
        Ok(t) => t,
        Err(e) => return json_err(e.to_string()),
    };
    let snap = build_snapshot(tree);
    run_is_from_snapshot(&snap, prop, target)
}

pub fn run_is_from_snapshot(snapshot: &SnapshotData, prop: &str, target: &str) -> Value {
    let info = match snapshot_ref(snapshot, target) {
        Some(i) => i,
        None => return json_err(format!("unknown ref {target}")),
    };
    let value = match prop {
        "visible" => json!(info.visible),
        "enabled" => json!(info.enabled),
        "checked" => match info.checked {
            Some(checked) => json!(checked),
            None => return json_err(format!("checked state is unknown for ref {target}")),
        },
        other => return json_err(format!("unknown property {other}")),
    };
    json_ok(json!({ "property": prop, "ref": target, "value": value }))
}

pub fn run_get(device: &dyn Device, field: &str, target: &str) -> Value {
    let tree = match device.get_control_tree() {
        Ok(t) => t,
        Err(e) => return json_err(e.to_string()),
    };
    let snap = build_snapshot(tree);
    run_get_from_snapshot(&snap, field, target)
}

pub fn run_get_from_snapshot(snapshot: &SnapshotData, field: &str, target: &str) -> Value {
    let info = match snapshot_ref(snapshot, target) {
        Some(i) => i,
        None => return json_err(format!("unknown ref {target}")),
    };
    let value = match field {
        "text" | "name" => json!(info.name),
        "role" | "class" => json!(info.role),
        "resource_id" => json!(info.resource_id),
        "bounds" => json!(info.bounds),
        other => return json_err(format!("unknown field {other}")),
    };
    json_ok(json!({ "field": field, "ref": target, "value": value }))
}

pub fn run_diff_snapshot(device: &dyn Device, baseline: Option<&Value>) -> Value {
    let tree = match device.get_control_tree() {
        Ok(t) => t,
        Err(e) => return json_err(e.to_string()),
    };
    let snap = build_snapshot(tree);
    let current = flatten_refs(&snap.tree);
    let baseline_map: std::collections::BTreeMap<String, String> = baseline
        .and_then(|v| v.get("tree"))
        .and_then(|t| serde_json::from_value(t.clone()).ok())
        .map(|n: crate::device::ControlNode| flatten_refs(&n))
        .unwrap_or_default();
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (k, v) in &current {
        match baseline_map.get(k) {
            None => added.push(k.clone()),
            Some(old) if old != v => changed.push(k.clone()),
            _ => {}
        }
    }
    for k in baseline_map.keys() {
        if !current.contains_key(k) {
            removed.push(k.clone());
        }
    }
    json_ok(json!({
        "added": added,
        "removed": removed,
        "changed": changed,
        "current": snapshot_to_json(&snap),
    }))
}

pub fn run_stream(device: &dyn Device, action: &str) -> Value {
    match action {
        "enable" => match device.stream_start() {
            Ok(()) => json_ok(json!({ "stream": "enabled" })),
            Err(e) => json_err(e.to_string()),
        },
        "disable" => match device.stream_stop() {
            Ok(()) => json_ok(json!({ "stream": "disabled" })),
            Err(e) => json_err(e.to_string()),
        },
        "status" => json_ok(json!({ "enabled": device.stream_enabled() })),
        other => json_err(format!("unknown stream action {other}")),
    }
}

/// Execute a single argv-style command array like `["tap","@e2"]`.
pub fn run_batch_command(device: &dyn Device, args: &[String]) -> Value {
    if args.is_empty() {
        return json_err("empty command");
    }
    let normalized = args[0].replace('-', "_");
    let cmd = normalized.as_str();
    match cmd {
        "tap" if args.len() >= 2 => run_tap(device, &args[1]),
        "long_click" if args.len() >= 2 => {
            let dur = match optional_batch_u64(args, 2, "duration_ms", 500) {
                Ok(value) => value,
                Err(error) => return error,
            };
            run_long_click(device, &args[1], dur)
        }
        "send_text" if args.len() >= 2 => run_send_text(device, &args[1]),
        "send_key" if args.len() >= 2 => run_send_key(device, &args[1]),
        "snapshot" | "get_control_tree" => run_snapshot(device),
        "start_app" if args.len() >= 2 => run_start_app(device, &args[1]),
        "stop_app" if args.len() >= 2 => run_stop_app(device, &args[1]),
        "shell" if args.len() >= 2 => run_shell(device, &shell_words::join(&args[1..])),
        "swipe" if args.len() >= 5 => {
            let coordinates = match batch_coordinates(args) {
                Ok(value) => value,
                Err(error) => return error,
            };
            let (x1, y1, x2, y2) = coordinates;
            let dur = match optional_batch_u64(args, 5, "duration_ms", 300) {
                Ok(value) => value,
                Err(error) => return error,
            };
            run_swipe(device, x1, y1, x2, y2, dur)
        }
        "drag" if args.len() >= 5 => {
            let coordinates = match batch_coordinates(args) {
                Ok(value) => value,
                Err(error) => return error,
            };
            let (x1, y1, x2, y2) = coordinates;
            let dur = match optional_batch_u64(args, 5, "duration_ms", 300) {
                Ok(value) => value,
                Err(error) => return error,
            };
            run_drag(device, x1, y1, x2, y2, dur)
        }
        "screenshot" if args.len() >= 2 => run_screenshot(device, &args[1]),
        "install" if args.len() >= 2 => run_install(device, &args[1]),
        "uninstall" if args.len() >= 2 => run_uninstall(device, &args[1]),
        "push" if args.len() >= 3 => run_push(device, &args[1], &args[2]),
        "pull" if args.len() >= 3 => run_pull(device, &args[1], &args[2]),
        "is" if args.len() >= 3 => run_is(device, &args[1], &args[2]),
        "get" if args.len() >= 3 => run_get(device, &args[1], &args[2]),
        "stream" if args.len() >= 2 => run_stream(device, &args[1]),
        other => json_err(format!("unsupported batch command: {other}")),
    }
}

fn batch_coordinates(args: &[String]) -> Result<(i32, i32, i32, i32), Value> {
    Ok((
        batch_i32(args, 1, "x1")?,
        batch_i32(args, 2, "y1")?,
        batch_i32(args, 3, "x2")?,
        batch_i32(args, 4, "y2")?,
    ))
}

fn batch_i32(args: &[String], index: usize, name: &str) -> Result<i32, Value> {
    let raw = args
        .get(index)
        .ok_or_else(|| json_err(format!("missing batch argument {name}")))?;
    raw.parse::<i32>()
        .map_err(|_| json_err(format!("invalid {name}: {raw}")))
}

fn optional_batch_u64(
    args: &[String],
    index: usize,
    name: &str,
    default: u64,
) -> Result<u64, Value> {
    match args.get(index) {
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| json_err(format!("invalid {name}: {raw}"))),
        None => Ok(default),
    }
}

pub fn run_batch(device: &dyn Device, commands: &[Vec<String>], bail: bool) -> Value {
    let mut results = Vec::new();
    let mut any_failed = false;
    for cmd in commands {
        let r = run_batch_command(device, cmd);
        let success = r.get("success").and_then(|v| v.as_bool()).unwrap_or(false);
        any_failed |= !success;
        results.push(r);
        if bail && !success {
            break;
        }
    }
    let count = results.len();
    let data = json!({ "results": results, "count": count });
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

pub fn run_session_list(store: &SessionStore) -> Value {
    let list = store.list();
    json_ok(json!({ "sessions": list }))
}

pub fn run_session_id(store: &SessionStore, name: &str) -> Value {
    match store.get_or_create(name) {
        Ok(s) => json_ok(json!({ "id": s.id, "name": s.name })),
        Err(error) => json_err(error.to_string()),
    }
}

pub fn run_session_info(store: &SessionStore, name: &str) -> Value {
    match store.get_or_create(name) {
        Ok(s) => json_ok(json!({ "session": s })),
        Err(error) => json_err(error.to_string()),
    }
}

pub fn run_state_save(store: &SessionStore, session: &str, key: &str, value: Value) -> Value {
    match store.save_state(session, key, &value) {
        Ok(()) => json_ok(json!({ "saved": true, "key": key })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn run_state_load(store: &SessionStore, session: &str, key: &str) -> Value {
    match store.load_state(session, key) {
        Ok(v) => json_ok(json!({ "key": key, "value": v })),
        Err(e) => json_err(e.to_string()),
    }
}

pub fn session_root_override() -> Option<PathBuf> {
    std::env::var_os("AGENT_MOBILE_HOME").map(PathBuf::from)
}

pub fn default_session_store() -> SessionStore {
    if let Some(home) = session_root_override() {
        SessionStore::new(home.join("sessions"))
    } else {
        SessionStore::new(SessionStore::default_root())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{ControlNode, DeviceInfo, Platform, Rect};

    #[test]
    fn devices_success_keeps_the_legacy_shape_when_one_backend_fails() {
        let result = discovered_devices_json(
            vec![DeviceInfo {
                serial: "android-1".into(),
                state: "device".into(),
                platform: Platform::Android,
                model: None,
            }],
            vec!["iOS discovery unavailable".into()],
            1,
        );

        assert_eq!(result["success"], true, "{result}");
        assert!(result["data"].get("warnings").is_none(), "{result}");
        assert_eq!(result["data"]["devices"][0]["serial"], "android-1");
    }

    #[test]
    fn is_checked_reports_unknown_instead_of_false() {
        let snapshot = build_snapshot(ControlNode {
            r#ref: "@e1".into(),
            class: Some("CheckBox".into()),
            text: Some("optional".into()),
            resource_id: None,
            content_desc: None,
            bounds: Some(Rect {
                x: 0,
                y: 0,
                w: 10,
                h: 10,
            }),
            clickable: true,
            enabled: true,
            visible: true,
            checked: None,
            children: vec![],
        });
        let result = run_is_from_snapshot(&snapshot, "checked", "@e1");
        assert_eq!(result["success"], false, "{result}");
        assert!(result["error"]
            .as_str()
            .unwrap_or_default()
            .contains("unknown"));
    }
}
