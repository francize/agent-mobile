//! `agent-mobile mcp`: a Model Context Protocol server on stdio, for agents outside of the app.
//!
//! It knows the protocol and what the tools are called. The phone, the consent of the person and
//! every answer belong to the AgentMobile app, which it reaches through a socket. It keeps no
//! state of the phone, so restarting it changes nothing. The contract is docs/mcp.md.

mod args;
mod error;
mod launch;
mod link;
mod origin;
mod server;
mod tools;

pub use server::run_stdio;
