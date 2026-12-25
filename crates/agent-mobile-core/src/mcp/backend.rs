//! Device backends for the MCP tool layer.
//!
//! Production uses the CLI daemon session (shared device holder, serialized
//! `command_lock`). Tests use an in-process `AppState` with a fake device so
//! the tool contract is exercised without adb.

use crate::cli::run_via_daemon;
use crate::serve::{execute_rpc, AppState, RpcRequest};
use serde_json::Value;
use std::sync::Arc;

/// Executes daemon verbs. Implementations must return the standard
/// `{success, data|error}` envelope used by `execute_rpc`.
pub trait Backend: Send + Sync {
    fn rpc(&self, verb: &str, params: Value) -> Value;
    fn serial(&self) -> &str;
    fn session(&self) -> &str;
}

/// Client of the CLI daemon for one dedicated session.
pub struct DaemonBackend {
    serial: String,
    session: String,
}

impl DaemonBackend {
    pub fn new(serial: impl Into<String>, session: impl Into<String>) -> Self {
        Self {
            serial: serial.into(),
            session: session.into(),
        }
    }
}

impl Backend for DaemonBackend {
    fn rpc(&self, verb: &str, params: Value) -> Value {
        run_via_daemon(verb, params, Some(&self.serial), &self.session)
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn session(&self) -> &str {
        &self.session
    }
}

/// In-process backend over a daemon `AppState` (fake-device tests).
pub struct InProcessBackend {
    state: Arc<AppState>,
    serial: String,
}

impl InProcessBackend {
    pub fn new(state: Arc<AppState>, serial: impl Into<String>) -> Self {
        Self {
            state,
            serial: serial.into(),
        }
    }
}

impl Backend for InProcessBackend {
    fn rpc(&self, verb: &str, params: Value) -> Value {
        let _guard = self.state.command_lock.lock();
        execute_rpc(
            &self.state,
            RpcRequest {
                verb: verb.into(),
                params,
            },
        )
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn session(&self) -> &str {
        &self.state.session
    }
}
