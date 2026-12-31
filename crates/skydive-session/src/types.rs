use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneButton {
    Home,
    AppSwitcher,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum PhoneError {
    /// The human took over: pause, do not fail the session.
    #[error("the user took over")]
    TakenOver,
    /// Rejected before any device write: skip the action, keep the session.
    #[error("{0}")]
    Refused(&'static str),
    /// The device may or may not have received it: end the session.
    #[error("{0}")]
    Fatal(String),
}

/// The phone, as the agent sees it. Coordinates are 0..=1 of the visible frame.
#[async_trait]
pub trait PhoneInput: Send {
    /// Extra time when this target must yield to typing on another display.
    fn input_wait(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }

    async fn touch(&mut self, phase: Phase, x: f64, y: f64) -> Result<(), PhoneError>;
    async fn button(&mut self, button: PhoneButton) -> Result<(), PhoneError>;
    /// USB HID keyboard page usage. Press and release.
    async fn key(&mut self, usage: u16) -> Result<(), PhoneError>;
    async fn text(&mut self, text: &str) -> Result<(), PhoneError>;
    /// Goes back one page. False: this phone has no such button, and nothing was done.
    async fn back(&mut self) -> Result<bool, PhoneError> {
        Ok(false)
    }
}

/// One Annex-B H.264 access unit. SPS/PPS precede every key frame.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub ts_ns: u64,
    pub key: bool,
    pub data: Bytes,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// Typed instruction. Clears a previous Halt.
    Text(String),
    /// Real microphone or silence. Clears a previous Halt when turned on.
    Mic(bool),
    /// Lift the finger and refuse commands until Text, Mic(true) or Resume. Streaming goes on.
    Halt,
    /// Lift the finger, refuse commands, send no video and no microphone audio.
    Pause,
    Resume,
    /// The encoder was recreated. Commands aimed at the old size are refused.
    Resize(u32, u32),
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionName {
    Tap,
    LongPress,
    Drag,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
    Swipe,
    Type,
    Home,
    AppSwitcher,
    Key,
    Return,
    Delete,
    Back,
    Wait,
    Stop,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    Started,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    SignedOut,
    /// 403 from the service: plan, region or account.
    NotAllowed,
    RateLimited,
    Network,
    Microphone,
    Device,
    Service,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The connection is up. Frames leave this Mac from here on.
    Streaming,
    /// The service takes instructions.
    Ready,
    /// The service took a typed instruction.
    Accepted,
    Action {
        name: ActionName,
        status: ActionStatus,
    },
    Safety {
        active: bool,
    },
    /// Agent finger, for drawing. Same coordinates as `PhoneInput::touch`.
    Touch {
        phase: Phase,
        x: f64,
        y: f64,
    },
    /// Encode the next frame as a key frame.
    KeyframeNeeded,
    Mic {
        on: bool,
        error: Option<String>,
    },
    /// Microphone RMS 0..=1, at most 20 per second while the mic is on.
    Level(f32),
    /// Nothing leaves this Mac until Resumed.
    Paused,
    Resumed,
    /// Last event of a session.
    Closed {
        error: Option<(ErrorCode, String)>,
    },
}
