//! iOS `Device` implementation backed by a JSON-RPC XCTest Runner.
//!
//! `IosHostStack` is the single host-system seam. Production implementations
//! own pairing, installation, XCTest launch and port forwarding; tests inject a
//! local WebSocket endpoint without knowing any of those details.

use super::{
    ControlNode, Device, DeviceError, DeviceInfo, InputEvent, Platform, Rect, Screenshot,
    VideoSubscription,
};
use crate::video_frame::{parse_video_frame, FrameFlags, VideoFrame};
use base64::Engine;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// The Runner takes a whole screenshot to tell its size.
const CONNECT_LIMIT: Duration = Duration::from_secs(15);

type VideoSubscribers = Arc<Mutex<Vec<(u64, SyncSender<Vec<u8>>)>>>;

/// Physical screen metadata returned by the Runner attachment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct IosScreenMetrics {
    pub width_pixels: u32,
    pub height_pixels: u32,
    /// UIKit points multiplied by this value become physical pixels.
    pub scale: f64,
}

impl IosScreenMetrics {
    fn normalized(self, x: i32, y: i32) -> (f64, f64) {
        let width = self.width_pixels.max(1) as f64;
        let height = self.height_pixels.max(1) as f64;
        (
            (f64::from(x) / width).clamp(0.0, 1.0),
            (f64::from(y) / height).clamp(0.0, 1.0),
        )
    }

    fn validate(self) -> Result<Self, DeviceError> {
        if self.width_pixels == 0 || self.height_pixels == 0 {
            return Err(DeviceError::msg("iOS Runner reported an empty screen"));
        }
        if !self.scale.is_finite() || self.scale <= 0.0 {
            return Err(DeviceError::msg(
                "iOS Runner reported an invalid screen scale",
            ));
        }
        Ok(self)
    }
}

/// Transport chosen by the host stack for the attached OS version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IosTransportBackend {
    /// iOS 17+ RemoteXPC/CoreDevice software tunnel.
    UserspaceTunnel,
    /// iOS 16 and older lockdown + DTX path.
    ClassicLockdown,
    /// Test-only endpoint supplied by a local fixture.
    LocalMock,
}

/// Result of `IosHostStack::attach`: a host-forwarded Runner endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IosAttachment {
    pub endpoint: String,
    pub metrics: IosScreenMetrics,
    pub backend: IosTransportBackend,
    /// Per-session bearer used by the device-side Runner before accepting any
    /// automation or video command. Configured local test endpoints may omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
}

/// Signing inputs accepted by the production Runner build/install flow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IosSigningConfig {
    pub team_id: Option<String>,
    pub signing_identity: Option<String>,
    pub provisioning_profile: Option<String>,
    pub p12_path: Option<String>,
}

/// Host-side health surfaced by `agent-mobile ios doctor`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IosDoctorReport {
    pub serial: String,
    pub paired: bool,
    pub developer_mode: Option<bool>,
    pub product_version: Option<String>,
    pub runner_installed: Option<bool>,
    pub profile_expires_at: Option<String>,
    pub backend: Option<IosTransportBackend>,
    /// Whether an iOS 17+ CoreDevice/RSD userspace tunnel probe succeeded.
    /// `None` means the selected backend does not require that tunnel.
    pub tunnel_available: Option<bool>,
    pub notes: Vec<String>,
}

/// The only new seam that talks to host/device infrastructure.
///
/// Defaults deliberately report `Unsupported`; a test fake only needs to
/// provide `attach`, while the production stack overrides lifecycle methods.
pub trait IosHostStack: Send + Sync {
    fn attach(&self, serial: &str) -> Result<IosAttachment, DeviceError>;

    fn list_devices(&self) -> Result<Vec<DeviceInfo>, DeviceError> {
        Ok(Vec::new())
    }

    fn install_app(&self, _serial: &str, _path: &str) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("iOS application install".into()))
    }

    fn uninstall_app(&self, _serial: &str, _bundle_id: &str) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("iOS application uninstall".into()))
    }

    fn install_runner(
        &self,
        _serial: &str,
        _runner_path: &str,
        _signing: &IosSigningConfig,
    ) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("iOS Runner install".into()))
    }

    fn launch_runner(&self, serial: &str) -> Result<IosAttachment, DeviceError> {
        self.attach(serial)
    }

    /// Whether the Runner could start. Starts nothing on the phone.
    fn check_runner(&self, _serial: &str) -> Result<(), DeviceError> {
        Ok(())
    }

    /// `Ok` when no Runner is left on the phone, also if none was there.
    fn stop_runner(&self, _serial: &str) -> Result<(), DeviceError> {
        Ok(())
    }

    fn doctor(&self, serial: &str) -> Result<IosDoctorReport, DeviceError> {
        Ok(IosDoctorReport {
            serial: serial.to_string(),
            notes: vec!["host stack does not expose diagnostics".into()],
            ..IosDoctorReport::default()
        })
    }
}

/// iOS implementation of the existing synchronous, coarse-grained `Device` seam.
pub struct IosDevice {
    serial: String,
    host: Arc<dyn IosHostStack>,
    runner_access: Arc<Mutex<()>>,
    metrics: Mutex<Option<IosScreenMetrics>>,
    stream_on: Arc<AtomicBool>,
    video_worker_alive: Arc<AtomicBool>,
    video_worker_started: AtomicBool,
    video_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    video_subscriber_seq: AtomicU64,
    video_subscribers: VideoSubscribers,
    video_command_tx: mpsc::Sender<String>,
    video_command_rx: Arc<Mutex<Option<mpsc::Receiver<String>>>>,
}

impl IosDevice {
    pub fn with_host(
        serial: impl Into<String>,
        host: Arc<dyn IosHostStack>,
    ) -> Result<Self, DeviceError> {
        let serial = serial.into();
        if serial.is_empty() {
            return Err(DeviceError::msg("iOS device serial must not be empty"));
        }
        let (video_command_tx, video_command_rx) = mpsc::channel();
        Ok(Self {
            serial,
            host,
            runner_access: Arc::new(Mutex::new(())),
            metrics: Mutex::new(None),
            stream_on: Arc::new(AtomicBool::new(false)),
            video_worker_alive: Arc::new(AtomicBool::new(true)),
            video_worker_started: AtomicBool::new(false),
            video_worker: Mutex::new(None),
            video_subscriber_seq: AtomicU64::new(1),
            video_subscribers: Arc::new(Mutex::new(Vec::new())),
            video_command_tx,
            video_command_rx: Arc::new(Mutex::new(Some(video_command_rx))),
        })
    }

    pub fn metrics(&self) -> Result<IosScreenMetrics, DeviceError> {
        let _runner_guard = self.runner_access.lock();
        self.attachment().map(|attachment| attachment.metrics)
    }

    pub fn subscribe_video(&self) -> Result<VideoSubscription, DeviceError> {
        let (sender, receiver) = mpsc::sync_channel(4);
        let subscriber_id = self.video_subscriber_seq.fetch_add(1, Ordering::SeqCst);
        self.video_subscribers.lock().push((subscriber_id, sender));
        if let Err(error) = self.ensure_video_worker() {
            self.video_subscribers
                .lock()
                .retain(|(id, _)| *id != subscriber_id);
            return Err(error);
        }
        let subscribers = Arc::downgrade(&self.video_subscribers);
        Ok(VideoSubscription::with_drop(receiver, move || {
            if let Some(subscribers) = subscribers.upgrade() {
                subscribers.lock().retain(|(id, _)| *id != subscriber_id);
            }
        }))
    }

    pub fn request_keyframe(&self) -> Result<(), DeviceError> {
        self.video_command_tx
            .send("request_keyframe".into())
            .map_err(|_| DeviceError::msg("iOS video worker stopped"))
    }

    fn ensure_video_worker(&self) -> Result<(), DeviceError> {
        if self.video_worker_started.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let command_rx = self
            .video_command_rx
            .lock()
            .take()
            .ok_or_else(|| DeviceError::msg("iOS video worker receiver is unavailable"))?;
        let host = self.host.clone();
        let runner_access = self.runner_access.clone();
        let serial = self.serial.clone();
        let stream_on = self.stream_on.clone();
        let worker_alive = self.video_worker_alive.clone();
        let subscribers = self.video_subscribers.clone();
        let worker = std::thread::Builder::new()
            .name(format!("agent-mobile-ios-video-{serial}"))
            .spawn(move || {
                ios_video_worker(
                    host,
                    runner_access,
                    serial,
                    stream_on,
                    worker_alive,
                    subscribers,
                    command_rx,
                )
            })
            .map_err(|error| {
                self.video_worker_started.store(false, Ordering::SeqCst);
                DeviceError::msg(format!("start iOS video worker: {error}"))
            })?;
        *self.video_worker.lock() = Some(worker);
        Ok(())
    }

    fn attachment(&self) -> Result<IosAttachment, DeviceError> {
        // Re-attach for every coarse command. Production stacks cheaply return
        // the live forward, and can recreate a crashed Runner before retrying.
        let attachment = self.host.attach(&self.serial)?;
        validate_ws_endpoint(&attachment.endpoint)?;
        let metrics = attachment.metrics.validate()?;
        *self.metrics.lock() = Some(metrics);
        Ok(IosAttachment {
            metrics,
            ..attachment
        })
    }

    fn rpc(&self, method: &str, params: Value) -> Result<Value, DeviceError> {
        let _runner_guard = self.runner_access.lock();
        let attachment = self.attachment()?;
        self.rpc_with_attachment(&attachment, method, params)
    }

    fn rpc_with_attachment(
        &self,
        attachment: &IosAttachment,
        method: &str,
        params: Value,
    ) -> Result<Value, DeviceError> {
        let limit = rpc_timeout(&params);
        let token = attachment.auth_token.as_deref();
        Ok(call_runner(
            &attachment.endpoint,
            token,
            method,
            params,
            limit,
        )?)
    }

    fn gesture_params(metrics: IosScreenMetrics, x: i32, y: i32) -> Value {
        let (x, y) = metrics.normalized(x, y);
        json!({"x": x, "y": y, "realCoordinates": 0})
    }

    fn drag_params(
        metrics: IosScreenMetrics,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Value {
        let (from_x, from_y) = metrics.normalized(x1, y1);
        let (to_x, to_y) = metrics.normalized(x2, y2);
        json!({
            "fromX": from_x,
            "fromY": from_y,
            "toX": to_x,
            "toY": to_y,
            "duration": duration_ms as f64 / 1_000.0,
            "realCoordinates": 0,
        })
    }
}

fn rpc_timeout(params: &Value) -> Duration {
    let gesture_seconds = params
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(0.0)
        .min(300.0);
    Duration::from_secs_f64(15.0 + gesture_seconds)
}

impl Device for IosDevice {
    fn platform(&self) -> Platform {
        Platform::Ios
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn ensure_ready(&self) -> Result<(), DeviceError> {
        let _runner_guard = self.runner_access.lock();
        self.attachment().map(|_| ())
    }

    fn tap(&self, x: i32, y: i32) -> Result<(), DeviceError> {
        let _runner_guard = self.runner_access.lock();
        let attachment = self.attachment()?;
        self.rpc_with_attachment(
            &attachment,
            "/runner/tap",
            Self::gesture_params(attachment.metrics, x, y),
        )?;
        Ok(())
    }

    fn long_click(&self, x: i32, y: i32, duration_ms: u64) -> Result<(), DeviceError> {
        let _runner_guard = self.runner_access.lock();
        let attachment = self.attachment()?;
        let mut params = Self::gesture_params(attachment.metrics, x, y);
        params["duration"] = json!(duration_ms as f64 / 1_000.0);
        self.rpc_with_attachment(&attachment, "/runner/longPress", params)?;
        Ok(())
    }

    fn swipe(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError> {
        let _runner_guard = self.runner_access.lock();
        let attachment = self.attachment()?;
        self.rpc_with_attachment(
            &attachment,
            "/runner/drag",
            Self::drag_params(attachment.metrics, x1, y1, x2, y2, duration_ms),
        )?;
        Ok(())
    }

    fn drag(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError> {
        self.swipe(x1, y1, x2, y2, duration_ms)
    }

    fn send_text(&self, text: &str) -> Result<(), DeviceError> {
        self.rpc("/runner/typeText", json!({"content": text}))?;
        Ok(())
    }

    fn send_key(&self, key: &str) -> Result<(), DeviceError> {
        let (method, name) = match key.to_ascii_lowercase().as_str() {
            "home" => ("/runner/pressButton", "home"),
            "volume_up" | "volumeup" => ("/runner/pressButton", "volumeUp"),
            "volume_down" | "volumedown" => ("/runner/pressButton", "volumeDown"),
            "enter" | "return" => ("/runner/pressKey", "return"),
            "back" | "escape" => ("/runner/pressKey", "back"),
            other => {
                return Err(DeviceError::Unsupported(format!(
                    "iOS key '{other}' (supported: back, enter, home, volume_up, volume_down)"
                )))
            }
        };
        self.rpc(method, json!({"name": name}))?;
        Ok(())
    }

    fn screenshot(&self, path: &str) -> Result<Screenshot, DeviceError> {
        let _runner_guard = self.runner_access.lock();
        let attachment = self.attachment()?;
        let result = self.rpc_with_attachment(&attachment, "/runner/screenshot", json!({}))?;
        let encoded = result
            .as_str()
            .or_else(|| result.get("base64").and_then(Value::as_str))
            .ok_or_else(|| DeviceError::msg("iOS screenshot result is not base64"))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .map_err(|error| DeviceError::msg(format!("decode iOS screenshot: {error}")))?;
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| DeviceError::msg(error.to_string()))?;
            }
        }
        std::fs::write(path, &bytes).map_err(|error| DeviceError::msg(error.to_string()))?;
        let (width, height) = super::image_dimensions(&bytes).unwrap_or((
            attachment.metrics.width_pixels,
            attachment.metrics.height_pixels,
        ));
        Ok(Screenshot {
            path: path.into(),
            width,
            height,
        })
    }

    fn get_control_tree(&self) -> Result<ControlNode, DeviceError> {
        let _runner_guard = self.runner_access.lock();
        let attachment = self.attachment()?;
        let value =
            self.rpc_with_attachment(&attachment, "/runner/getUITree", json!({"elem_id": ""}))?;
        map_ios_control_tree(&value, attachment.metrics.scale)
    }

    fn start_app(&self, bundle_id: &str) -> Result<(), DeviceError> {
        self.rpc("/runner/launchApp", json!({"bundleId": bundle_id}))?;
        Ok(())
    }

    fn stop_app(&self, bundle_id: &str) -> Result<(), DeviceError> {
        self.rpc("/runner/terminateApp", json!({"bundleId": bundle_id}))?;
        Ok(())
    }

    fn install_app(&self, path: &str) -> Result<(), DeviceError> {
        self.host.install_app(&self.serial, path)
    }

    fn uninstall_app(&self, bundle_id: &str) -> Result<(), DeviceError> {
        self.host.uninstall_app(&self.serial, bundle_id)
    }

    fn shell(&self, _command: &str) -> Result<String, DeviceError> {
        Err(DeviceError::Unsupported("iOS shell".into()))
    }

    fn push(&self, _local: &str, _remote: &str) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("iOS push".into()))
    }

    fn pull(&self, _remote: &str, _local: &str) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("iOS pull".into()))
    }

    fn stream_start(&self) -> Result<(), DeviceError> {
        self.stream_on.store(true, Ordering::SeqCst);
        self.ensure_video_worker()
    }

    fn stream_stop(&self) -> Result<(), DeviceError> {
        self.stream_on.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn stream_enabled(&self) -> bool {
        self.stream_on.load(Ordering::SeqCst)
    }

    fn inject_event(&self, event: &InputEvent) -> Result<(), DeviceError> {
        match event {
            InputEvent::Tap { point } => self.tap(point.x, point.y),
            InputEvent::LongClick { point, duration_ms } => {
                self.long_click(point.x, point.y, *duration_ms)
            }
            InputEvent::Swipe {
                from,
                to,
                duration_ms,
            } => self.swipe(from.x, from.y, to.x, to.y, *duration_ms),
            InputEvent::Drag {
                from,
                to,
                duration_ms,
            } => self.drag(from.x, from.y, to.x, to.y, *duration_ms),
            InputEvent::Text { text } => self.send_text(text),
            InputEvent::Key { key } => self.send_key(key),
        }
    }

    fn video_format(&self) -> Option<super::VideoFormat> {
        let _runner_guard = self.runner_access.lock();
        let metrics = self
            .attachment()
            .ok()
            .map(|attachment| attachment.metrics)
            .or_else(|| *self.metrics.lock())?;
        Some(super::VideoFormat {
            screen_width: metrics.width_pixels,
            screen_height: metrics.height_pixels,
            video_width: metrics.width_pixels,
            video_height: metrics.height_pixels,
            rotation: 0,
            mime: "video/avc".into(),
        })
    }

    fn subscribe_video(&self) -> Result<VideoSubscription, DeviceError> {
        IosDevice::subscribe_video(self)
    }

    fn request_keyframe(&self) -> Result<(), DeviceError> {
        IosDevice::request_keyframe(self)
    }
}

impl Drop for IosDevice {
    fn drop(&mut self) {
        self.stream_on.store(false, Ordering::SeqCst);
        self.video_worker_alive.store(false, Ordering::SeqCst);
        if let Some(worker) = self.video_worker.get_mut().take() {
            let _ = worker.join();
        }
    }
}

pub(crate) fn validate_ws_endpoint(endpoint: &str) -> Result<(), DeviceError> {
    let uri: http::Uri = endpoint
        .parse()
        .map_err(|error| DeviceError::msg(format!("invalid iOS Runner endpoint: {error}")))?;
    let is_loopback = uri.host().is_some_and(|host| {
        let host = host.trim_matches(['[', ']']);
        host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    });
    if uri.scheme_str() != Some("ws") || !is_loopback {
        return Err(DeviceError::msg(
            "iOS Runner endpoint must be an unencrypted loopback ws:// URL",
        ));
    }
    Ok(())
}

fn connect_ws(
    endpoint: &str,
    auth_token: Option<&str>,
) -> Result<WebSocket<TcpStream>, DeviceError> {
    validate_ws_endpoint(endpoint)?;
    Ok(greet_runner(
        endpoint,
        auth_token,
        Instant::now() + CONNECT_LIMIT,
    )?)
}

/// Why a request to the Runner has no result.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(super) enum CallError {
    /// It was not sent.
    #[error("connect iOS Runner: {0}")]
    Gone(String),
    /// Not sent either: a Runner answers, but it was started by somebody else.
    #[error("iOS Runner authentication failed")]
    Stranger,
    /// It was sent, and the connection closed before the answer.
    #[error("read iOS Runner response: {0}")]
    Lost(String),
    /// It was sent, and the time is over.
    #[error("the iOS Runner did not answer in time")]
    Slow,
    /// The Runner is there and answered, but in a way this side cannot read.
    #[error("read iOS Runner response: {0}")]
    Garbled(String),
    #[error("iOS Runner error: {0}")]
    Refused(Value),
}

impl From<CallError> for DeviceError {
    fn from(error: CallError) -> Self {
        Self::msg(error.to_string())
    }
}

/// One request over a connection of its own. Ends within `limit`.
pub(super) fn call_runner(
    endpoint: &str,
    auth_token: Option<&str>,
    method: &str,
    params: Value,
    limit: Duration,
) -> Result<Value, CallError> {
    let deadline = Instant::now() + limit;
    let mut socket = greet_runner(endpoint, auth_token, deadline)?;
    ask_runner(&mut socket, method, params, deadline)
}

/// Over a connection that has been greeted.
pub(super) fn ask_runner(
    socket: &mut WebSocket<TcpStream>,
    method: &str,
    params: Value,
    deadline: Instant,
) -> Result<Value, CallError> {
    const ID: u64 = 1;
    let request = json!({"jsonrpc": "2.0", "id": ID, "method": method, "params": params});
    let lost = |error: tungstenite::Error| CallError::Lost(error.to_string());
    socket
        .send(Message::Text(request.to_string().into()))
        .map_err(lost)?;
    loop {
        let Some(text) = next_text(socket, deadline)? else {
            return Err(CallError::Lost("closed before the answer".into()));
        };
        let mut answer: Value = serde_json::from_str(&text)
            .map_err(|error| CallError::Garbled(format!("invalid JSON: {error}")))?;
        if answer["id"] != ID {
            continue;
        }
        if let Some(error) = answer.get_mut("error") {
            return Err(CallError::Refused(error.take()));
        }
        return match answer.get_mut("result") {
            Some(result) => Ok(result.take()),
            None => Err(CallError::Garbled("no result in the answer".into())),
        };
    }
}

/// Connects and proves who is asking.
pub(super) fn greet_runner(
    endpoint: &str,
    auth_token: Option<&str>,
    deadline: Instant,
) -> Result<WebSocket<TcpStream>, CallError> {
    let gone = |error: &dyn std::fmt::Display| CallError::Gone(error.to_string());
    let address = loopback_address(endpoint)?;
    let stream = TcpStream::connect(address).map_err(|error| gone(&error))?;
    let _ = stream.set_read_timeout(time_left(deadline));
    let _ = stream.set_write_timeout(time_left(deadline));
    let (mut socket, _) = tungstenite::client(endpoint, stream).map_err(|error| gone(&error))?;
    let Some(auth_token) = auth_token else {
        return Ok(socket);
    };
    socket
        .send(Message::Text(format!("auth:{auth_token}").into()))
        .map_err(|error| gone(&error))?;
    loop {
        let answer = next_text(&mut socket, deadline).map_err(|error| gone(&error))?;
        match answer.as_deref() {
            Some("auth_ok") => return Ok(socket),
            Some("auth_failed") => return Err(CallError::Stranger),
            Some(_) => {}
            None => return Err(CallError::Gone("closed during authentication".into())),
        }
    }
}

fn loopback_address(endpoint: &str) -> Result<SocketAddr, CallError> {
    let gone = |error: &dyn std::fmt::Display| CallError::Gone(error.to_string());
    let uri: http::Uri = endpoint.parse().map_err(|error| gone(&error))?;
    let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
    let address = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
    } else {
        host.parse().map_err(|error| gone(&error))?
    };
    Ok(SocketAddr::new(address, uri.port_u16().unwrap_or(80)))
}

/// `None`: the other side closed.
fn next_text(
    socket: &mut WebSocket<TcpStream>,
    deadline: Instant,
) -> Result<Option<String>, CallError> {
    loop {
        let left = time_left(deadline).ok_or(CallError::Slow)?;
        let _ = socket.get_mut().set_read_timeout(Some(left));
        match socket.read() {
            Ok(Message::Text(text)) => return Ok(Some(text.to_string())),
            Ok(Message::Ping(bytes)) => {
                let _ = socket.send(Message::Pong(bytes));
            }
            Ok(Message::Close(_)) => return Ok(None),
            Ok(_) => {}
            Err(error) if is_timeout(&error) => return Err(CallError::Slow),
            Err(error) => return Err(CallError::Lost(error.to_string())),
        }
    }
}

fn time_left(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
}

fn is_timeout(error: &tungstenite::Error) -> bool {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    matches!(error, tungstenite::Error::Io(error) if matches!(error.kind(), TimedOut | WouldBlock))
}

pub(crate) fn query_runner_metrics(
    endpoint: &str,
    auth_token: Option<&str>,
) -> Result<IosScreenMetrics, DeviceError> {
    validate_ws_endpoint(endpoint)?;
    let result = call_runner(
        endpoint,
        auth_token,
        "/runner/deviceInfo",
        json!({}),
        CONNECT_LIMIT,
    )?;
    IosScreenMetrics {
        width_pixels: value_u32(&result, "widthPixels")?,
        height_pixels: value_u32(&result, "heightPixels")?,
        scale: result
            .get("scale")
            .and_then(Value::as_f64)
            .ok_or_else(|| DeviceError::msg("iOS deviceInfo has no scale"))?,
    }
    .validate()
}

fn value_u32(value: &Value, key: &str) -> Result<u32, DeviceError> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| DeviceError::msg(format!("iOS deviceInfo has invalid {key}")))
}

fn ios_video_worker(
    host: Arc<dyn IosHostStack>,
    runner_access: Arc<Mutex<()>>,
    serial: String,
    stream_on: Arc<AtomicBool>,
    worker_alive: Arc<AtomicBool>,
    subscribers: VideoSubscribers,
    command_rx: mpsc::Receiver<String>,
) {
    while worker_alive.load(Ordering::SeqCst) {
        if !stream_on.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(25));
            continue;
        }
        let result = (|| -> Result<(), DeviceError> {
            let attachment = {
                let _runner_guard = runner_access.lock();
                host.attach(&serial)?
            };
            let mut socket = connect_ws(&attachment.endpoint, attachment.auth_token.as_deref())?;
            let _ = socket
                .get_mut()
                .set_read_timeout(Some(Duration::from_millis(50)));
            socket
                .send(Message::Text("start".into()))
                .map_err(|error| DeviceError::msg(error.to_string()))?;
            while worker_alive.load(Ordering::SeqCst) && stream_on.load(Ordering::SeqCst) {
                while let Ok(command) = command_rx.try_recv() {
                    socket
                        .send(Message::Text(command.into()))
                        .map_err(|error| DeviceError::msg(error.to_string()))?;
                }
                match socket.read() {
                    Ok(Message::Binary(bytes)) => {
                        if validate_ios_video_frame(&bytes).is_ok() {
                            let mut sinks = subscribers.lock();
                            sinks.retain(|(_, sink)| match sink.try_send(bytes.to_vec()) {
                                Ok(()) | Err(TrySendError::Full(_)) => true,
                                Err(TrySendError::Disconnected(_)) => false,
                            });
                        }
                    }
                    Ok(Message::Ping(bytes)) => {
                        let _ = socket.send(Message::Pong(bytes));
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(error) if is_timeout(&error) => {}
                    Err(error) => return Err(DeviceError::msg(error.to_string())),
                }
            }
            let _ = socket.send(Message::Text("stop".into()));
            Ok(())
        })();
        if let Err(error) = result {
            tracing::warn!(%error, "iOS Runner video disconnected; reattaching");
        }
        if worker_alive.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Validate the common record frame body emitted directly by the iOS Runner.
pub fn validate_ios_video_frame(payload: &[u8]) -> Result<VideoFrame, String> {
    let frame = parse_video_frame(payload)?;
    let nal_types = annex_b_nal_types(&frame.data)?;
    if frame.flags & FrameFlags::KEY_FRAME != 0 {
        let has_sps = nal_types.contains(&7);
        let has_pps = nal_types.contains(&8);
        let has_idr = nal_types.contains(&5);
        if !has_sps || !has_pps || !has_idr {
            return Err("iOS keyframe must carry Annex-B SPS/PPS and IDR NAL units".into());
        }
    }
    Ok(frame)
}

fn annex_b_nal_types(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut types = Vec::new();
    let mut index = 0;
    while index + 3 < data.len() {
        let header = if data[index..].starts_with(&[0, 0, 0, 1]) {
            index + 4
        } else if data[index..].starts_with(&[0, 0, 1]) {
            index + 3
        } else {
            index += 1;
            continue;
        };
        if header < data.len() {
            types.push(data[header] & 0x1f);
        }
        index = header.saturating_add(1);
    }
    if types.is_empty() {
        return Err("iOS video frame is not Annex-B H.264".into());
    }
    Ok(types)
}

/// Convert the Runner's XCTest tree (UIKit points) to the neutral Device tree
/// (physical pixels). Both the owned Runner shape and the historical
/// `elem_info` fixture shape are accepted during migration.
pub fn map_ios_control_tree(value: &Value, scale: f64) -> Result<ControlNode, DeviceError> {
    if !scale.is_finite() || scale <= 0.0 {
        return Err(DeviceError::msg("invalid iOS control-tree scale"));
    }
    let mut next_ref = 1_u64;
    map_ios_node(value, scale, &mut next_ref)
}

fn map_ios_node(value: &Value, scale: f64, next_ref: &mut u64) -> Result<ControlNode, DeviceError> {
    let info = value.get("elem_info").unwrap_or(value);
    let current_ref = format!("@e{}", *next_ref);
    *next_ref += 1;
    let rect = info.get("rect").or_else(|| info.get("frame"));
    let bounds = rect.and_then(|rect| {
        let x = number(rect, &["left", "x"])?;
        let y = number(rect, &["top", "y"])?;
        let w = number(rect, &["width", "w"])?;
        let h = number(rect, &["height", "h"])?;
        Some(Rect {
            x: scaled_i32(x, scale),
            y: scaled_i32(y, scale),
            w: scaled_i32(w, scale),
            h: scaled_i32(h, scale),
        })
    });
    let class = text_field(info, &["type", "class"]);
    let label = text_field(info, &["label", "name"]);
    let value_text = text_field(info, &["value", "text"]);
    let text = label
        .clone()
        .filter(|value| !value.is_empty())
        .or(value_text);
    let resource_id = text_field(info, &["identifier", "resource_id"])
        .filter(|value| !value.is_empty())
        .or_else(|| {
            value
                .get("elem_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|value| !value.is_empty())
        });
    let children = value
        .get("children")
        .and_then(Value::as_array)
        .map(|children| {
            children
                .iter()
                .map(|child| map_ios_node(child, scale, next_ref))
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default();
    let clickable = info
        .get("clickable")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            class.as_deref().is_some_and(|class| {
                matches!(
                    class,
                    "Button" | "Cell" | "Link" | "Switch" | "TextField" | "SecureTextField"
                )
            })
        });
    Ok(ControlNode {
        r#ref: current_ref,
        class,
        text,
        resource_id,
        content_desc: label,
        bounds,
        clickable,
        enabled: info.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        visible: info.get("visible").and_then(Value::as_bool).unwrap_or(true),
        // XCTest's `selected` means selection/highlight (for example a tab or
        // collection cell), not Android's checkable state. The owned Runner
        // emits `checked` only for controls such as UISwitch.
        checked: info.get("checked").and_then(Value::as_bool),
        children,
    })
}

fn number(value: &Value, names: &[&str]) -> Option<f64> {
    names
        .iter()
        .find_map(|name| value.get(*name).and_then(Value::as_f64))
}

fn text_field(value: &Value, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| value.get(*name).and_then(Value::as_str))
        .map(str::to_string)
}

fn scaled_i32(value: f64, scale: f64) -> i32 {
    (value * scale)
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    struct UnusedHost;

    struct SlowAttachHost {
        started: Mutex<Option<mpsc::Sender<()>>>,
    }

    impl IosHostStack for UnusedHost {
        fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
            Err(DeviceError::msg("unused test host"))
        }
    }

    impl IosHostStack for SlowAttachHost {
        fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
            if let Some(started) = self.started.lock().take() {
                started.send(()).unwrap();
            }
            std::thread::sleep(Duration::from_millis(250));
            Err(DeviceError::msg("slow test attachment stopped"))
        }
    }

    #[test]
    fn rpc_timeout_includes_the_requested_gesture_duration() {
        assert_eq!(rpc_timeout(&json!({})), Duration::from_secs(15));
        assert_eq!(
            rpc_timeout(&json!({"duration": 25.0})),
            Duration::from_secs(40)
        );
    }

    #[test]
    fn metrics_query_allows_real_device_screenshot_latency() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("ws://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let Message::Text(request) = socket.read().unwrap() else {
                panic!("expected deviceInfo request");
            };
            let request: Value = serde_json::from_str(&request).unwrap();
            std::thread::sleep(Duration::from_millis(350));
            socket
                .send(Message::Text(
                    json!({
                        "jsonrpc": "2.0",
                        "id": request["id"],
                        "result": {
                            "widthPixels": 1179,
                            "heightPixels": 2556,
                            "scale": 3.0
                        }
                    })
                    .to_string()
                    .into(),
                ))
                .unwrap();
        });

        let metrics = query_runner_metrics(&endpoint, None).unwrap();
        assert_eq!(metrics.width_pixels, 1179);
        assert_eq!(metrics.height_pixels, 2556);
    }

    #[test]
    fn localhost_runner_endpoint_connects_when_validation_accepts_it() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("ws://localhost:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let Message::Text(request) = socket.read().unwrap() else {
                panic!("expected deviceInfo request");
            };
            let request: Value = serde_json::from_str(&request).unwrap();
            socket
                .send(Message::Text(
                    json!({
                        "jsonrpc": "2.0",
                        "id": request["id"],
                        "result": {
                            "widthPixels": 1179,
                            "heightPixels": 2556,
                            "scale": 3.0
                        }
                    })
                    .to_string()
                    .into(),
                ))
                .unwrap();
        });

        assert!(validate_ws_endpoint(&endpoint).is_ok());
        assert_eq!(
            query_runner_metrics(&endpoint, None).unwrap().width_pixels,
            1179
        );
    }

    #[test]
    fn dropping_video_subscription_removes_its_sender_immediately() {
        let device = IosDevice::with_host("ios-local-001", Arc::new(UnusedHost)).unwrap();
        let subscription = device.subscribe_video().unwrap();
        assert_eq!(device.video_subscribers.lock().len(), 1);

        drop(subscription);

        assert!(device.video_subscribers.lock().is_empty());
    }

    #[test]
    fn dropping_ios_device_joins_an_in_flight_video_worker() {
        let (started_tx, started_rx) = mpsc::channel();
        let device = IosDevice::with_host(
            "ios-local-001",
            Arc::new(SlowAttachHost {
                started: Mutex::new(Some(started_tx)),
            }),
        )
        .unwrap();
        let subscription = device.subscribe_video().unwrap();
        device.stream_start().unwrap();
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        drop(subscription);

        let before_drop = std::time::Instant::now();
        drop(device);

        assert!(
            before_drop.elapsed() >= Duration::from_millis(150),
            "IosDevice returned before its video worker released the host"
        );
    }
}
