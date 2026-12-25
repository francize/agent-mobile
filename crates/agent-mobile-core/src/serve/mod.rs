//! Local device sidecar: JSON API + video/control WebSockets + idle timeout.

mod control;
mod rpc;
mod video;

pub use control::{ControlMsg, ControlState};
pub use rpc::{execute_rpc, RpcRequest};
pub use video::handle_video_socket;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Request as AxumRequest, State};
use axum::http::{header::ORIGIN, HeaderMap, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cli::{open_device_local, use_fake_device};
use crate::device::{Device, Rect};
use crate::session::{daemon_dir_for, idle_timeout_ms};
use crate::snapshot::SnapshotData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoMode {
    Preview,
    H264,
}

#[derive(Debug, Clone)]
struct PendingGesture {
    owner: u64,
    start: (i32, i32),
    started_at: Instant,
    moved: bool,
}

/// Inspect control-tree source (IDE driver type subset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeMode {
    Accessibility,
    WebView,
}

impl TreeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accessibility => "accessibility",
            Self::WebView => "webview",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "webview" | "web" | "dom" => Self::WebView,
            _ => Self::Accessibility,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub session: String,
    /// Identity of the executable that started this daemon.
    pub binary_id: String,
    pub inspect_on: Arc<Mutex<bool>>,
    pub reverse_control_paused: Arc<Mutex<bool>>,
    pub control: Arc<Mutex<ControlState>>,
    serial: Arc<Mutex<Option<String>>>,
    pub started_at: u64,
    /// Actual bound port (updated after listen).
    pub port: Arc<AtomicU16>,
    /// Shared device held by the daemon (connection reuse across CLI clients).
    pub device: Arc<Mutex<Option<Arc<dyn Device>>>>,
    /// Monotonic millis of last activity (RPC / WS / status touch).
    pub last_activity_ms: Arc<AtomicU64>,
    pub idle_timeout_ms: u64,
    /// Command counter proving shared connection use.
    pub command_count: Arc<AtomicU64>,
    control_client_seq: Arc<AtomicU64>,
    /// Active producer modes keyed by ownership token.
    video_producers: Arc<Mutex<BTreeMap<u64, VideoMode>>>,
    video_producer_seq: Arc<AtomicU64>,
    /// Persistent stream intent set by CLI `stream enable`, not by a viewer.
    pub(crate) explicit_stream_enabled: Arc<AtomicBool>,
    /// Physical screen size for pixel → normalized touch conversion.
    pub device_size: Arc<Mutex<(i32, i32)>>,
    /// Last successful reverse-control path: "device" | "ios-runner" | "none".
    pub input_path: Arc<Mutex<String>>,
    /// Control tree mode: accessibility (default) or webview (CDP DOM).
    pub tree_mode: Arc<Mutex<TreeMode>>,
    /// Selected WebView CDP tab id.
    pub webview_tab_id: Arc<Mutex<Option<String>>>,
    /// Selected WebView container bounds (device px) for DOM→screen map.
    pub webview_container: Arc<Mutex<Option<Rect>>>,
    /// Active adb forward port for DevTools (cleaned on mode switch).
    pub webview_forward_port: Arc<Mutex<Option<u16>>>,
    pub shutdown_tx: tokio::sync::watch::Sender<bool>,
    /// Optional client-owned sidecar credential. It is never emitted in status.
    auth_token: Arc<Option<String>>,
    /// Optional least-privilege credential for the video WebSocket only.
    video_auth_token: Arc<Option<String>>,
    /// Ref map from the most recent agent snapshot in this session.
    pub last_snapshot: Arc<Mutex<Option<SnapshotData>>>,
    /// Serializes mutating/read RPC batches and UI control actions per session.
    pub command_lock: Arc<Mutex<()>>,
    /// Pointer samples held until release, then sent as one coarse gesture.
    pending_gesture: Arc<Mutex<Option<PendingGesture>>>,
}

impl AppState {
    pub fn new(port: u16, serial: Option<String>) -> Self {
        Self::for_session(port, serial, "default")
    }

    pub fn for_session(port: u16, serial: Option<String>, session: impl Into<String>) -> Self {
        Self::for_session_with_auth(port, serial, session, None)
    }

    pub fn for_session_with_auth(
        port: u16,
        serial: Option<String>,
        session: impl Into<String>,
        auth_token: Option<String>,
    ) -> Self {
        Self::for_session_with_credentials(port, serial, session, auth_token, None)
    }

    pub fn for_session_with_credentials(
        port: u16,
        serial: Option<String>,
        session: impl Into<String>,
        auth_token: Option<String>,
        video_auth_token: Option<String>,
    ) -> Self {
        let now_ms = monotonic_ms();
        let (shutdown_tx, _) = tokio::sync::watch::channel(false);
        Self {
            session: session.into(),
            binary_id: current_executable_identity(),
            inspect_on: Arc::new(Mutex::new(false)),
            reverse_control_paused: Arc::new(Mutex::new(false)),
            control: Arc::new(Mutex::new(ControlState::default())),
            serial: Arc::new(Mutex::new(serial)),
            started_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            port: Arc::new(AtomicU16::new(port)),
            device: Arc::new(Mutex::new(None)),
            last_activity_ms: Arc::new(AtomicU64::new(now_ms)),
            idle_timeout_ms: idle_timeout_ms(),
            command_count: Arc::new(AtomicU64::new(0)),
            control_client_seq: Arc::new(AtomicU64::new(1)),
            video_producers: Arc::new(Mutex::new(BTreeMap::new())),
            video_producer_seq: Arc::new(AtomicU64::new(1)),
            explicit_stream_enabled: Arc::new(AtomicBool::new(false)),
            device_size: Arc::new(Mutex::new((1080, 1920))),
            input_path: Arc::new(Mutex::new("none".into())),
            tree_mode: Arc::new(Mutex::new(TreeMode::Accessibility)),
            webview_tab_id: Arc::new(Mutex::new(None)),
            webview_container: Arc::new(Mutex::new(None)),
            webview_forward_port: Arc::new(Mutex::new(None)),
            shutdown_tx,
            auth_token: Arc::new(auth_token),
            video_auth_token: Arc::new(video_auth_token),
            last_snapshot: Arc::new(Mutex::new(None)),
            command_lock: Arc::new(Mutex::new(())),
            pending_gesture: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) fn begin_video_producer(&self) -> u64 {
        self.video_producer_seq.fetch_add(1, Ordering::SeqCst)
    }

    pub(crate) fn begin_control_client(&self) -> u64 {
        self.control_client_seq.fetch_add(1, Ordering::SeqCst)
    }

    pub(crate) fn set_video_mode(&self, owner: u64, mode: VideoMode) {
        self.video_producers.lock().insert(owner, mode);
    }

    pub(crate) fn remove_video_producer(&self, owner: u64) {
        self.video_producers.lock().remove(&owner);
    }

    pub(crate) fn video_modes(&self) -> (bool, bool) {
        let producers = self.video_producers.lock();
        (
            producers.values().any(|mode| *mode == VideoMode::Preview),
            producers.values().any(|mode| *mode == VideoMode::H264),
        )
    }

    pub fn set_device_size(&self, w: i32, h: i32) {
        if w > 0 && h > 0 {
            *self.device_size.lock() = (w, h);
        }
    }

    pub fn device_size(&self) -> (i32, i32) {
        *self.device_size.lock()
    }

    pub fn touch(&self) {
        self.last_activity_ms
            .store(monotonic_ms(), Ordering::SeqCst);
    }

    pub(crate) fn serial(&self) -> Option<String> {
        self.serial.lock().clone()
    }

    /// Bind a daemon that was started by a device-independent command (such as
    /// `devices`) to the first explicitly selected device. Once selected, a
    /// session remains pinned to that device until it is closed.
    fn bind_serial(&self, requested: &str) -> Result<(), String> {
        if requested.is_empty() {
            return Err("device serial must not be empty".to_string());
        }

        // Keep the same lock order as `ensure_device`: serial, then device.
        // That makes binding atomic with respect to lazy device attachment.
        let mut configured = self.serial.lock();
        if let Some(current) = configured.as_deref() {
            if current != requested {
                return Err(format!(
                    "session {} is already bound to device {current}, not {requested}",
                    self.session
                ));
            }
        }

        let device = self.device.lock();
        if let Some(attached) = device.as_ref() {
            let attached = attached.serial();
            if attached != requested {
                return Err(format!(
                    "session {} is already attached to device {attached}, not {requested}",
                    self.session
                ));
            }
        }
        if configured.is_none() {
            *configured = Some(requested.to_string());
        }
        Ok(())
    }

    pub fn ensure_device(&self) -> Result<Arc<dyn Device>, String> {
        let mut serial = self.serial.lock();
        let mut guard = self.device.lock();
        if let Some(d) = guard.as_ref() {
            if serial.is_none() {
                *serial = Some(d.serial().to_string());
            }
            return Ok(d.clone());
        }
        let d = open_device_local(serial.as_deref()).map_err(|e| e.to_string())?;
        if serial.is_none() {
            *serial = Some(d.serial().to_string());
        }
        *guard = Some(d.clone());
        Ok(d)
    }

    pub fn port_u16(&self) -> u16 {
        self.port.load(Ordering::SeqCst)
    }

    pub fn request_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

fn monotonic_ms() -> u64 {
    // Instant is not convertible to absolute; use SystemTime for idle wall-clock.
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn current_executable_identity() -> String {
    let mut hasher = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    if let Ok(path) = std::env::current_exe() {
        path.hash(&mut hasher);
        if let Ok(metadata) = std::fs::metadata(path) {
            metadata.len().hash(&mut hasher);
            metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .map(|modified| modified.as_nanos())
                .hash(&mut hasher);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                metadata.dev().hash(&mut hasher);
                metadata.ino().hash(&mut hasher);
            }
        }
    }
    format!("{:016x}", hasher.finish())
}

/// Directory for daemon.port / daemon.json (`AGENT_MOBILE_HOME` or `~/.agent-mobile`).
pub fn daemon_root() -> PathBuf {
    if let Some(home) = std::env::var_os("AGENT_MOBILE_HOME") {
        return PathBuf::from(home);
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".agent-mobile")
}

pub fn daemon_dir(session: &str) -> PathBuf {
    daemon_dir_for(&daemon_root(), session)
}

/// Build the axum router for the daemon.
pub fn app_router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/status", get(api_status_handler))
        .route("/api/devices", get(devices_handler))
        .route("/api/doctor", get(doctor_handler))
        .route("/api/rpc", post(rpc_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            api_access_middleware,
        ));
    let video = Router::new()
        .route("/ws/video", get(video_ws_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            video_access_middleware,
        ));
    let control = Router::new()
        .route("/ws/control", get(control_ws_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            control_access_middleware,
        ));
    Router::new()
        .route("/", get(index_handler))
        .route("/status", get(status_handler))
        .route("/health", get(status_handler))
        .merge(api)
        .merge(video)
        .merge(control)
        .with_state(state)
}

/// Native clients omit Origin. Browser callers must originate from a loopback
/// URL (for example the local client's local host). This blocks arbitrary
/// websites from driving a user's local device sidecar.
fn browser_origin_allowed(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let Ok(uri) = origin.parse::<Uri>() else {
        return false;
    };
    if !matches!(uri.scheme_str(), Some("http" | "https")) {
        return false;
    }
    matches!(
        uri.host().map(|host| host.to_ascii_lowercase()),
        Some(host) if matches!(host.as_str(), "127.0.0.1" | "localhost" | "localhost." | "::1" | "[::1]")
    )
}

fn request_origin_allowed(has_credential: bool, headers: &HeaderMap) -> bool {
    // A valid client-owned token is the trust boundary for authenticated local
    // renderers, whose WebSocket Origin may be `file://` or `null`.
    has_credential || browser_origin_allowed(headers)
}

fn forbidden_origin() -> Response {
    (StatusCode::FORBIDDEN, "browser origin is not allowed").into_response()
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(crate::json_out::json_err("unauthorized")),
    )
        .into_response()
}

fn tokens_equal(candidate: &str, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let left = candidate.as_bytes();
    let right = expected.as_bytes();
    let mut difference = left.len() ^ right.len();
    for index in 0..left.len().max(right.len()) {
        difference |= usize::from(
            left.get(index).copied().unwrap_or_default()
                ^ right.get(index).copied().unwrap_or_default(),
        );
    }
    difference == 0
}

fn http_authorized(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(expected) = state.auth_token.as_ref() else {
        return true;
    };
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .is_some_and(|(_, candidate)| tokens_equal(candidate, expected))
}

fn decode_query_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let digits = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
                decoded.push(u8::from_str_radix(digits, 16).ok()?);
                index += 3;
            }
            b'%' => return None,
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

fn ws_authorized(expected: Option<&String>, uri: &Uri) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    uri.query()
        .into_iter()
        .flat_map(|query| query.split('&'))
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == "token")
        .and_then(|(_, value)| decode_query_component(value))
        .is_some_and(|candidate| tokens_equal(&candidate, expected))
}

async fn api_access_middleware(
    State(state): State<AppState>,
    request: AxumRequest,
    next: Next,
) -> Response {
    if !request_origin_allowed(state.auth_token.is_some(), request.headers()) {
        return forbidden_origin();
    }
    if !http_authorized(&state, request.headers()) {
        return unauthorized();
    }
    next.run(request).await
}

async fn control_access_middleware(
    State(state): State<AppState>,
    request: AxumRequest,
    next: Next,
) -> Response {
    if !request_origin_allowed(state.auth_token.is_some(), request.headers()) {
        return forbidden_origin();
    }
    if !ws_authorized(state.auth_token.as_ref().as_ref(), request.uri()) {
        return unauthorized();
    }
    next.run(request).await
}

async fn video_access_middleware(
    State(state): State<AppState>,
    request: AxumRequest,
    next: Next,
) -> Response {
    let expected = state
        .video_auth_token
        .as_ref()
        .as_ref()
        .or_else(|| state.auth_token.as_ref().as_ref());
    if !request_origin_allowed(expected.is_some(), request.headers()) {
        return forbidden_origin();
    }
    if !ws_authorized(expected, request.uri()) {
        return unauthorized();
    }
    next.run(request).await
}

async fn index_handler(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.touch();
    Json(json!({
        "ok": true,
        "service": "agent-mobile",
        "kind": "device-sidecar",
        "auth_required": state.auth_token.is_some(),
        "api": {
            "status": "/api/status",
            "devices": "/api/devices",
            "doctor": "/api/doctor",
            "rpc": "/api/rpc",
        },
        "websocket": {
            "video": "/ws/video",
            "control": "/ws/control",
        },
    }))
}

async fn status_handler(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.touch();
    let inspect_on = *state.inspect_on.lock();
    let paused = *state.reverse_control_paused.lock();
    let (has_device, attached_serial, platform) = {
        let device = state.device.lock();
        (
            device.is_some(),
            device.as_ref().map(|device| device.serial().to_string()),
            device.as_ref().map(|device| device.platform()),
        )
    };
    let stream_enabled = state
        .device
        .lock()
        .as_ref()
        .is_some_and(|device| device.stream_enabled());
    let (dw, dh) = state.device_size();
    let input_path = state.input_path.lock().clone();
    let (preview_mode, h264_mode) = state.video_modes();
    let tree_mode = state.tree_mode.lock().as_str();
    let webview_tab = state.webview_tab_id.lock().clone();
    Json(json!({
        "ok": true,
        "service": "agent-mobile",
        "binary_id": state.binary_id,
        "session": state.session,
        "port": state.port_u16(),
        "serial": attached_serial.or_else(|| state.serial()),
        "platform": platform,
        "inspect_on": inspect_on,
        "reverse_control_paused": paused,
        "started_at": state.started_at,
        "video_ws": "/ws/video",
        "control_ws": "/ws/control",
        "device_attached": has_device,
        "stream_enabled": stream_enabled,
        "command_count": state.command_count.load(Ordering::SeqCst),
        "idle_timeout_ms": state.idle_timeout_ms,
        "fake_device": use_fake_device(),
        "last_activity_ms": state.last_activity_ms.load(Ordering::SeqCst),
        "preview_mode": preview_mode,
        "h264_mode": h264_mode,
        "preview_frames_sent": crate::serve::video::PREVIEW_FRAMES_SENT.load(Ordering::SeqCst),
        "h264_frames_sent": crate::serve::video::H264_FRAMES_SENT.load(Ordering::SeqCst),
        "device_size": {"w": dw, "h": dh},
        "input_path": input_path,
        "tree_mode": tree_mode,
        "webview_tab_id": webview_tab,
    }))
}

async fn api_status_handler(State(state): State<AppState>) -> Response {
    status_handler(State(state)).await.into_response()
}

async fn devices_handler(State(state): State<AppState>) -> Response {
    state.touch();
    let result = tokio::task::spawn_blocking(crate::cli::run_devices_json)
        .await
        .unwrap_or_else(|error| {
            crate::json_out::json_err(format!("device discovery failed: {error}"))
        });
    Json(result).into_response()
}

async fn doctor_handler(State(state): State<AppState>) -> Response {
    state.touch();
    let result = tokio::task::spawn_blocking(crate::doctor::run_doctor)
        .await
        .map(crate::json_out::json_ok)
        .unwrap_or_else(|error| crate::json_out::json_err(format!("doctor failed: {error}")));
    Json(result).into_response()
}

const RPC_SERIAL_PARAM: &str = "__agent_mobile_daemon_serial";

async fn rpc_handler(State(state): State<AppState>, Json(mut req): Json<RpcRequest>) -> Response {
    state.touch();
    state.command_count.fetch_add(1, Ordering::SeqCst);
    let requested_serial = match req
        .params
        .as_object_mut()
        .and_then(|params| params.remove(RPC_SERIAL_PARAM))
    {
        Some(serde_json::Value::String(serial)) => Some(serial),
        Some(_) => {
            return Json(crate::json_out::json_err(
                "invalid internal daemon device serial",
            ))
            .into_response();
        }
        None => None,
    };
    let close = req.verb == "close";
    let worker_state = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _command_guard = worker_state.command_lock.lock();
        if let Some(serial) = requested_serial {
            if let Err(error) = worker_state.bind_serial(&serial) {
                return crate::json_out::json_err(error);
            }
        }
        execute_rpc(&worker_state, req)
    })
    .await
    .unwrap_or_else(|error| crate::json_out::json_err(format!("RPC worker failed: {error}")));
    if close && result.get("success").and_then(|value| value.as_bool()) == Some(true) {
        state.request_shutdown();
    }
    Json(result).into_response()
}

async fn video_ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    state.touch();
    ws.on_upgrade(move |socket| video::handle_video_socket(socket, state))
}

async fn control_ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    state.touch();
    ws.on_upgrade(move |socket| control::handle_control_socket(socket, state))
}

fn write_daemon_files(actual: u16, session: &str) {
    let dir = daemon_dir(session);
    let _ = std::fs::create_dir_all(&dir);
    let _ = publish(&dir.join("daemon.port"), &actual.to_string());
    let _ = publish(
        &dir.join("daemon.json"),
        &serde_json::to_string(&json!({
            "port": actual,
            "pid": std::process::id(),
            "url": format!("http://127.0.0.1:{actual}/"),
            "session": session,
            "binary_id": current_executable_identity(),
            "idle_timeout_ms": idle_timeout_ms(),
        }))
        .unwrap_or_default(),
    );
}

/// Others wait for the file and read it as soon as it is there, so it has to appear complete.
fn publish(path: &Path, text: &str) -> std::io::Result<()> {
    let draft = path.with_extension("draft");
    std::fs::write(&draft, text)?;
    std::fs::rename(&draft, path)
}

fn clear_daemon_files(session: &str, actual: u16) {
    let dir = daemon_dir(session);
    let owns_files = std::fs::read_to_string(dir.join("daemon.port"))
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        == Some(actual);
    if owns_files {
        let _ = std::fs::remove_file(dir.join("daemon.port"));
        let _ = std::fs::remove_file(dir.join("daemon.json"));
    }
}

/// Bind and run the daemon. Returns when the server stops (including idle timeout).
pub async fn run_serve(host: &str, port: u16, serial: Option<String>) -> anyhow::Result<u16> {
    run_serve_for_session(host, port, serial, "default").await
}

pub async fn run_serve_with_auth(
    host: &str,
    port: u16,
    serial: Option<String>,
    auth_token: Option<String>,
) -> anyhow::Result<u16> {
    run_serve_for_session_with_auth(host, port, serial, "default", auth_token).await
}

pub async fn run_serve_for_session(
    host: &str,
    port: u16,
    serial: Option<String>,
    session: &str,
) -> anyhow::Result<u16> {
    run_serve_for_session_with_auth(host, port, serial, session, None).await
}

pub async fn run_serve_for_session_with_auth(
    host: &str,
    port: u16,
    serial: Option<String>,
    session: &str,
    auth_token: Option<String>,
) -> anyhow::Result<u16> {
    run_serve_for_session_with_credentials(host, port, serial, session, auth_token, None).await
}

pub async fn run_serve_for_session_with_credentials(
    host: &str,
    port: u16,
    serial: Option<String>,
    session: &str,
    auth_token: Option<String>,
    video_auth_token: Option<String>,
) -> anyhow::Result<u16> {
    run_serve_for_session_with_credentials_and_owner(
        host,
        port,
        serial,
        session,
        auth_token,
        video_auth_token,
        None,
    )
    .await
}

/// Run an client-owned sidecar. When supplied, the owner channel is an OS-backed
/// lifetime lease: owner process exit closes its stdin pipe, releasing this
/// fixed session without relying on an idle timeout or cross-platform PID
/// probing.
pub async fn run_serve_for_session_with_credentials_and_owner(
    host: &str,
    port: u16,
    serial: Option<String>,
    session: &str,
    auth_token: Option<String>,
    video_auth_token: Option<String>,
    owner_shutdown: Option<tokio::sync::oneshot::Receiver<()>>,
) -> anyhow::Result<u16> {
    if auth_token.as_deref().is_some_and(str::is_empty) {
        anyhow::bail!("auth token must not be empty");
    }
    if video_auth_token.as_deref().is_some_and(str::is_empty) {
        anyhow::bail!("video auth token must not be empty");
    }
    if video_auth_token.is_some() && auth_token.is_none() {
        anyhow::bail!("video auth token requires an app auth token");
    }
    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    validate_sidecar_bind(addr, auth_token.as_deref())?;
    let _run_lock = acquire_daemon_run_lock(session).await?;
    let state =
        AppState::for_session_with_credentials(port, serial, session, auth_token, video_auth_token);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let actual = listener.local_addr()?.port();
    // Fix: report the real bound port (not the requested 0).
    state.port.store(actual, Ordering::SeqCst);
    write_daemon_files(actual, session);

    let idle_ms = state.idle_timeout_ms;
    let last_activity = state.last_activity_ms.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();

    if let Some(owner_shutdown) = owner_shutdown {
        let tx = state.shutdown_tx.clone();
        tokio::spawn(async move {
            let _ = owner_shutdown.await;
            tracing::info!("app owner pipe closed; shutting down device sidecar");
            let _ = tx.send(true);
        });
    }

    // Idle watchdog: exit when no activity for idle_timeout_ms.
    if idle_ms > 0 {
        let tx = state.shutdown_tx.clone();
        tokio::spawn(async move {
            let check = Duration::from_millis(idle_ms.clamp(50, 500));
            loop {
                tokio::time::sleep(check).await;
                let last = last_activity.load(Ordering::SeqCst);
                let now = monotonic_ms();
                if now.saturating_sub(last) >= idle_ms {
                    tracing::info!(idle_ms, "agent-mobile serve idle timeout; shutting down");
                    let _ = tx.send(true);
                    break;
                }
            }
        });
    }

    let app = app_router(state);
    tracing::info!("agent-mobile serve listening on http://{host}:{actual}/");

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.changed().await;
        })
        .await;

    clear_daemon_files(session, actual);
    serve_result?;
    Ok(actual)
}

fn validate_sidecar_bind(addr: SocketAddr, _auth_token: Option<&str>) -> anyhow::Result<()> {
    if !addr.ip().is_loopback() {
        anyhow::bail!("the device server may only bind to a loopback address");
    }
    Ok(())
}

/// After its last answer a daemon ends the Runner of an iPhone, which may take ten seconds, and keeps its lock until then.
const ENDING: Duration = Duration::from_secs(15);
/// From the lock to the first answer.
const STARTING: Duration = Duration::from_secs(5);
/// A command may have to start the Runner of an iPhone first. Each stage of that has its own limit, and together they
/// allow about two minutes.
const RPC_LIMIT: Duration = Duration::from_secs(180);
const STATUS_LIMIT: Duration = Duration::from_secs(10);

struct DaemonRunLock {
    // Keep the open file for the lifetime of the server. The OS releases the
    // advisory lock when this process exits, including SIGKILL/TerminateProcess.
    // The path intentionally remains stable so another process cannot lock a
    // replacement inode while the current owner still holds this one.
    _file: std::fs::File,
}

async fn acquire_daemon_run_lock(session: &str) -> anyhow::Result<DaemonRunLock> {
    let dir = daemon_dir(session);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("daemon.run.lock");
    let deadline = Instant::now() + ENDING;
    loop {
        if let Some(mut file) = try_acquire_lock_file(&path)? {
            use std::io::{Seek, Write};
            file.set_len(0)?;
            file.rewind()?;
            writeln!(file, "{}", std::process::id())?;
            file.sync_data()?;
            return Ok(DaemonRunLock { _file: file });
        }
        if daemon_is_alive(session) {
            anyhow::bail!("session {session} already has a running daemon");
        }
        if Instant::now() >= deadline {
            anyhow::bail!("session {session} has a daemon that is still starting or ending");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn try_acquire_lock_file(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => Ok(Some(file)),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
        Err(error) => Err(error),
    }
}

fn daemon_run_lock_is_available(session: &str) -> bool {
    let path = daemon_dir(session).join("daemon.run.lock");
    try_acquire_lock_file(&path).is_ok_and(|lock| lock.is_some())
}

/// Bind on port 0 (ephemeral).
pub async fn run_serve_ephemeral(host: &str, serial: Option<String>) -> anyhow::Result<()> {
    run_serve(host, 0, serial).await?;
    Ok(())
}

/// Read daemon port from disk if present.
pub fn read_daemon_port(session: &str) -> Option<u16> {
    let s = std::fs::read_to_string(daemon_dir(session).join("daemon.port")).ok()?;
    s.trim().parse().ok()
}

pub fn daemon_base_url(session: &str) -> Option<String> {
    read_daemon_port(session).map(|p| format!("http://127.0.0.1:{p}"))
}

/// True if daemon responds to /status.
pub fn daemon_is_alive(session: &str) -> bool {
    let Some(url) = daemon_base_url(session) else {
        return false;
    };
    http_get_json(&format!("{url}/status")).is_ok_and(|status| {
        status.get("service").and_then(serde_json::Value::as_str) == Some("agent-mobile")
            && status.get("session").and_then(serde_json::Value::as_str) == Some(session)
    })
}

pub fn write_port_file_for_test(root: &PathBuf, port: u16) {
    let _ = std::fs::create_dir_all(root);
    let _ = std::fs::write(root.join("daemon.port"), port.to_string());
}

/// Minimal blocking HTTP GET returning body after headers.
pub fn http_get_json(url: &str) -> Result<serde_json::Value, String> {
    let body = http_request("GET", url, None, STATUS_LIMIT)?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// Minimal blocking HTTP POST JSON, for commands to the daemon.
pub fn http_post_json(url: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    post_json(url, body, RPC_LIMIT)
}

fn post_json(
    url: &str,
    body: &serde_json::Value,
    limit: Duration,
) -> Result<serde_json::Value, String> {
    let payload = serde_json::to_string(body).map_err(|e| e.to_string())?;
    let resp = http_request("POST", url, Some(&payload), limit)?;
    serde_json::from_str(&resp).map_err(|e| e.to_string())
}

/// `limit`: how long the daemon may take to answer.
fn http_request(
    method: &str,
    url: &str,
    body: Option<&str>,
    limit: Duration,
) -> Result<String, String> {
    let parsed = parse_http_url(url)?;
    let mut stream =
        std::net::TcpStream::connect(format!("{}:{}", parsed.host, parsed.port.unwrap_or(80)))
            .map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(limit)).ok();
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
    use std::io::{ErrorKind, Read, Write};
    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n",
        parsed.path,
        parsed.host,
        parsed.port.unwrap_or(80)
    );
    if let Some(b) = body {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
        req.push_str("\r\n");
        req.push_str(b);
    } else {
        req.push_str("\r\n");
    }
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut buf = String::new();
    stream
        .read_to_string(&mut buf)
        .map_err(|error| match error.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => format!(
                "the daemon did not answer within {} s and may still be working on it",
                limit.as_secs()
            ),
            _ => error.to_string(),
        })?;
    if let Some(idx) = buf.find("\r\n\r\n") {
        Ok(buf[idx + 4..].to_string())
    } else {
        Ok(buf)
    }
}

struct UrlParts {
    host: String,
    port: Option<u16>,
    path: String,
}

fn parse_http_url(url: &str) -> Result<UrlParts, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "only http supported".to_string())?;
    let (hostport, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".into()),
    };
    let (host, port) = if let Some((h, p)) = hostport.split_once(':') {
        (h.to_string(), Some(p.parse().map_err(|e| format!("{e}"))?))
    } else {
        (hostport.to_string(), None)
    };
    Ok(UrlParts { host, port, path })
}

/// Ensure a daemon is running; auto-start if needed. Returns base URL.
pub fn ensure_daemon(serial: Option<&str>, session: &str) -> Result<String, String> {
    if let Some(url) = active_daemon_url(serial, session)? {
        return Ok(url);
    }

    let dir = daemon_dir(session);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let lock_path = dir.join("daemon.start.lock");
    let deadline = Instant::now() + 2 * (ENDING + STARTING);
    // The system releases it when this process ends, however it ends.
    let _start_lock = loop {
        let lock = try_acquire_lock_file(&lock_path);
        if let Some(lock) = lock.map_err(|error| format!("lock the daemon start: {error}"))? {
            break lock;
        }
        if let Some(url) = active_daemon_url(serial, session)? {
            return Ok(url);
        }
        if Instant::now() >= deadline {
            return Err("another command is still starting the daemon".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    // Another client may have completed startup just before we acquired the lock.
    if let Some(url) = active_daemon_url(serial, session)? {
        return Ok(url);
    }
    // Auto-start
    let bin = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("--session")
        .arg(session)
        .arg("serve")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(s) = serial {
        cmd.arg("--serial").arg(s);
    }
    // Propagate fake mode + home + idle timeout so child matches client.
    for key in [
        "AGENT_MOBILE_FAKE_DEVICE",
        "AGENT_MOBILE_HOME",
        "AGENT_MOBILE_IDLE_TIMEOUT_MS",
        "AGENT_MOBILE_SERIAL",
        "AGENT_MOBILE_SESSION",
    ] {
        if let Ok(v) = std::env::var(key) {
            cmd.env(key, v);
        }
    }
    #[cfg(target_os = "macos")]
    keep_open_files_from_children();
    let mut daemon = cmd
        .spawn()
        .map_err(|e| format!("spawn serve failed: {e}"))?;

    let deadline = Instant::now() + ENDING + STARTING;
    let mut has_ended = false;
    while !has_ended && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        has_ended = !matches!(daemon.try_wait(), Ok(None));
        if let Some(url) = active_daemon_url(serial, session)? {
            return Ok(url);
        }
    }
    Err("daemon did not become ready".into())
}

/// The daemon outlives this command. Whoever ran the command may have left it a pipe of its own by accident, and would
/// wait for the end of that pipe as long as the daemon has it.
#[cfg(target_os = "macos")]
fn keep_open_files_from_children() {
    let Ok(open) = std::fs::read_dir("/dev/fd") else {
        return;
    };
    let numbers = open.filter_map(|file| file.ok()?.file_name().to_str()?.parse::<i32>().ok());
    for number in numbers.filter(|number| *number > 2) {
        // SAFETY: changes one flag of the number. One that is closed by now only gives an error.
        unsafe { libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

fn active_daemon_url(serial: Option<&str>, session: &str) -> Result<Option<String>, String> {
    let Some(url) = daemon_base_url(session) else {
        return Ok(None);
    };
    let Ok(status) = http_get_json(&format!("{url}/status")) else {
        return Ok(None);
    };
    if status.get("service").and_then(serde_json::Value::as_str) != Some("agent-mobile") {
        return Err(format!(
            "daemon metadata for session {session} points to another service"
        ));
    }
    let running_session = status.get("session").and_then(serde_json::Value::as_str);
    if running_session != Some(session) {
        return Err(format!(
            "daemon metadata for session {session} points to a different live session"
        ));
    }
    let expected_binary_id = current_executable_identity();
    let running_binary_id = status.get("binary_id").and_then(serde_json::Value::as_str);
    if running_binary_id != Some(expected_binary_id.as_str()) {
        stop_incompatible_daemon(&url, session, running_binary_id, &expected_binary_id)?;
        return Ok(None);
    }
    if let Some(requested) = serial {
        match status.get("serial").and_then(serde_json::Value::as_str) {
            Some(running) if running != requested => {
                return Err(format!(
                    "session {session} is already bound to device {running}, not {requested}"
                ));
            }
            // A daemon may have been started by a device-independent command.
            // The RPC handler atomically pins it to the first requested serial.
            None => {}
            _ => {}
        }
    }
    Ok(Some(url))
}

fn stop_incompatible_daemon(
    url: &str,
    session: &str,
    running_binary_id: Option<&str>,
    expected_binary_id: &str,
) -> Result<(), String> {
    let close = post_json(
        &format!("{url}/api/rpc"),
        &serde_json::to_value(RpcRequest {
            verb: "close".into(),
            params: json!({}),
        })
        .map_err(|error| error.to_string())?,
        STATUS_LIMIT,
    );
    if let Err(error) = close {
        if http_get_json(&format!("{url}/status")).is_err() {
            return Ok(());
        }
        return Err(format!(
            "session {session} daemon uses an incompatible binary ({running_binary_id:?}, expected {expected_binary_id}) and could not be stopped: {error}"
        ));
    }

    let deadline = Instant::now() + ENDING;
    while Instant::now() < deadline {
        if daemon_base_url(session).is_none() && daemon_run_lock_is_available(session) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(format!(
        "session {session} daemon uses an incompatible binary ({running_binary_id:?}, expected {expected_binary_id}) and did not stop"
    ))
}

/// Call daemon RPC; ensures daemon is up first.
pub fn daemon_rpc(
    mut req: RpcRequest,
    serial: Option<&str>,
    session: &str,
) -> Result<serde_json::Value, String> {
    let url = ensure_daemon(serial, session)?;
    if let Some(serial) = serial {
        if req.params.is_null() {
            req.params = json!({});
        }
        let params = req
            .params
            .as_object_mut()
            .ok_or_else(|| format!("daemon RPC params for {} must be a JSON object", req.verb))?;
        params.insert(
            RPC_SERIAL_PARAM.to_string(),
            serde_json::Value::String(serial.to_string()),
        );
    }
    http_post_json(
        &format!("{url}/api/rpc"),
        &serde_json::to_value(req).map_err(|error| error.to_string())?,
    )
}

/// Close an existing session daemon without starting a new one.
pub fn close_daemon(session: &str) -> Result<serde_json::Value, String> {
    let Some(url) = daemon_base_url(session) else {
        return Ok(crate::json_out::json_ok(json!({
            "closed": false,
            "session": session,
            "reason": "not running",
        })));
    };
    let status = http_get_json(&format!("{url}/status"))?;
    if status.get("session").and_then(serde_json::Value::as_str) != Some(session) {
        return Err(format!(
            "daemon at {url} does not belong to session {session}"
        ));
    }
    http_post_json(
        &format!("{url}/api/rpc"),
        &serde_json::to_value(RpcRequest {
            verb: "close".into(),
            params: json!({}),
        })
        .map_err(|error| error.to_string())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[test]
    fn daemon_run_lock_is_process_owned_and_keeps_a_stable_path() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("daemon.run.lock");

        let first = try_acquire_lock_file(&path)
            .unwrap()
            .expect("first owner acquires the run lock");
        assert!(path.exists());
        assert!(
            try_acquire_lock_file(&path).unwrap().is_none(),
            "a concurrent owner must not acquire the same stable lock file"
        );

        drop(first);
        let replacement = try_acquire_lock_file(&path)
            .unwrap()
            .expect("closing the owner handle releases the OS lock immediately");
        assert!(
            path.exists(),
            "the lock path must remain stable instead of being unlinked after unlock"
        );
        drop(replacement);
    }

    /// Whoever gives up too early does it again, and the phone is tapped twice.
    #[test]
    fn a_command_has_the_time_that_starting_the_runner_takes() {
        use std::io::{Read, Write};
        let daemon = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/rpc", daemon.local_addr().unwrap());
        std::thread::spawn(move || loop {
            let mut client = daemon.accept().unwrap().0;
            let _ = client.read(&mut [0; 1_024]);
            std::thread::sleep(Duration::from_secs(11));
            let _ = client.write_all(b"HTTP/1.1 200 OK\r\n\r\n{\"success\":true}");
        });
        let slow = http_post_json(&url, &json!({"verb": "tap"}));
        assert_eq!(slow, Ok(json!({"success": true})));
        let too_slow = post_json(&url, &json!({"verb": "tap"}), Duration::from_secs(1));
        assert!(too_slow.unwrap_err().contains("may still be working on it"));
    }

    /// Whoever starts a daemon waits for the file and reads it at once.
    #[test]
    fn a_published_file_is_never_seen_half_written() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("daemon.port");
        let is_done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut seen = Vec::new();
                while !is_done.load(Ordering::SeqCst) {
                    seen.extend(std::fs::read_to_string(&path));
                }
                seen
            });
            for _ in 0..500 {
                publish(&path, "50123").unwrap();
                std::fs::remove_file(&path).unwrap();
            }
            is_done.store(true, Ordering::SeqCst);
            let seen = reader.join().unwrap();
            assert!(seen.iter().all(|text| text == "50123"), "{seen:?}");
        });
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn status_and_api_root() {
        let state = AppState::new(12345, Some("fake".into()));
        let app = app_router(state);
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(res.status().is_success());
        let body = axum::body::to_bytes(res.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["service"], "agent-mobile");
        assert_eq!(v["binary_id"], current_executable_identity());
        assert_eq!(v["port"], 12345);

        let res = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(res.status().is_success());
        assert_eq!(
            res.headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let body = axum::body::to_bytes(res.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let root: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(root["service"], "agent-mobile");
        assert_eq!(root["kind"], "device-sidecar");
        assert_eq!(root["api"]["devices"], "/api/devices");
        assert_eq!(root["api"]["doctor"], "/api/doctor");
    }

    #[tokio::test]
    async fn server_http_endpoints_return_json_envelopes() {
        let app = app_router(AppState::new(12345, Some("fake".into())));

        for path in ["/api/devices", "/api/doctor"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "path={path}");
            let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert!(value["success"].is_boolean(), "path={path}: {value}");
            if path == "/api/doctor" {
                assert_eq!(value["data"]["rust_binary"], "agent-mobile");
            }
        }
    }

    #[tokio::test]
    async fn optional_auth_protects_api_but_not_health_or_legacy_status() {
        let state = AppState::for_session_with_auth(
            12345,
            Some("fake".into()),
            "client",
            Some("client-secret".into()),
        );
        let app = app_router(state);

        for path in ["/health", "/status"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "path={path}");
        }

        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let malformed_unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/rpc")
                    .header(axum::http::header::CONTENT_TYPE, "application/json")
                    .body(Body::from("not-json"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(malformed_unauthorized.status(), StatusCode::UNAUTHORIZED);

        let authorized = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header(axum::http::header::AUTHORIZATION, "Bearer client-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authorized.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn unauthenticated_api_rejects_foreign_origins_but_app_token_allows_them() {
        let public_app = app_router(AppState::new(12345, Some("fake".into())));
        let foreign = public_app
            .oneshot(
                Request::builder()
                    .uri("/api/devices")
                    .header(ORIGIN, "https://example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN);

        let protected_app = app_router(AppState::for_session_with_auth(
            12345,
            Some("fake".into()),
            "client",
            Some("client-secret".into()),
        ));
        let local_client = protected_app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header(ORIGIN, "null")
                    .header(axum::http::header::AUTHORIZATION, "Bearer client-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(local_client.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn optional_auth_protects_websockets_with_query_token() {
        let state = AppState::for_session_with_auth(
            0,
            Some("fake".into()),
            "client",
            Some("client-secret".into()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router(state)).await.unwrap();
        });

        let unauthorized = tokio::task::spawn_blocking(move || {
            tungstenite::connect(format!("ws://127.0.0.1:{port}/ws/video?token=wrong"))
                .expect_err("wrong token must reject the WebSocket handshake")
        })
        .await
        .unwrap();
        match unauthorized {
            tungstenite::Error::Http(response) => {
                assert_eq!(response.status(), StatusCode::UNAUTHORIZED)
            }
            error => panic!("unexpected WebSocket error: {error}"),
        }

        tokio::task::spawn_blocking(move || {
            let (mut socket, response) = tungstenite::connect(format!(
                "ws://127.0.0.1:{port}/ws/video?token=client-secret"
            ))
            .expect("correct query token must complete the WebSocket handshake");
            assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
            socket.close(None).unwrap();
        })
        .await
        .unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn video_credential_cannot_open_control_and_app_credential_cannot_open_video() {
        let state = AppState::for_session_with_credentials(
            0,
            Some("fake".into()),
            "client",
            Some("app-secret".into()),
            Some("video-secret".into()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router(state)).await.unwrap();
        });

        let checks = tokio::task::spawn_blocking(move || {
            let (mut video, video_response) =
                tungstenite::connect(format!("ws://127.0.0.1:{port}/ws/video?token=video-secret"))
                    .expect("video credential must open only the video socket");
            assert_eq!(video_response.status(), StatusCode::SWITCHING_PROTOCOLS);
            video.close(None).unwrap();

            for url in [
                format!("ws://127.0.0.1:{port}/ws/control?token=video-secret"),
                format!("ws://127.0.0.1:{port}/ws/video?token=app-secret"),
            ] {
                let error = tungstenite::connect(url)
                    .expect_err("a credential must not cross its socket scope");
                match error {
                    tungstenite::Error::Http(response) => {
                        assert_eq!(response.status(), StatusCode::UNAUTHORIZED)
                    }
                    other => panic!("unexpected WebSocket error: {other}"),
                }
            }

            let (mut control, control_response) =
                tungstenite::connect(format!("ws://127.0.0.1:{port}/ws/control?token=app-secret"))
                    .expect("app credential must open the control socket");
            assert_eq!(control_response.status(), StatusCode::SWITCHING_PROTOCOLS);
            control.close(None).unwrap();
        })
        .await;
        checks.unwrap();
        server.abort();
    }

    #[test]
    fn sidecar_bind_is_strictly_loopback_even_with_an_app_credential() {
        let non_loopback: SocketAddr = "0.0.0.0:8765".parse().unwrap();
        assert!(validate_sidecar_bind(non_loopback, None).is_err());
        assert!(validate_sidecar_bind(non_loopback, Some("app-secret")).is_err());

        let loopback: SocketAddr = "127.0.0.1:8765".parse().unwrap();
        assert!(validate_sidecar_bind(loopback, None).is_ok());
        let ipv6_loopback: SocketAddr = "[::1]:8765".parse().unwrap();
        assert!(validate_sidecar_bind(ipv6_loopback, Some("app-secret")).is_ok());
    }

    #[tokio::test]
    async fn bind_port_zero_reports_actual_in_status() {
        // Prove AppState.port is updated after bind (the run_serve path stores local_addr).
        let state = AppState::new(0, Some("fake-device-001".into()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let actual = listener.local_addr().unwrap().port();
        state.port.store(actual, Ordering::SeqCst);
        assert_ne!(actual, 0);
        assert_eq!(state.port_u16(), actual);

        let app = app_router(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(res.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["port"].as_u64().unwrap() as u16, actual);
        let _ = listener;
    }

    #[test]
    fn unbound_state_can_bind_once_to_an_explicit_serial() {
        let state = AppState::new(0, None);
        assert_eq!(state.serial(), None);

        state.bind_serial("device-A").unwrap();
        assert_eq!(state.serial().as_deref(), Some("device-A"));
        state.bind_serial("device-A").unwrap();

        let error = state.bind_serial("device-B").unwrap_err();
        assert!(
            error.contains("already bound to device device-A"),
            "{error}"
        );
        assert_eq!(state.serial().as_deref(), Some("device-A"));
    }

    #[test]
    fn lazy_default_attachment_binds_the_daemon_serial() {
        let state = AppState::new(0, None);
        *state.device.lock() = Some(Arc::new(crate::device::FakeDevice::new("device-A")));

        let attached = state.ensure_device().unwrap();

        assert_eq!(attached.serial(), "device-A");
        assert_eq!(state.serial().as_deref(), Some("device-A"));
    }
}
