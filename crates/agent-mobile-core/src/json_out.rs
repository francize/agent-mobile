//! JSON output envelope aligned with agent-browser: `{"success":true,"data":{...}}`.

use serde::Serialize;
use serde_json::{json, Value};

use crate::device::DeviceError;

#[derive(Debug, Clone, Serialize)]
pub struct JsonEnvelope<T: Serialize> {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn json_ok<T: Serialize>(data: T) -> Value {
    json!({
        "success": true,
        "data": data,
    })
}

pub fn json_err(message: impl Into<String>) -> Value {
    json!({
        "success": false,
        "error": message.into(),
    })
}

/// Preserve the stable JSON envelope while making platform capability errors
/// machine-readable for callers.
pub fn json_device_err(error: &DeviceError) -> Value {
    let code = match error {
        DeviceError::Unsupported(_) => "unsupported",
        DeviceError::NotFound(_) => "device_not_found",
        DeviceError::Message(_) | DeviceError::Runner(_) | DeviceError::Other(_) => "device_error",
    };
    json!({
        "success": false,
        "error": error.to_string(),
        "code": code,
    })
}

pub fn print_json(value: &Value) {
    println!(
        "{}",
        serde_json::to_string(value)
            .unwrap_or_else(|_| r#"{"success":false,"error":"serialize failed"}"#.into())
    );
}

pub fn print_ok<T: Serialize>(data: T) {
    print_json(&json_ok(data));
}

pub fn print_err(message: impl Into<String>) {
    print_json(&json_err(message));
}
