//! The session daemon: it owns the shells and their terminal state, so
//! they keep running when no window is open, and any number of clients
//! can look at and type into them.

use crate::os::Listener;
use crate::protocol::{ATTACH_AUTO, ATTACH_NEW, ClientMsg, PaneId, PaneInfo, ServerMsg, SessionInfo, VERSION, read_frame, write_frame};
use beacon_pty::{Pty, SpawnOptions};
use beacon_vt::{Status, Terminal, status::Tracker};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How long a daemon nobody has connected to waits before giving up.
const IDLE_START: Duration = Duration::from_secs(30);

type ClientId = u64;
type SessionId = u64;

/// A named set of panes with the arrangement the last window gave them.
struct Session {
    id: SessionId,
    name: String,
    layout: Vec<u8>,
    /// Counts up each time a window leaves a session: the largest is
    /// the session most recently left.
    left: u64,
    /// When the last window left it, or when it began.
    since: std::time::Instant,
}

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
    session: SessionId,
    /// When it last wrote anything.
    wrote: Instant,
}

impl Pane {
    /// What it runs and where, in a few words.
    fn running(&self) -> String {
        running(&self.label, &self.term.title().unwrap_or_default(), &self.term.pwd().and_then(|pwd| beacon_vt::directory_of(&pwd)).unwrap_or_else(|| self.cwd.clone()))
    }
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
    sessions: Vec<Session>,
    /// The session each window shows. Clients that are not windows are not here.
    windows: HashMap<ClientId, SessionId>,
    next_session: SessionId,
    leaves: u64,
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

    fn session_id(&self, name: &str) -> Option<SessionId> {
        self.sessions.iter().find(|s| s.name == name).map(|s| s.id)
    }

    fn session_name(&self, id: SessionId) -> String {
        self.sessions.iter().find(|s| s.id == id).map(|s| s.name.clone()).unwrap_or_default()
    }

    /// A new session: under `name`, or under the smallest number no session has.
    fn new_session(&mut self, name: Option<&str>) -> SessionId {
        let name = match name {
            Some(name) => name.to_string(),
            None => (1u32..).map(|n| n.to_string()).find(|n| self.session_id(n).is_none()).unwrap_or_default(),
        };
        let id = self.next_session;
        self.next_session += 1;
        self.sessions.push(Session { id, name, layout: Vec::new(), left: 0, since: std::time::Instant::now() });
        id
    }

    /// The session a window asking for `attach` gets.
    fn attach(&mut self, attach: &str) -> SessionId {
        match attach.trim() {
            ATTACH_NEW => self.new_session(None),
            // The one most recently left with no window on it now.
            ATTACH_AUTO => {
                let free = self.sessions.iter().filter(|s| !self.windows.values().any(|w| *w == s.id)).max_by_key(|s| s.left).map(|s| s.id);
                free.unwrap_or_else(|| self.new_session(None))
            }
            // Names starting with + are kept for asks like the two above.
            name if name.starts_with('+') => self.new_session(None),
            name => self.session_id(name).unwrap_or_else(|| self.new_session(Some(name))),
        }
    }

    /// Where a pane goes when its client names no session and has none:
    /// the session of the newest window, else the one last left.
    fn default_session(&mut self) -> SessionId {
        let newest = self.windows.iter().max_by_key(|(client, _)| **client).map(|(_, session)| *session);
        newest.or_else(|| self.sessions.iter().max_by_key(|s| s.left).map(|s| s.id)).unwrap_or_else(|| self.new_session(None))
    }

    /// Forget sessions with no panes that no window shows.
    fn prune(&mut self) {
        let (panes, windows) = (&self.panes, &self.windows);
        self.sessions.retain(|s| panes.values().any(|p| p.session == s.id) || windows.values().any(|w| *w == s.id));
    }

    fn session_list(&self) -> Vec<SessionInfo> {
        self.sessions
            .iter()
            .map(|s| {
                let panes = self.panes.values().filter(|p| p.session == s.id);
                let mut oldest: Vec<(&PaneId, &Pane)> = self.panes.iter().filter(|(_, p)| p.session == s.id).collect();
                oldest.sort_by_key(|(id, _)| **id);
                let shells: Vec<String> = oldest.iter().map(|(_, p)| p.running()).collect();
                let screen = oldest.iter().max_by_key(|(_, p)| p.wrote).map(|(_, p)| last_lines(&p.term.plain_text().unwrap_or_default(), 8)).unwrap_or_default();
                SessionInfo {
                    name: s.name.clone(),
                    panes: panes.clone().count() as u32,
                    windows: self.windows.values().filter(|w| **w == s.id).count() as u32,
                    status: panes.map(|p| p.status).max_by_key(|status| *status as u8).unwrap_or(Status::Idle),
                    about: about(shells.iter().cloned()),
                    idle: s.since.elapsed().as_secs().min(u32::MAX as u64) as u32,
                    shells: shells.into_iter().filter(|s| !s.is_empty()).take(12).collect(),
                    screen,
                }
            })
            .collect()
    }

    fn spawn(&mut self, cols: u16, rows: u16, command: &str, cwd: String, label: String, session: SessionId) -> io::Result<PaneId> {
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
        self.panes.insert(id, Pane { pty, input, term, size: (cols, rows), watchers: Vec::new(), tracker: Tracker::new(), status: Status::Idle, label, cwd, session, wrote: Instant::now() });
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
                // Nobody is looking at a session no window shows: the
                // windows there are hear that it wants the user.
                if status == Status::Waiting && !self.windows.values().any(|s| *s == p.session) {
                    let session = self.sessions.iter().find(|s| s.id == p.session).map(|s| s.name.clone()).unwrap_or_default();
                    for tx in self.windows.keys().filter_map(|window| self.clients.get(window)) {
                        let _ = tx.send(ServerMsg::Calling { session: session.clone(), what: p.running() });
                    }
                }
            }
        }
    }

    /// The panes a client sees: those of its session if it is a window,
    /// all of them otherwise.
    fn list(&self, client: ClientId) -> Vec<PaneInfo> {
        let only = self.windows.get(&client);
        let mut panes: Vec<PaneInfo> = self.panes.iter().filter(|(_, p)| only.is_none_or(|s| *s == p.session)).map(|(id, p)| PaneInfo { id: *id, cols: p.size.0, rows: p.size.1, title: p.term.title().unwrap_or_default(), status: p.status, label: p.label.clone(), cwd: p.cwd.clone(), session: self.session_name(p.session) }).collect();
        panes.sort_by_key(|p| p.id);
        panes
    }

    fn handle(&mut self, client: ClientId, msg: ClientMsg) {
        match msg {
            ClientMsg::Hello { attach, .. } => {
                let (mut name, mut layout) = (String::new(), Vec::new());
                if !attach.is_empty() {
                    // A session is shown by one window: asking for one
                    // that is on show brings its window forward instead.
                    if let Some(taken) = self.session_id(attach.trim()).filter(|id| !attach.starts_with('+') && self.windows.values().any(|w| w == id)) {
                        for (window, _) in self.windows.iter().filter(|(_, s)| **s == taken) {
                            self.send(*window, ServerMsg::Raise);
                        }
                        return self.send(client, ServerMsg::Taken { session: attach.trim().to_string() });
                    }
                    let id = self.attach(&attach);
                    self.windows.insert(client, id);
                    if let Some(s) = self.sessions.iter().find(|s| s.id == id) {
                        (name, layout) = (s.name.clone(), s.layout.clone());
                    }
                }
                self.send(client, ServerMsg::Hello { version: VERSION, session: name, layout, panes: self.list(client) });
            }
            ClientMsg::List { req } => self.send(client, ServerMsg::Panes { req, panes: self.list(client) }),
            ClientMsg::Sessions { req } => self.send(client, ServerMsg::Sessions { req, sessions: self.session_list() }),
            ClientMsg::RenameSession { req, name, to } => {
                let to = to.trim().to_string();
                let answer = match self.session_id(&name) {
                    None => ServerMsg::Error { req, message: format!("there is no session {name}") },
                    Some(_) if to.is_empty() || to.starts_with('+') || to.chars().any(char::is_control) => ServerMsg::Error { req, message: "a session's name cannot be empty or start with +".into() },
                    Some(id) if self.session_id(&to).is_some_and(|other| other != id) => ServerMsg::Error { req, message: format!("there is already a session {to}") },
                    Some(id) => {
                        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
                            s.name = to.clone();
                        }
                        // The windows showing it learn their new name.
                        for (window, _) in self.windows.iter().filter(|(_, s)| **s == id) {
                            self.send(*window, ServerMsg::Renamed { name: to.clone() });
                        }
                        ServerMsg::Sessions { req, sessions: self.session_list() }
                    }
                };
                self.send(client, answer);
            }
            ClientMsg::EndSession { name } => {
                if let Some(id) = self.session_id(&name) {
                    for p in self.panes.values().filter(|p| p.session == id) {
                        let _ = p.pty.kill();
                    }
                }
            }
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
            ClientMsg::Spawn { req, cols, rows, command, cwd, label, session } => {
                let session = match (session.as_str(), self.windows.get(&client)) {
                    ("", Some(own)) => *own,
                    ("", None) => self.default_session(),
                    (name, _) => self.session_id(name).unwrap_or_else(|| self.new_session(Some(name))),
                };
                let answer = match self.spawn(cols, rows, &command, cwd, label.clone(), session) {
                    Ok(pane) => {
                        // The other windows on its session hear of it, and show it.
                        let size = self.panes[&pane].size;
                        for (other, _) in self.windows.iter().filter(|(other, s)| **other != client && **s == session) {
                            self.send(*other, ServerMsg::Added { pane, cols: size.0, rows: size.1, label: label.clone() });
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
            ClientMsg::Move { pane, session } => {
                let name = session.trim();
                if name.is_empty() || name.starts_with('+') || !self.panes.contains_key(&pane) {
                    return;
                }
                let to = self.session_id(name).unwrap_or_else(|| self.new_session(Some(name)));
                let Some(p) = self.panes.get_mut(&pane) else { return };
                p.session = to;
                p.watchers.retain(|c| *c != client);
                let (size, label) = (p.size, p.label.clone());
                // A window showing where it went gets it as a tab.
                for (window, _) in self.windows.iter().filter(|(window, s)| **window != client && **s == to) {
                    self.send(*window, ServerMsg::Added { pane, cols: size.0, rows: size.1, label: label.clone() });
                }
            }
            ClientMsg::SetLayout(bytes) => {
                let own = self.windows.get(&client).copied();
                if let Some(s) = self.sessions.iter_mut().find(|s| Some(s.id) == own) {
                    s.layout = bytes;
                }
            }
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Output(id, bytes) => {
                let Some(p) = self.panes.get_mut(&id) else { return };
                p.term.write(&bytes);
                p.wrote = Instant::now();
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
                self.prune();
            }
            Event::Client(id, Some(msg)) => self.handle(id, msg),
            Event::Client(id, None) => {
                self.clients.remove(&id);
                for p in self.panes.values_mut() {
                    p.watchers.retain(|c| *c != id);
                }
                // The session a window leaves is the first to come back.
                if let Some(session) = self.windows.remove(&id) {
                    self.leaves += 1;
                    if let Some(s) = self.sessions.iter_mut().find(|s| s.id == session) {
                        s.left = self.leaves;
                        s.since = std::time::Instant::now();
                    }
                }
                self.prune();
            }
        }
    }
}

/// What a shell is running and where, in a few words: an agent's name
/// or else the program's title, and the last part of its directory.
fn running(label: &str, title: &str, dir: &str) -> String {
    let last = |path: &str| path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default().to_string();
    // Titles such as C:\WINDOWS\system32\cmd.exe, and ones that are the directory itself.
    let what = if !label.is_empty() { label.to_string() } else { last(title) };
    let place = last(dir);
    match (what.is_empty() || what == place, place.is_empty()) {
        (true, true) => String::new(),
        (true, false) => place,
        (false, true) => what,
        (false, false) => format!("{what} in {place}"),
    }
}

/// The last `most` lines of `text` that have anything on them, each cut
/// to what a small preview can show.
fn last_lines(text: &str, most: usize) -> String {
    let mut lines: Vec<String> = text.lines().rev().map(str::trim_end).filter(|l| !l.is_empty()).take(most).map(|l| l.chars().take(160).collect()).collect();
    lines.reverse();
    lines.join("\n")
}

/// A session's shells in a line: the first three that differ, and how
/// many more there are.
fn about(shells: impl Iterator<Item = String>) -> String {
    let mut all: Vec<String> = Vec::new();
    for shell in shells.filter(|s| !s.is_empty()) {
        if !all.contains(&shell) {
            all.push(shell);
        }
    }
    let more = all.len().saturating_sub(3);
    all.truncate(3);
    let mut line = all.join(", ");
    if more > 0 {
        line.push_str(&format!(" and {more} more"));
    }
    line
}

/// Serve clients on the pipe `pipe` until there is nothing left to
/// serve: no shells and no clients. Fails at once if another daemon
/// already owns the pipe.
pub async fn serve(pipe: &str) -> io::Result<()> {
    let mut server = Listener::bind(pipe)?;
    let (events, mut inbox) = mpsc::unbounded_channel();
    let mut d = Daemon { panes: HashMap::new(), clients: HashMap::new(), sessions: Vec::new(), windows: HashMap::new(), next_session: 1, leaves: 0, next_pane: 1, scrollback: 10_000, events: events.clone() };
    let (mut next_client, mut served) = (1u64, false);
    let started = Instant::now();
    // A pseudo-terminal does not always close its output when the shell
    // exits (ConPTY never does; elsewhere a program left running keeps it
    // open), so watch the children and close theirs; the readers then finish.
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
            connected = server.accept() => {
                let stream = connected?;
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

#[cfg(test)]
mod tests {
    use super::{about, last_lines, running};

    #[test]
    fn a_session_says_what_its_shells_run_and_where() {
        assert_eq!(running("", r"C:\WINDOWS\system32\cmd.exe", r"C:\work\app"), "cmd.exe in app");
        assert_eq!(running("fix-login", "claude", "/work/app.worktrees/fix-login/"), "fix-login", "said once");
        assert_eq!(running("", "nvim", ""), "nvim");
        assert_eq!(running("", "", "/home/me/notes"), "notes");
        assert_eq!(running("", "/home/me/notes", "/home/me/notes"), "notes", "a title that is the directory");
        assert_eq!(running("", "", ""), "");
        let shells = ["a in x", "", "a in x", "b", "c", "d", "e"].map(String::from);
        assert_eq!(about(shells.into_iter()), "a in x, b, c and 2 more");
        assert_eq!(about(std::iter::empty()), "");
        assert_eq!(last_lines("one\n\ntwo  \nthree\n\n\n", 2), "two\nthree");
        assert_eq!(last_lines("", 8), "");
    }
}
