//! Pseudo-terminal abstraction.
//!
//! A [`Pty`] is a child process attached to a pseudo-terminal, with a
//! blocking reader (child output) and writer (child input). The session
//! layer runs one reader thread per pane.

use std::io;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

#[cfg(not(windows))]
compile_error!("beacon-pty: Unix backend not implemented yet (planned: openpty)");

/// What to run and how big the terminal is.
#[derive(Debug, Clone)]
pub struct SpawnOptions {
    /// Full command line, e.g. `pwsh.exe -NoLogo`.
    pub command_line: String,
    /// Working directory; `None` inherits ours.
    pub cwd: Option<std::path::PathBuf>,
    /// Extra environment variables (added to our environment).
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

/// A child process attached to a pseudo-terminal.
pub struct Pty {
    inner: imp::Pty,
}

impl Pty {
    pub fn spawn(opts: &SpawnOptions) -> io::Result<Self> {
        Ok(Pty { inner: imp::Pty::spawn(opts)? })
    }

    /// Take the output stream (child → us). Can be taken once.
    pub fn take_reader(&mut self) -> Option<Box<dyn io::Read + Send>> {
        self.inner.take_reader()
    }

    /// Take the input stream (us → child). Can be taken once.
    pub fn take_writer(&mut self) -> Option<Box<dyn io::Write + Send>> {
        self.inner.take_writer()
    }

    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.inner.resize(cols, rows)
    }

    /// Block until the child exits; returns its exit code.
    pub fn wait(&self) -> io::Result<u32> {
        self.inner.wait()
    }

    /// Exit code if the child has already exited.
    pub fn try_wait(&self) -> io::Result<Option<u32>> {
        self.inner.try_wait()
    }

    pub fn kill(&self) -> io::Result<()> {
        self.inner.kill()
    }

    /// Close the pseudo-terminal. The reader then sees end of stream once
    /// remaining output is drained. Called automatically on drop.
    pub fn close(&mut self) {
        self.inner.close()
    }
}
