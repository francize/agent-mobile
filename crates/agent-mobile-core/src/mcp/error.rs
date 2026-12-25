//! Why a tool did not do it. The codes are listed in docs/mcp.md.

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::Value;

pub const APP_NOT_RUNNING: &str = "APP_NOT_RUNNING";
pub const VERSION_MISMATCH: &str = "VERSION_MISMATCH";
pub const DEVICE_BUSY: &str = "DEVICE_BUSY";
pub const INVALID_ARGUMENT: &str = "INVALID_ARGUMENT";
pub const TIMEOUT: &str = "TIMEOUT";
pub const UNKNOWN_OUTCOME: &str = "UNKNOWN_OUTCOME";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ToolError {
    pub code: Cow<'static, str>,
    /// What happened and what to do next.
    pub message: String,
    /// Candidates, for example.
    pub data: Option<Value>,
    /// Nobody is at the other end, so starting the app may help. The app never says this itself.
    #[serde(skip)]
    pub app_is_gone: bool,
}

impl ToolError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: None,
            app_is_gone: false,
        }
    }

    pub fn app_is_gone(message: impl Into<String>) -> Self {
        Self {
            app_is_gone: true,
            ..Self::new(APP_NOT_RUNNING, message)
        }
    }

    /// All that the agent gets to read about it.
    pub fn text(&self) -> String {
        match &self.data {
            Some(data) => format!("{}: {}\n{data}", self.code, self.message),
            None => format!("{}: {}", self.code, self.message),
        }
    }
}
