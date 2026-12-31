use serde::{Deserialize, Serialize};

/// Android 8. The program on the phone is built for it.
pub const MIN_ANDROID_SDK: u32 = 26;
/// Android 13, the one that was tried.
pub const VERIFIED_ANDROID_SDK: u32 = 33;

/// Oldest iOS major version we declare as supported. Older ones are allowed but unverified.
pub const MIN_SUPPORTED_IOS: u32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Ios,
    Android,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// iOS 18 or newer, Android 13.
    Supported,
    /// Any other version that may work. Not blocked, not verified.
    Unverified,
    /// Listed only: Android 7 and older.
    Planned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    Trusted,
    /// No pair record, or the phone no longer trusts this Mac.
    Untrusted,
    /// The Trust dialog is on the phone screen now.
    Pending,
    /// The user tapped Don't Trust.
    Denied,
    /// Unlock the phone first.
    Locked,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSummary {
    /// iOS UDID or Android serial. Never log this.
    pub id: String,
    pub platform: Platform,
    pub name: String,
    /// Marketing name when known, otherwise the product type.
    pub model: String,
    /// e.g. "iPhone14,8". Empty when unknown.
    pub product_type: String,
    /// e.g. "27.3". Empty when unknown.
    pub os_version: String,
    pub support: Support,
    pub trust: Trust,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    /// Lift without meaning a tap: focus loss, rotation, disconnect.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Home,
    AppSwitcher,
    Lock,
    VolumeUp,
    VolumeDown,
    /// iPhone only.
    Siri,
    /// Android only.
    Back,
}

/// Who is asking. A human touch, key, button or paste revokes the agent until
/// `InputHandle::grant_agent`. A modifier key alone does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Human,
    Agent,
}

/// Why touch is not available. Video does not depend on any of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    DeveloperModeOff,
    /// Nothing mounted: the developer disk image is missing.
    DdiMissing,
    /// Mounted, but too old to carry the HID service.
    DdiOutdated,
    Untrusted,
    Locked,
    /// Another process holds the input lease.
    Busy,
    DeviceGone,
    Error,
}

/// Bytes of the longest text that a phone gets by its clipboard.
pub const LONGEST_PASTE: usize = 8192;

/// The picture has another shape, and an iPhone is still being asked how it is turned. The next
/// touch may work.
pub const TURNING: &str = "the screen is turning";

/// The keyboard that writes into WeChat on the virtual screen of an Android phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardAction {
    Check,
    Install,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardState {
    Ready,
    /// It can be installed.
    Missing,
    /// It is not there, and would not work on this phone or with its WeChat.
    Unsupported,
}

/// Why something the user asked for was not done on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupError {
    /// Apple's signing server was not reached, or refused.
    Signing,
    Locked,
    DeviceGone,
    Other,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum InputError {
    #[error("no control connection")]
    NotConnected,
    /// The human took over. Not a device failure.
    #[error("the user took over")]
    Revoked,
    /// Rejected before anything was written to the device.
    #[error("{0}")]
    Refused(&'static str),
    #[error("device: {0}")]
    Device(String),
    #[error("device write timed out")]
    Timeout,
}
