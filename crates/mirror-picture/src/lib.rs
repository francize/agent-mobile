//! The picture of a phone on Windows. Both kinds of phone send H.264, which Windows decodes by itself.

#[cfg(windows)]
mod decoder;
#[cfg(any(windows, test))]
mod order;

#[cfg(windows)]
pub use decoder::{Decoder, Frame};
