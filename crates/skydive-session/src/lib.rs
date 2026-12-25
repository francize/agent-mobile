//! A Skydive realtime session that does not know what phone it drives.
//!
//! `run` streams phone video and optional microphone audio up and turns computer commands into
//! `PhoneInput` calls. The endpoint is OpenAI's private Skydive service, so its protocol may change.

pub mod account;
mod actions;
mod audio;
mod capture;
mod credentials;
mod handshake;
mod http;
pub mod limits;
mod loopback;
mod messages;
mod oauth;
mod peer;
mod rtc;
mod session;
#[cfg(test)]
mod testing;
mod types;
mod video;

pub use session::{Peer, SessionConfig, run};
pub use types::*;
