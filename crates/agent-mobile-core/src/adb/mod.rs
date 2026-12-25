//! ADB wire protocol: pure frame codecs + client for local adb server (:5037).

mod client;
mod codec;
mod sync;

pub use client::{AdbClient, AdbError};
pub use codec::{
    decode_status, encode_command, encode_host_command, parse_devices_list, AdbStatus, DeviceLine,
};
pub use sync::{
    decode_stat_response, encode_data_chunk, encode_done, encode_recv, encode_send, encode_stat,
    SYNC_DATA_MAX,
};

pub const DEFAULT_ADB_HOST: &str = "127.0.0.1";
pub const DEFAULT_ADB_PORT: u16 = 5037;
