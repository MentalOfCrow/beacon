//! Sessions that outlive the window: a per-user daemon owns the shells,
//! and windows are clients that attach to them. Closing a window leaves
//! its shells running; the next window finds them, with their screens
//! and scrollback, where they were.
//!
//! The transport is a named pipe on Windows and a Unix socket elsewhere;
//! either way its name is called the pipe.

pub mod client;
pub mod daemon;
pub mod protocol;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as os;
#[cfg(windows)]
use windows as os;

pub use client::{Client, Event, Launch, PaneHandle};
pub use os::default_pipe;
pub use protocol::{ATTACH_AUTO, ATTACH_NEW, PaneId, PaneInfo, SessionInfo};
