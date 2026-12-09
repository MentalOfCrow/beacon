//! The session daemon: it owns the shells and their terminal state, so
//! they keep running when no window is open, and any number of clients
//! can look at and type into them.

use crate::protocol::{ClientMsg, PaneId, PaneInfo, ServerMsg, VERSION, read_frame, write_frame};
use beacon_pty::{Pty, SpawnOptions};
use beacon_vt::{Status, Terminal, status::Tracker};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::mpsc;

/// How long a daemon nobody has connected to waits before giving up.
const IDLE_START: Duration = Duration::from_secs(30);

type ClientId = u64;

struct Pane {
    pty: Pty,
    input: Box<dyn Write + Send>,
    /// The authoritative terminal: present whether or not anyone watches.
    term: Terminal,
    size: (u16, u16),
    watchers: Vec<ClientId>,
    tracker: Tracker,
    /// The status clients were last told.
    status: Status,
    label: String,
    cwd: String,
}

enum Event {
    Output(PaneId, Vec<u8>),
    Closed(PaneId),
    /// A message from a client, or None when it went away.
    Client(ClientId, Option<ClientMsg>),
}

struct Daemon {
    panes: HashMap<PaneId, Pane>,
    clients: HashMap<ClientId, mpsc::UnboundedSender<ServerMsg>>,
    layout: Vec<u8>,
    next_pane: PaneId,
    /// Lines of history a pane keeps; the last window to say so decides.
    scrollback: usize,
    events: mpsc::UnboundedSender<Event>,
}

impl Daemon {
    fn send(&self, client: ClientId, msg: ServerMsg) {
        if let Some(tx) = self.clients.get(&client) {
            let _ = tx.send(msg);
        }
    }

    fn spawn(&mut self, cols: u16, rows: u16, command: &str, cwd: String, label: String) -> io::Result<PaneId> {
        let (cols, rows) = (cols.max(2), rows.max(1));
        let mut pty = Pty::spawn(&SpawnOptions {
            command_line: command.into(),
            cwd: (!cwd.is_empty()).then(|| cwd.clone().into()),
            env: vec![("TERM".into(), "xterm-256color".into()), ("COLORTERM".into(), "truecolor".into())],
            cols,
            rows,
        })?;
        let mut reader = pty.take_reader().ok_or_else(|| io::Error::other("no pty reader"))?;
        let input = pty.take_writer().ok_or_else(|| io::Error::other("no pty writer"))?;
        let mut term = Terminal::new(cols, rows).map_err(io::Error::other)?;
        term.set_scrollback(self.scrollback);
        let id = self.next_pane;
        self.next_pane += 1;
        let events = self.events.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || events.send(Event::Output(id, buf[..n].to_vec())).is_err() {
                    break;
                }
            }
            let _ = events.send(Event::Closed(id));
        });
        self.panes.insert(id, Pane { pty, input, term, size: (cols, rows), watchers: Vec::new(), tracker: Tracker::new(), status: Status::Idle, label, cwd });
        Ok(id)
    }

    /// Tell every client about panes whose status changed.
    fn sync_status(&mut self) {
        let now = Instant::now();
        for (id, p) in &mut self.panes {
            let status = p.tracker.status(now);
            if status != p.status {
                p.status = status;
                for tx in self.clients.values() {
                    let _ = tx.send(ServerMsg::Status { pane: *id, status });
                }
            }
        }
    }

    fn list(&self) -> Vec<PaneInfo> {
        let mut panes: Vec<PaneInfo> = self.panes.iter().map(|(id, p)| PaneInfo { id: *id, cols: p.size.0, rows: p.size.1, title: p.term.title().unwrap_or_default(), status: p.status, label: p.label.clone(), cwd: p.cwd.clone() }).collect();
        panes.sort_by_key(|p| p.id);
        panes
    }

    fn handle(&mut self, client: ClientId, msg: ClientMsg) {
        match msg {
            ClientMsg::Hello { .. } => self.send(client, ServerMsg::Hello { version: VERSION, layout: self.layout.clone(), panes: self.list() }),
            ClientMsg::List { req } => self.send(client, ServerMsg::Panes { req, panes: self.list() }),
            ClientMsg::Scrollback { lines } => {
                self.scrollback = lines as usize;
                for pane in self.panes.values_mut() {
                    pane.term.set_scrollback(lines as usize);
                }
            }
            ClientMsg::Read { req, pane } => {
                let answer = match self.panes.get(&pane) {
                    Some(p) => ServerMsg::Text { req, text: p.term.plain_text().unwrap_or_default() },
                    None => ServerMsg::Error { req, message: format!("there is no pane {pane}") },
                };
                self.send(client, answer);
            }
            ClientMsg::Spawn { req, cols, rows, command, cwd, label } => {
                let answer = match self.spawn(cols, rows, &command, cwd, label.clone()) {
                    Ok(pane) => {
                        // Other clients hear of it, so an open window can show it.
                        let size = self.panes[&pane].size;
                        for (other, tx) in &self.clients {
                            if *other != client {
                                let _ = tx.send(ServerMsg::Added { pane, cols: size.0, rows: size.1, label: label.clone() });
                            }
                        }
                        ServerMsg::Spawned { req, pane }
                    }
                    Err(e) => ServerMsg::Error { req, message: e.to_string() },
                };
                self.send(client, answer);
            }
            ClientMsg::Attach { pane } => {
                let Some(p) = self.panes.get_mut(&pane) else { return self.send(client, ServerMsg::Exited { pane }) };
                if !p.watchers.contains(&client) {
                    p.watchers.push(client);
                }
                let (cols, rows) = p.size;
                let mut bytes = p.term.format_state().unwrap_or_default();
                // The window title is not part of that state; send it along.
                if let Some(title) = p.term.title() {
                    bytes.extend(format!("\x1b]2;{}\x07", title.replace(['\x07', '\x1b'], "")).into_bytes());
                }
                self.send(client, ServerMsg::Replay { pane, cols, rows, bytes });
            }
            ClientMsg::Input { pane, bytes } => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    let _ = p.input.write_all(&bytes);
                    p.tracker.input(&bytes, Instant::now());
                }
            }
            ClientMsg::Resize { pane, cols, rows, cell_w, cell_h } => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    let size = (cols.max(2), rows.max(1));
                    if size != p.size {
                        p.size = size;
                        let _ = p.pty.resize(size.0, size.1);
                    }
                    let _ = p.term.resize(size.0, size.1, cell_w.into(), cell_h.into());
                }
            }
            ClientMsg::Kill { pane } => {
                if let Some(p) = self.panes.get(&pane) {
                    let _ = p.pty.kill();
                }
            }
            ClientMsg::SetLayout(bytes) => self.layout = bytes,
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Output(id, bytes) => {
                let Some(p) = self.panes.get_mut(&id) else { return };
                p.term.write(&bytes);
                p.tracker.output(&bytes, Instant::now());
                p.watchers.retain(|c| self.clients.get(c).is_some_and(|tx| tx.send(ServerMsg::Output { pane: id, bytes: bytes.clone() }).is_ok()));
            }
            Event::Closed(id) => {
                if self.panes.remove(&id).is_some() {
                    // Everyone hears about it, so no client keeps a dead pane in its layout.
                    for tx in self.clients.values() {
                        let _ = tx.send(ServerMsg::Exited { pane: id });
                    }
                }
            }
            Event::Client(id, Some(msg)) => self.handle(id, msg),
            Event::Client(id, None) => {
                self.clients.remove(&id);
                for p in self.panes.values_mut() {
                    p.watchers.retain(|c| *c != id);
                }
            }
        }
    }
}

/// Serve clients on the named pipe `pipe` until there is nothing left to
/// serve: no shells and no clients. Fails at once if another daemon
/// already owns the pipe.
pub async fn serve(pipe: &str) -> io::Result<()> {
    let mut server = ServerOptions::new().first_pipe_instance(true).create(pipe)?;
    let (events, mut inbox) = mpsc::unbounded_channel();
    let mut d = Daemon { panes: HashMap::new(), clients: HashMap::new(), layout: Vec::new(), next_pane: 1, scrollback: 10_000, events: events.clone() };
    let (mut next_client, mut served) = (1u64, false);
    let started = Instant::now();
    // ConPTY does not close its output when the shell exits, so watch the
    // children and close their pseudo-consoles; the readers then finish.
    let mut tick = tokio::time::interval(Duration::from_millis(100));

    loop {
        tokio::select! {
            _ = tick.tick() => {
                for p in d.panes.values_mut() {
                    if matches!(p.pty.try_wait(), Ok(Some(_))) {
                        p.pty.close();
                    }
                }
                d.sync_status(); // busy panes go idle as time passes
            }
            connected = server.connect() => {
                connected?;
                let stream = std::mem::replace(&mut server, ServerOptions::new().create(pipe)?);
                let (mut r, mut w) = tokio::io::split(stream);
                let id = next_client;
                next_client += 1;
                served = true;
                let (tx, mut outbox) = mpsc::unbounded_channel::<ServerMsg>();
                d.clients.insert(id, tx);
                tokio::spawn(async move {
                    while let Some(msg) = outbox.recv().await {
                        if write_frame(&mut w, msg.encode()).await.is_err() {
                            break;
                        }
                    }
                });
                let events = events.clone();
                tokio::spawn(async move {
                    loop {
                        let msg = match read_frame(&mut r).await {
                            Ok((ty, payload)) => ClientMsg::decode(ty, &payload).ok(),
                            Err(_) => None,
                        };
                        let gone = msg.is_none();
                        if events.send(Event::Client(id, msg)).is_err() || gone {
                            break;
                        }
                    }
                });
            }
            Some(event) = inbox.recv() => {
                d.event(event);
                d.sync_status();
            }
        }
        if d.panes.is_empty() && d.clients.is_empty() && (served || started.elapsed() > IDLE_START) {
            return Ok(());
        }
    }
}

/// Run the daemon on this thread until it has nothing left to serve.
pub fn run(pipe: &str) -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(serve(pipe))
}
