//! The client side: a connection to the daemon that a window (or a test,
//! or a script) drives with plain calls and reads events from.

use crate::protocol::{ClientMsg, PaneId, PaneInfo, ServerMsg, SessionInfo, VERSION, read_frame, write_frame};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::mpsc as async_mpsc;

/// How to start the daemon when none is running.
#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Spawned { req: u32, pane: PaneId },
    SpawnFailed { req: u32, message: String },
    Replay { pane: PaneId, cols: u16, rows: u16, bytes: Vec<u8> },
    Output { pane: PaneId, bytes: Vec<u8> },
    Exited { pane: PaneId },
    /// An answer to a request made with [`Client::read`] or the like.
    Text { req: u32, text: String },
    Panes { req: u32, panes: Vec<PaneInfo> },
    /// Another client started a pane.
    Added { pane: PaneId, cols: u16, rows: u16, label: String },
    /// A pane became idle, busy or waiting.
    Status { pane: PaneId, status: beacon_vt::Status },
    /// An answer to [`Client::sessions`] or [`Client::rename_session`].
    Sessions { req: u32, sessions: Vec<SessionInfo> },
    /// The session this window shows was given a new name.
    Renamed { name: String },
    /// The daemon went away; nothing more will arrive.
    Disconnected,
}

/// A way to reach one pane that can be handed around and kept after
/// the [`Client`] it came from is borrowed elsewhere. Writing to it
/// sends input to the pane's shell.
#[derive(Clone)]
pub struct PaneHandle {
    pub pane: PaneId,
    out: async_mpsc::UnboundedSender<ClientMsg>,
}

impl PaneHandle {
    pub fn resize(&self, cols: u16, rows: u16, cell_w: u16, cell_h: u16) {
        let _ = self.out.send(ClientMsg::Resize { pane: self.pane, cols, rows, cell_w, cell_h });
    }

    pub fn kill(&self) {
        let _ = self.out.send(ClientMsg::Kill { pane: self.pane });
    }
}

impl io::Write for PaneHandle {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.out.send(ClientMsg::Input { pane: self.pane, bytes: bytes.to_vec() }).map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Client {
    out: async_mpsc::UnboundedSender<ClientMsg>,
    events: mpsc::Receiver<Event>,
    /// Events that arrived while waiting for a particular answer.
    backlog: std::cell::RefCell<std::collections::VecDeque<Event>>,
    next_req: u32,
    /// What the daemon had when we connected.
    pub panes: Vec<PaneInfo>,
    pub layout: Vec<u8>,
    /// The session this connection shows as a window, or empty.
    pub session: String,
    /// Whether this connection had to start the daemon.
    pub started_daemon: bool,
}

/// Quote one argument the way the Windows command-line rules expect.
fn quote(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                backslashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Start the daemon as a process of its own: no console, and none of
/// our handles, so it does not keep the terminal or pipes of whoever
/// started this program open after we are gone.
fn start_detached(launch: &Launch) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW};
    let program: Vec<u16> = launch.program.as_os_str().encode_wide().chain([0]).collect();
    let line = std::iter::once(quote(&launch.program.to_string_lossy())).chain(launch.args.iter().map(|a| quote(a))).collect::<Vec<_>>().join(" ");
    let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
    // SAFETY: every pointer is to a buffer that lives across the call,
    // and the two handles we are given back are closed exactly once.
    unsafe {
        let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut info: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(program.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP, std::ptr::null(), std::ptr::null(), &startup, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(info.hThread);
        CloseHandle(info.hProcess);
    }
    Ok(())
}

async fn open(pipe: &str, launch: Option<&Launch>) -> io::Result<(NamedPipeClient, bool)> {
    let mut started = false;
    let mut missing = 0;
    for _ in 0..200 {
        match ClientOptions::new().open(pipe) {
            Ok(c) => return Ok((c, started)),
            // A running daemon has no pipe to offer for a moment each time
            // it takes a connection, so one miss does not mean it is gone.
            Err(e) if e.kind() == io::ErrorKind::NotFound && !started => {
                missing += 1;
                match launch {
                    Some(launch) if missing >= 3 => {
                        start_detached(launch)?;
                        started = true;
                    }
                    Some(_) => {}
                    None => return Err(e),
                }
            }
            Err(_) => {} // not up yet, or every pipe instance is busy
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "the session daemon did not come up"))
}

impl Client {
    /// Connect to the daemon on `pipe`, starting it with `launch` if it
    /// is not running. `wake` is called, from another thread, whenever
    /// events are waiting.
    pub fn connect(pipe: &str, launch: Option<Launch>, wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<Client> {
        Self::connect_as(pipe, launch, "", wake)
    }

    /// Connect as a window showing a session: one by name (made if there
    /// is none), [`crate::ATTACH_AUTO`] for the one most recently left
    /// without a window, or [`crate::ATTACH_NEW`]. An empty `attach` is
    /// a client that is not a window, which sees every session's panes.
    pub fn connect_as(pipe: &str, launch: Option<Launch>, attach: &str, wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<Client> {
        let attach = attach.to_string();
        let (out, mut outbox) = async_mpsc::unbounded_channel::<ClientMsg>();
        let (event_tx, events) = mpsc::channel();
        let (hello_tx, hello_rx) = mpsc::channel::<io::Result<(Vec<PaneInfo>, Vec<u8>, String, bool)>>();
        let pipe = pipe.to_string();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(async move {
                let hello = async {
                    let (stream, started) = open(&pipe, launch.as_ref()).await?;
                    let (mut r, mut w) = tokio::io::split(stream);
                    write_frame(&mut w, ClientMsg::Hello { version: VERSION, attach }.encode()).await?;
                    let (ty, payload) = read_frame(&mut r).await?;
                    match ServerMsg::decode(ty, &payload)? {
                        ServerMsg::Hello { version, session, layout, panes } if version == VERSION => Ok((r, w, panes, layout, session, started)),
                        ServerMsg::Hello { version, .. } => Err(io::Error::other(format!("the running session daemon speaks version {version}, this program version {VERSION}; close all Beacon windows and shells to restart it"))),
                        _ => Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected answer from the session daemon")),
                    }
                };
                let (mut r, mut w) = match hello.await {
                    Ok((r, w, panes, layout, session, started)) => {
                        let _ = hello_tx.send(Ok((panes, layout, session, started)));
                        (r, w)
                    }
                    Err(e) => {
                        let _ = hello_tx.send(Err(e));
                        return;
                    }
                };
                let reader = async {
                    loop {
                        let event = match read_frame(&mut r).await.and_then(|(ty, p)| ServerMsg::decode(ty, &p)) {
                            Ok(ServerMsg::Spawned { req, pane }) => Event::Spawned { req, pane },
                            Ok(ServerMsg::Error { req, message }) => Event::SpawnFailed { req, message },
                            Ok(ServerMsg::Replay { pane, cols, rows, bytes }) => Event::Replay { pane, cols, rows, bytes },
                            Ok(ServerMsg::Output { pane, bytes }) => Event::Output { pane, bytes },
                            Ok(ServerMsg::Exited { pane }) => Event::Exited { pane },
                            Ok(ServerMsg::Text { req, text }) => Event::Text { req, text },
                            Ok(ServerMsg::Panes { req, panes }) => Event::Panes { req, panes },
                            Ok(ServerMsg::Added { pane, cols, rows, label }) => Event::Added { pane, cols, rows, label },
                            Ok(ServerMsg::Status { pane, status }) => Event::Status { pane, status },
                            Ok(ServerMsg::Sessions { req, sessions }) => Event::Sessions { req, sessions },
                            Ok(ServerMsg::Renamed { name }) => Event::Renamed { name },
                            Ok(ServerMsg::Hello { .. }) => continue,
                            Err(_) => {
                                let _ = event_tx.send(Event::Disconnected);
                                wake();
                                break;
                            }
                        };
                        if event_tx.send(event).is_err() {
                            break; // the Client was dropped
                        }
                        wake();
                    }
                };
                let writer = async {
                    while let Some(msg) = outbox.recv().await {
                        if write_frame(&mut w, msg.encode()).await.is_err() {
                            break;
                        }
                    }
                };
                // Either side ending ends the connection: the daemon going
                // away, or the Client being dropped.
                tokio::select! {
                    _ = reader => {}
                    _ = writer => {}
                }
            });
        });
        let (panes, layout, session, started_daemon) = hello_rx.recv().map_err(|_| io::Error::other("the connection thread ended early"))??;
        Ok(Client { out, events, backlog: Default::default(), next_req: 1, panes, layout, session, started_daemon })
    }

    fn send(&self, msg: ClientMsg) {
        let _ = self.out.send(msg);
    }

    /// Ask for a new shell; the answer is an event carrying the returned number.
    pub fn spawn(&mut self, command: &str, cols: u16, rows: u16) -> u32 {
        self.spawn_in(command, cols, rows, "", "")
    }

    /// Start a shell in the directory `cwd` under the name `label`;
    /// either may be empty. The answer arrives as an event.
    pub fn spawn_in(&mut self, command: &str, cols: u16, rows: u16, cwd: &str, label: &str) -> u32 {
        self.spawn_to(command, cols, rows, cwd, label, "")
    }

    /// As [`Client::spawn_in`], into the session `session` (made if
    /// there is none by that name); empty for this client's own.
    pub fn spawn_to(&mut self, command: &str, cols: u16, rows: u16, cwd: &str, label: &str, session: &str) -> u32 {
        let req = self.request();
        self.send(ClientMsg::Spawn { req, cols, rows, command: command.into(), cwd: cwd.into(), label: label.into(), session: session.into() });
        req
    }

    /// Wait for the answer to request `req`, keeping other events for later.
    fn answer<T>(&self, req: u32, mut pick: impl FnMut(Event) -> Result<io::Result<T>, Event>) -> io::Result<T> {
        loop {
            match self.events.recv_timeout(Duration::from_secs(10)) {
                Ok(Event::SpawnFailed { req: r, message }) if r == req => return Err(io::Error::other(message)),
                Ok(Event::Disconnected) | Err(mpsc::RecvTimeoutError::Disconnected) => return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the session daemon went away")),
                Ok(event) => match pick(event) {
                    Ok(result) => return result,
                    Err(other) => self.backlog.borrow_mut().push_back(other),
                },
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(io::Error::new(io::ErrorKind::TimedOut, "the session daemon did not answer")),
            }
        }
    }

    fn request(&mut self) -> u32 {
        self.next_req += 1;
        self.next_req - 1
    }

    /// Start a new shell and wait for the daemon to say it is running.
    pub fn spawn_wait(&mut self, command: &str, cols: u16, rows: u16) -> io::Result<PaneId> {
        self.spawn_wait_in(command, cols, rows, "", "")
    }

    /// As [`Client::spawn_in`], waiting for the daemon's answer.
    pub fn spawn_wait_in(&mut self, command: &str, cols: u16, rows: u16, cwd: &str, label: &str) -> io::Result<PaneId> {
        self.spawn_wait_to(command, cols, rows, cwd, label, "")
    }

    /// As [`Client::spawn_to`], waiting for the daemon's answer.
    pub fn spawn_wait_to(&mut self, command: &str, cols: u16, rows: u16, cwd: &str, label: &str, session: &str) -> io::Result<PaneId> {
        let req = self.spawn_to(command, cols, rows, cwd, label, session);
        self.answer(req, |event| match event {
            Event::Spawned { req: r, pane } if r == req => Ok(Ok(pane)),
            other => Err(other),
        })
    }

    /// The text of a pane, scrollback included.
    pub fn read(&mut self, pane: PaneId) -> io::Result<String> {
        let req = self.request();
        self.send(ClientMsg::Read { req, pane });
        self.answer(req, |event| match event {
            Event::Text { req: r, text } if r == req => Ok(Ok(text)),
            other => Err(other),
        })
    }

    /// The sessions the daemon has now.
    pub fn sessions(&mut self) -> io::Result<Vec<SessionInfo>> {
        let req = self.request();
        self.send(ClientMsg::Sessions { req });
        self.sessions_answer(req)
    }

    /// Give the session `name` the name `to`; the sessions afterwards.
    pub fn rename_session(&mut self, name: &str, to: &str) -> io::Result<Vec<SessionInfo>> {
        let req = self.request();
        self.send(ClientMsg::RenameSession { req, name: name.into(), to: to.into() });
        self.sessions_answer(req)
    }

    fn sessions_answer(&self, req: u32) -> io::Result<Vec<SessionInfo>> {
        self.answer(req, |event| match event {
            Event::Sessions { req: r, sessions } if r == req => Ok(Ok(sessions)),
            other => Err(other),
        })
    }

    /// End every shell of a session, and with them the session.
    pub fn end_session(&self, name: &str) {
        self.send(ClientMsg::EndSession { name: name.into() });
    }

    /// Have every pane keep this many lines of history, from now on.
    pub fn set_scrollback(&self, lines: u32) {
        self.send(ClientMsg::Scrollback { lines });
    }

    /// The panes the daemon has now.
    pub fn list(&mut self) -> io::Result<Vec<PaneInfo>> {
        let req = self.request();
        self.send(ClientMsg::List { req });
        self.answer(req, |event| match event {
            Event::Panes { req: r, panes } if r == req => Ok(Ok(panes)),
            other => Err(other),
        })
    }

    pub fn handle(&self, pane: PaneId) -> PaneHandle {
        PaneHandle { pane, out: self.out.clone() }
    }

    pub fn attach(&self, pane: PaneId) {
        self.send(ClientMsg::Attach { pane });
    }

    pub fn input(&self, pane: PaneId, bytes: &[u8]) {
        self.send(ClientMsg::Input { pane, bytes: bytes.to_vec() });
    }

    pub fn resize(&self, pane: PaneId, cols: u16, rows: u16, cell_w: u16, cell_h: u16) {
        self.send(ClientMsg::Resize { pane, cols, rows, cell_w, cell_h });
    }

    pub fn kill(&self, pane: PaneId) {
        self.send(ClientMsg::Kill { pane });
    }

    pub fn set_layout(&self, layout: &[u8]) {
        self.send(ClientMsg::SetLayout(layout.to_vec()));
    }

    /// The next waiting event, if any.
    pub fn poll(&self) -> Option<Event> {
        let waiting = self.backlog.borrow_mut().pop_front();
        waiting.or_else(|| self.events.try_recv().ok())
    }

    /// Wait up to `timeout` for the next event.
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        let waiting = self.backlog.borrow_mut().pop_front();
        waiting.or_else(|| self.events.recv_timeout(timeout).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn arguments_are_quoted_for_windows() {
        assert_eq!(quote("--daemon"), r#""--daemon""#);
        assert_eq!(quote(r"\\.\pipe\beacon mux"), r#""\\.\pipe\beacon mux""#);
        assert_eq!(quote(r"C:\dir\"), r#""C:\dir\\""#, "a trailing backslash must not escape the quote");
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
    }
}
