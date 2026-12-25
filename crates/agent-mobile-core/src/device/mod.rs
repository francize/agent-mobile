//! Platform-neutral Device trait plus Fake, Android, and iOS implementations.

mod android;
mod fake;
mod image_compare;
mod ios;
mod ios_host;
pub mod ios_pairing;
mod png;
mod traits;
mod ui_xml;
pub mod webview;

pub use android::{list_android_devices, AndroidDevice};
pub use fake::FakeDevice;
pub use image_compare::png_similarity;
pub use ios::{
    map_ios_control_tree, validate_ios_video_frame, IosAttachment, IosDevice, IosDoctorReport,
    IosHostStack, IosScreenMetrics, IosSigningConfig, IosTransportBackend,
};
pub use ios_host::{
    configured_ios_host, default_ios_host, ios_transport_backend, ConfiguredIosHostStack,
    IdeviceHostStack,
};
pub use png::{image_dimensions, jpeg_dimensions, png_dimensions};
pub use traits::{
    ControlNode, Device, DeviceError, DeviceInfo, InputEvent, Platform, Point, Rect, Screenshot,
    VideoFormat, VideoSubscription,
};
pub use ui_xml::{count_nodes, parse_uiautomator_xml};
pub use webview::{
    ensure_webview_debug_and_list_tabs, filter_page_tabs, find_webview_containers,
    list_all_webview_tabs, list_devtools_sockets, map_dom_rect_to_device, parse_devtools_sockets,
    parse_json_tabs, snapshot_webview, DevToolsSocket, WebViewContainer, WebViewTab,
};
