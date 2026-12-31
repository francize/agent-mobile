//! Wire format of docs/protocol.md. The Swift mirror is app/Sources/MirrorKit/Protocol.swift.
use std::path::PathBuf;

use mirror_input::{
    Button, DeviceSummary, KeyboardAction, KeyboardState, SetupError, TouchPhase, Unavailable,
};
use serde::{Deserialize, Serialize};
use skydive_session::limits::LimitWindow;
use skydive_session::{ActionName, ActionStatus, ErrorCode};

pub const PROTOCOL: u32 = 1;
/// Upper bound of one raw video payload.
pub const MAX_VIDEO: u32 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t")]
pub enum Command {
    /// Open the control channel. Send it after the first captured frame.
    #[serde(rename = "connect")]
    Connect { udid: String },
    #[serde(rename = "disconnect")]
    Disconnect,
    /// Ask the phone to show the Trust dialog. Only from an explicit click.
    #[serde(rename = "pair")]
    Pair { udid: String },
    /// Put the developer disk image in `dir` on an iPhone. Only from an explicit click. Answered
    /// by one event of the same name. `replace` first takes away the one that is there.
    #[serde(rename = "image.install")]
    ImageInstall {
        udid: String,
        dir: PathBuf,
        replace: bool,
    },
    /// Let iOS show its Developer Mode switch, which stays off. Answered by one event of the
    /// same name.
    #[serde(rename = "developer_mode.reveal")]
    DeveloperModeReveal { udid: String },
    /// Size of the captured frame. Sent on the first frame and on every change.
    #[serde(rename = "geometry")]
    Geometry { w: u32, h: u32 },
    #[serde(rename = "touch")]
    Touch { phase: TouchPhase, x: f64, y: f64 },
    /// USB HID keyboard page usage, modifiers included (0xE0..=0xE7).
    #[serde(rename = "key")]
    Key { usage: u16, down: bool },
    #[serde(rename = "button")]
    Button { name: Button },
    /// Replaces the phone clipboard and pastes.
    #[serde(rename = "text")]
    Text { text: String },

    #[serde(rename = "skydive.login")]
    Login,
    #[serde(rename = "skydive.login_cancel")]
    LoginCancel,
    #[serde(rename = "skydive.logout")]
    Logout,
    /// Read again how much of the plan is used. Answered by one `skydive.limits` event.
    #[serde(rename = "skydive.limits")]
    Limits,
    #[serde(rename = "skydive.start")]
    Start { w: u32, h: u32 },
    #[serde(rename = "skydive.stop")]
    Stop,
    #[serde(rename = "skydive.text")]
    Prompt { text: String },
    #[serde(rename = "skydive.mic")]
    Mic { on: bool },
    #[serde(rename = "skydive.halt")]
    Halt,
    #[serde(rename = "skydive.pause")]
    Pause,
    #[serde(rename = "skydive.resume")]
    Resume,
    #[serde(rename = "skydive.resize")]
    Resize { w: u32, h: u32 },
    /// Followed by exactly `len` raw bytes.
    #[serde(rename = "video")]
    Video { ts: u64, key: bool, len: u32 },

    /// An outside agent may use the phone from now on, or again after a person took over.
    #[serde(rename = "agent.start")]
    AgentStart { grant: u64, level: Level },
    #[serde(rename = "agent.virtual")]
    AgentVirtual { grant: u64, level: Level, turn: u32 },
    /// It may not any more. What it holds is lifted, and what runs ends.
    #[serde(rename = "agent.stop")]
    AgentStop,
    /// One tool. Answered by exactly one `agent.result` with the same id.
    #[serde(rename = "agent.call")]
    AgentCall {
        id: u64,
        grant: u64,
        tool: String,
        #[serde(default)]
        args: serde_json::Value,
    },

    /// Android: bring the picture. Answered by `screen` events.
    #[serde(rename = "screen.start")]
    ScreenStart { id: String },
    #[serde(rename = "screen.virtual")]
    ScreenVirtual { id: String },
    /// Desktop navigation or explicit local empty-field write, including a guarded focus loan.
    #[serde(rename = "screen.target")]
    ScreenTarget {
        id: String,
        turn: u32,
        action: String,
    },
    #[serde(rename = "screen.stop")]
    ScreenStop,
    /// Android, instead of `geometry`: also which turn of the phone the shown frame has.
    #[serde(rename = "screen.geometry")]
    ScreenGeometry { w: u32, h: u32, turn: u32 },
    /// Android: the keyboard that writes into WeChat on the virtual screen. Answered by one event
    /// of the same name. `install` and `remove` only from an explicit click.
    #[serde(rename = "keyboard")]
    Keyboard { id: String, action: KeyboardAction },
}

/// What a person allowed an outside agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    View,
    Act,
}

/// Why a tool did not do it. `code` is one of the list in docs/mcp.md.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CallError {
    pub code: String,
    /// For the agent: what happened and what to do next.
    pub message: String,
    /// Candidates, for example.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenState {
    Connecting,
    /// `socket` waits for the app.
    Ready,
    Unavailable,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlState {
    Connecting,
    Ready,
    Unavailable,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginState {
    Waiting,
    Done,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Connecting,
    /// Frames leave this Mac, instructions are not accepted yet.
    Streaming,
    Ready,
    Paused,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "t")]
pub enum Event {
    #[serde(rename = "hello")]
    Hello {
        protocol: u32,
        version: &'static str,
        virtual_screen: bool,
    },
    /// Full snapshot on every change.
    #[serde(rename = "devices")]
    Devices { devices: Vec<DeviceSummary> },
    #[serde(rename = "control")]
    Control {
        state: ControlState,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<Unavailable>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// Without an error, touch is available from now on.
    #[serde(rename = "image.install")]
    ImageInstall {
        udid: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<SetupError>,
    },
    #[serde(rename = "developer_mode.reveal")]
    DeveloperModeReveal {
        udid: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<SetupError>,
    },
    #[serde(rename = "skydive.account")]
    Account {
        signed_in: bool,
        email: Option<String>,
        plan: Option<String>,
    },
    /// The allowances of the plan, shortest first. Null: they could not be read.
    #[serde(rename = "skydive.limits")]
    Limits { windows: Option<Vec<LimitWindow>> },
    #[serde(rename = "skydive.login")]
    Login {
        state: LoginState,
        /// With `waiting`: the page the app must open.
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "skydive.session")]
    Session {
        state: SessionState,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<ErrorCode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "skydive.accepted")]
    Accepted,
    #[serde(rename = "skydive.action")]
    Action {
        name: ActionName,
        status: ActionStatus,
    },
    #[serde(rename = "skydive.safety")]
    Safety { active: bool },
    /// Agent finger for drawing. The human finger is drawn by the app itself.
    #[serde(rename = "skydive.touch")]
    AgentTouch { phase: TouchPhase, x: f64, y: f64 },
    #[serde(rename = "skydive.keyframe")]
    Keyframe,
    #[serde(rename = "skydive.mic")]
    Mic {
        on: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "skydive.level")]
    Level { rms: f32 },
    /// Either `ok` with a line for people in `text`, or `error`.
    #[serde(rename = "agent.result")]
    AgentResult {
        id: u64,
        grant: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        ok: Option<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<CallError>,
    },
    /// A person took over, or the phone is gone. The grant is worth nothing any more.
    #[serde(rename = "agent.revoked")]
    AgentRevoked { grant: u64 },
    /// Finger of the outside agent, for drawing. With the grant of the call that it belongs to.
    #[serde(rename = "agent.touch")]
    OutsideTouch {
        grant: u64,
        phase: TouchPhase,
        x: f64,
        y: f64,
    },
    #[serde(rename = "screen")]
    Screen {
        state: ScreenState,
        /// With `ready`: a Unix socket for one client. It carries the picture in the phone's
        /// own message format.
        #[serde(skip_serializing_if = "Option::is_none")]
        socket: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<Unavailable>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// The phone did not take the text that the user pasted.
    #[serde(rename = "paste.refused")]
    PasteRefused,
    #[serde(rename = "screen.waiting")]
    VirtualWait { turn: u32 },
    /// Either `state` or `error`.
    #[serde(rename = "keyboard")]
    Keyboard {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<KeyboardState>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<SetupError>,
    },
}
