//! Sessions that outlive the window: a per-user daemon owns the shells,
//! and windows are clients that attach to them. Closing a window leaves
//! its shells running; the next window finds them, with their screens
//! and scrollback, where they were.
//!
//! Windows only for now: the transport is a named pipe. A Unix socket
//! transport is to come with the Unix PTY.

#![cfg(windows)]

pub mod client;
pub mod daemon;
pub mod protocol;

pub use client::{Client, Event, Launch, PaneHandle};
pub use protocol::{ATTACH_AUTO, ATTACH_NEW, PaneId, PaneInfo, SessionInfo};

/// The pipe the current user's daemon listens on.
pub fn default_pipe() -> String {
    let user: String = std::env::var("USERNAME").unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).collect();
    format!(r"\\.\pipe\beacon-mux-v{}-{user}", protocol::VERSION)
}
