//! Public MCP server (ADR 0009): a stdio Model Context Protocol front end over
//! the typed device-tool layer. It is a client of the CLI daemon session and
//! never opens the device itself.

pub mod backend;
pub mod lease;
pub mod policy;
pub mod server;
pub mod tools;

#[cfg(test)]
mod service_tests;

pub use backend::{Backend, DaemonBackend};
pub use lease::DeviceLease;
pub use policy::{Policy, Profile, Tier};
pub use server::{run_stdio, McpServer};
pub use tools::{restore_ime_via, ToolError, ToolService, CONTRACT_VERSION, ERROR_CODES};
