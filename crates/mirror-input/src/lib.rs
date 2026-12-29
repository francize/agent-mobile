//! Everything that touches the phone's input side: discovery, tunnel, HID, and for Android
//! the one connection that also carries its picture.
//! One owner task holds the finger. Humans always win over the agent.

mod adb;
mod android;
mod android_apps;
mod android_eyes;
mod apps;
mod cryptex;
mod developer_image;
pub mod direct_mux;
mod finger;
mod iphone_apps;
mod iphone_calm;
mod iphone_eyes;
mod iphone_picture;
mod iphone_tree;
mod lane;
mod lease;
mod orientation;
mod owner;
mod packet;
mod pair;
mod queue;
mod report;
mod session;
mod sim;
mod tree;
mod tunnel;
mod types;
mod unsupported;
mod watch;
mod zip;

pub use agent_mobile_core::device::{is_runner_app, typing_time};
pub use android::{AndroidFailure, AndroidLink};
pub use android_apps::AndroidApps;
pub use android_eyes::AndroidEyes;
pub use apps::*;
pub use developer_image::{install_cached_image, install_image, reveal_developer_mode};
pub use iphone_apps::IphoneApps;
pub use iphone_eyes::IphoneEyes;
pub use iphone_picture::{
    preview_iphone, preview_screenshots, record_picture, reserve_usb_phone, usb_phone_responsive,
    usb_touch_state, wait_for_usb_phone,
};
pub use lane::{Picture, PictureFormat, Shown};
pub use pair::pair;
pub use report::{UsbStatus, connected_iphones, inspect_iphone, probe_report};
pub use session::{ControlEvent, ControlSession, InputHandle};
pub use sim::{SimOptions, SimPhone};
pub use tree::*;
pub use tunnel::observe_hid_writes;
pub use types::*;
pub use unsupported::Unsupported;
pub use watch::DeviceWatcher;
