//! Platform-neutral device operations.

use serde::{Deserialize, Serialize};
use std::ops::Deref;
use std::sync::mpsc::Receiver;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DeviceError {
    #[error("{0}")]
    Message(String),
    #[error("device not found: {0}")]
    NotFound(String),
    #[error("not supported on this platform: {0}")]
    Unsupported(String),
    #[error(transparent)]
    Runner(#[from] super::RunnerError),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl DeviceError {
    pub fn msg(s: impl Into<String>) -> Self {
        Self::Message(s.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    Android,
    Ios,
    Fake,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub serial: String,
    pub state: String,
    pub platform: Platform,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Screenshot {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// Independent native foreground evidence used by the client action policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForegroundScope {
    pub package: String,
    pub activity: String,
    pub locked: bool,
}

/// Platform-neutral video metadata consumed by the serve relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFormat {
    pub screen_width: u32,
    pub screen_height: u32,
    pub video_width: u32,
    pub video_height: u32,
    pub rotation: u8,
    pub mime: String,
}

/// A direct-video receiver whose producer registration is released as soon as
/// the consumer disconnects, including periods where no frames are available.
pub struct VideoSubscription {
    receiver: Receiver<Vec<u8>>,
    on_drop: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl VideoSubscription {
    pub(crate) fn with_drop(
        receiver: Receiver<Vec<u8>>,
        on_drop: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            receiver,
            on_drop: Some(Box::new(on_drop)),
        }
    }
}

impl Deref for VideoSubscription {
    type Target = Receiver<Vec<u8>>;

    fn deref(&self) -> &Self::Target {
        &self.receiver
    }
}

impl Drop for VideoSubscription {
    fn drop(&mut self) {
        if let Some(on_drop) = self.on_drop.take() {
            on_drop();
        }
    }
}

/// Platform-neutral input event used by CLI, serve, and future platform drivers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    Tap {
        point: Point,
    },
    LongClick {
        point: Point,
        duration_ms: u64,
    },
    Swipe {
        from: Point,
        to: Point,
        duration_ms: u64,
    },
    Drag {
        from: Point,
        to: Point,
        duration_ms: u64,
    },
    Text {
        text: String,
    },
    Key {
        key: String,
    },
}

/// Platform-neutral control tree node (JSON schema for agents + player).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlNode {
    /// Agent ref like `@e1`.
    pub r#ref: String,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub resource_id: Option<String>,
    #[serde(default)]
    pub content_desc: Option<String>,
    #[serde(default)]
    pub bounds: Option<Rect>,
    #[serde(default)]
    pub clickable: bool,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub children: Vec<ControlNode>,
}

/// Core device operations. Android and iOS are production implementations;
/// `FakeDevice` powers offline CLI tests.
pub trait Device: Send + Sync {
    fn platform(&self) -> Platform;
    fn serial(&self) -> &str;

    /// Establish platform-specific control infrastructure without performing
    /// a user action. Android is ready after discovery; iOS uses this to own
    /// and validate its long-lived XCTest Runner attachment.
    fn ensure_ready(&self) -> Result<(), DeviceError> {
        Ok(())
    }

    fn tap(&self, x: i32, y: i32) -> Result<(), DeviceError>;
    fn long_click(&self, x: i32, y: i32, duration_ms: u64) -> Result<(), DeviceError>;
    fn swipe(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError>;
    fn drag(&self, x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: u64)
        -> Result<(), DeviceError>;
    fn send_text(&self, text: &str) -> Result<(), DeviceError>;
    fn send_key(&self, key: &str) -> Result<(), DeviceError>;
    fn screenshot(&self, path: &str) -> Result<Screenshot, DeviceError>;
    /// Capture with the longest edge bounded by `max_size` when the platform
    /// can scale at the source. Default: full-size capture.
    fn screenshot_scaled(&self, path: &str, _max_size: u32) -> Result<Screenshot, DeviceError> {
        self.screenshot(path)
    }
    fn get_control_tree(&self) -> Result<ControlNode, DeviceError>;
    fn foreground_scope(&self) -> Result<Option<ForegroundScope>, DeviceError> {
        Ok(None)
    }
    fn start_app(&self, package: &str) -> Result<(), DeviceError>;
    fn stop_app(&self, package: &str) -> Result<(), DeviceError>;
    fn install_app(&self, path: &str) -> Result<(), DeviceError>;
    fn uninstall_app(&self, package: &str) -> Result<(), DeviceError>;
    fn shell(&self, command: &str) -> Result<String, DeviceError>;
    fn push(&self, local: &str, remote: &str) -> Result<(), DeviceError>;
    fn pull(&self, remote: &str, local: &str) -> Result<(), DeviceError>;
    fn stream_start(&self) -> Result<(), DeviceError>;
    fn stream_stop(&self) -> Result<(), DeviceError>;
    fn stream_enabled(&self) -> bool;
    fn inject_event(&self, event: &InputEvent) -> Result<(), DeviceError>;

    /// Subscribe to record-framed H.264 bodies when the platform produces them
    /// directly. Android keeps its established stream socket path.
    fn subscribe_video(&self) -> Result<VideoSubscription, DeviceError> {
        Err(DeviceError::Unsupported(format!(
            "{:?} direct video subscription",
            self.platform()
        )))
    }

    fn request_keyframe(&self) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported(format!(
            "{:?} direct keyframe request",
            self.platform()
        )))
    }

    fn video_format(&self) -> Option<VideoFormat> {
        None
    }
}
