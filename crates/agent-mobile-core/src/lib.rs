//! agent-mobile-core: ADB wire protocol, device trait, serve daemon.

pub mod adb;
pub mod cli;
pub mod device;
pub mod doctor;
pub mod ios_runner;
pub mod json_out;
pub mod mcp;
pub mod serve;
pub mod session;
pub mod snapshot;
pub mod video_frame;

pub use device::{Device, DeviceError, DeviceInfo, FakeDevice, Platform};
pub use json_out::{json_device_err, json_err, json_ok, JsonEnvelope};
pub use session::{idle_timeout_ms, SessionInfo, SessionStore};
