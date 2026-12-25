//! Everything that touches the phone's input side: discovery, tunnel, HID, and for Android
//! the one connection that also carries its picture.
//! One owner task holds the finger. Humans always win over the agent.

mod adb;
mod android;
mod cryptex;
mod developer_image;
mod lane;
mod lease;
mod orientation;
mod owner;
mod packet;
mod pair;
mod queue;
mod report;
mod session;
mod tunnel;
mod types;
mod watch;

pub use android::{AndroidFailure, AndroidLink};
pub use developer_image::{install_image, reveal_developer_mode};
pub use lane::{Picture, PictureFormat, Shown};
pub use pair::pair;
pub use report::probe_report;
pub use session::{ControlEvent, ControlSession, InputHandle};
pub use types::*;
pub use watch::DeviceWatcher;
