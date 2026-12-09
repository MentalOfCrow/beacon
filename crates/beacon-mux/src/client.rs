//! The client side: a connection to the daemon that a window (or a test,
//! or a script) drives with plain calls and reads events from.

use crate::protocol::{ClientMsg, PaneId, PaneInfo, ServerMsg, VERSION, read_frame, write_frame};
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
    /// The daemon went away; nothing more will arrive.
    Disconnected,
}

pub struct Client {
    out: async_mpsc::UnboundedSender<ClientMsg>,
    events: mpsc::Receiver<Event>,
    next_req: u32,
    /// What the daemon had when we connected.
    pub panes: Vec<PaneInfo>,
    pub layout: Vec<u8>,
    /// Whether this connection had to start the daemon.
    pub started_daemon: bool,
}

fn start_detached(launch: &Launch) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    std::process::Command::new(&launch.program)
        .args(&launch.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map(|_| ())
}

async fn open(pipe: &str, launch: Option<&Launch>) -> io::Result<(NamedPipeClient, bool)> {
    let mut started = false;
    for _ in 0..200 {
        match ClientOptions::new().open(pipe) {
            Ok(c) => return Ok((c, started)),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !started => match launch {
                Some(launch) => {
                    start_detached(launch)?;
                    started = true;
                }
                None => return Err(e),
            },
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
        let (out, mut outbox) = async_mpsc::unbounded_channel::<ClientMsg>();
        let (event_tx, events) = mpsc::channel();
        let (hello_tx, hello_rx) = mpsc::channel::<io::Result<(Vec<PaneInfo>, Vec<u8>, bool)>>();
        let pipe = pipe.to_string();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(async move {
                let hello = async {
                    let (stream, started) = open(&pipe, launch.as_ref()).await?;
                    let (mut r, mut w) = tokio::io::split(stream);
                    write_frame(&mut w, ClientMsg::Hello { version: VERSION }.encode()).await?;
                    let (ty, payload) = read_frame(&mut r).await?;
                    match ServerMsg::decode(ty, &payload)? {
                        ServerMsg::Hello { version, layout, panes } if version == VERSION => Ok((r, w, panes, layout, started)),
                        ServerMsg::Hello { version, .. } => Err(io::Error::other(format!("the running session daemon speaks version {version}, this program version {VERSION}; close all Beacon windows and shells to restart it"))),
                        _ => Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected answer from the session daemon")),
                    }
                };
                let (mut r, mut w) = match hello.await {
                    Ok((r, w, panes, layout, started)) => {
                        let _ = hello_tx.send(Ok((panes, layout, started)));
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
        let (panes, layout, started_daemon) = hello_rx.recv().map_err(|_| io::Error::other("the connection thread ended early"))??;
        Ok(Client { out, events, next_req: 1, panes, layout, started_daemon })
    }

    fn send(&self, msg: ClientMsg) {
        let _ = self.out.send(msg);
    }

    /// Ask for a new shell; the answer is an event carrying the returned number.
    pub fn spawn(&mut self, command: &str, cols: u16, rows: u16) -> u32 {
        let req = self.next_req;
        self.next_req += 1;
        self.send(ClientMsg::Spawn { req, cols, rows, command: command.into() });
        req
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
        self.events.try_recv().ok()
    }

    /// Wait up to `timeout` for the next event.
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}
