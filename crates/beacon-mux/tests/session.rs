//! End to end: a real daemon, real shells, clients that come and go.

use beacon_mux::{Client, Event};
use beacon_vt::{Status, Terminal};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A pipe of the test's own, a shell that prompts, and what to type into
/// it to learn its directory and to ring the bell.
#[cfg(windows)]
mod os {
    pub fn pipe() -> String {
        format!(r"\\.\pipe\beacon-mux-test-{}", std::process::id())
    }
    pub const SHELL: &str = "cmd.exe /d /q /k prompt $G";
    pub const WHERE: &[u8] = b"cd\r";
    pub const BELL: &[u8] = b"echo \x07\r";
}
#[cfg(unix)]
mod os {
    pub fn pipe() -> String {
        std::env::temp_dir().join(format!("beacon-mux-test-{}.sock", std::process::id())).display().to_string()
    }
    pub const SHELL: &str = "env PS1=$ sh";
    pub const WHERE: &[u8] = b"pwd\r";
    pub const BELL: &[u8] = b"printf '\\a'\r";
}

/// Connect as a script would: not a window, seeing every session.
fn connect(pipe: &str) -> Client {
    window(pipe, "")
}

/// Connect as a window asking for the session `attach`.
fn window(pipe: &str, attach: &str) -> Client {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Client::connect_as(pipe, None, attach, Arc::new(|| {})) {
            Ok(c) => return c,
            Err(e) if Instant::now() > deadline => panic!("could not connect: {e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Feed a client's events for `pane` into `term` until its text contains `needle`.
fn until(client: &Client, term: &mut Terminal, pane: u64, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let text = term.plain_text().unwrap();
        if text.contains(needle) {
            return;
        }
        assert!(Instant::now() < deadline, "never saw {needle:?}; screen:\n{text}");
        match client.wait(Duration::from_millis(200)) {
            Some(Event::Output { pane: p, bytes }) | Some(Event::Replay { pane: p, bytes, .. }) if p == pane => term.write(&bytes),
            Some(Event::Exited { pane: p }) if p == pane => panic!("the shell exited"),
            _ => {}
        }
    }
}

#[test]
fn shells_outlive_their_clients() {
    let pipe = os::pipe();
    let daemon = {
        let pipe = pipe.clone();
        std::thread::spawn(move || beacon_mux::daemon::run(&pipe))
    };

    // First client: start a shell and run something in it.
    let mut first = window(&pipe, beacon_mux::ATTACH_AUTO);
    assert!(first.panes.is_empty() && first.layout.is_empty());
    assert_eq!(first.session, "1", "the first window gets a session of its own");
    let req = first.spawn(os::SHELL, 80, 24);
    let pane = loop {
        match first.wait(Duration::from_secs(10)).expect("an answer to spawn") {
            Event::Spawned { req: r, pane } if r == req => break pane,
            Event::SpawnFailed { message, .. } => panic!("spawn failed: {message}"),
            _ => {}
        }
    };
    first.attach(pane);
    first.set_layout(b"one tab");
    let mut term = Terminal::new(80, 24).unwrap();
    first.input(pane, b"echo first-marker\r");
    until(&first, &mut term, pane, "first-marker\n");
    drop(first); // the window closes

    // Second client: the shell is still there, with what it showed.
    // (Once the daemon has seen the first one go.)
    let mut watcher = connect(&pipe);
    let deadline = Instant::now() + Duration::from_secs(10);
    while watcher.sessions().unwrap().iter().any(|s| s.windows > 0) {
        assert!(Instant::now() < deadline, "the daemon never noticed the window closing");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(watcher.sessions().unwrap().iter().map(|s| (s.name.as_str(), s.panes, s.windows)).collect::<Vec<_>>(), vec![("1", 1, 0)]);
    drop(watcher);
    let mut second = window(&pipe, beacon_mux::ATTACH_AUTO);
    assert_eq!(second.session, "1", "the next window comes back to the session that was left");
    assert_eq!(second.panes.iter().map(|p| (p.id, p.cols, p.rows)).collect::<Vec<_>>(), vec![(pane, 80, 24)]);
    assert_eq!(second.layout, b"one tab");
    second.attach(pane);
    let mut term = Terminal::new(80, 24).unwrap();
    until(&second, &mut term, pane, "first-marker\n");
    // And it still takes input.
    second.input(pane, b"echo second-marker\r");
    until(&second, &mut term, pane, "second-marker\n");

    // A third client, as a script would be: it can list and read panes,
    // and the pane it starts is announced to the client already there.
    let mut script = connect(&pipe);
    assert_eq!(script.list().unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), vec![pane]);
    assert!(script.read(pane).unwrap().contains("second-marker"));
    assert!(script.read(pane + 100).is_err(), "no such pane");
    let home = std::env::temp_dir().canonicalize().unwrap().display().to_string().trim_start_matches(r"\\?\").to_string();
    let extra = script.spawn_wait_in(os::SHELL, 60, 10, &home, "helper").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match second.wait(Duration::from_millis(200)) {
            Some(Event::Added { pane: p, cols: 60, rows: 10, label }) if p == extra && label == "helper" => break,
            _ => assert!(Instant::now() < deadline, "the new pane was not announced"),
        }
    }
    let listed = second.list().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!((listed[1].label.as_str(), listed[1].cwd.as_str()), ("helper", home.as_str()));
    assert_eq!((listed[0].label.as_str(), listed[0].cwd.as_str()), ("", ""));
    // The named pane really started in its directory.
    script.input(extra, os::WHERE);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !script.read(extra).unwrap().to_lowercase().contains(&home.to_lowercase()) {
        assert!(Instant::now() < deadline, "the pane is not in {home}: {:?}", script.read(extra));
        std::thread::sleep(Duration::from_millis(100));
    }

    // Sessions. A window opened while another is showing a session gets
    // a new one, with nothing in it and nothing of the first's to see.
    let mut other = window(&pipe, beacon_mux::ATTACH_AUTO);
    assert_eq!((other.session.as_str(), other.panes.len(), other.layout.len()), ("2", 0, 0));
    let theirs = other.spawn_wait(os::SHELL, 70, 20).unwrap();
    other.set_layout(b"their tab");
    assert_eq!(other.list().unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), vec![theirs], "a window sees its own session");
    assert_eq!(second.list().unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), vec![pane, extra]);
    let all = script.list().unwrap();
    assert_eq!(all.iter().map(|p| (p.id, p.session.as_str())).collect::<Vec<_>>(), vec![(pane, "1"), (extra, "1"), (theirs, "2")], "a script sees them all, and where they are");
    // A session is renamed for everyone, and its windows are told.
    assert!(script.rename_session("2", "1").is_err(), "the name is taken");
    assert!(script.rename_session("9", "work").is_err(), "no such session");
    let sessions = script.rename_session("2", "work").unwrap();
    assert_eq!(sessions.iter().map(|s| (s.name.as_str(), s.panes, s.windows)).collect::<Vec<_>>(), vec![("1", 2, 1), ("work", 1, 1)]);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match other.wait(Duration::from_millis(200)) {
            Some(Event::Renamed { name }) if name == "work" => break,
            _ => assert!(Instant::now() < deadline, "the window was not told its session's new name"),
        }
    }
    // A script starts a pane in a session by name; only that session's window hears.
    let sent = script.spawn_wait_to(os::SHELL, 50, 12, "", "", "work").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match other.wait(Duration::from_millis(200)) {
            Some(Event::Added { pane: p, .. }) if p == sent => break,
            _ => assert!(Instant::now() < deadline, "the session's window did not hear of the new pane"),
        }
    }
    while let Some(event) = second.wait(Duration::from_millis(50)) {
        assert!(!matches!(event, Event::Added { .. }), "the other session's window heard of it: {event:?}");
    }
    // A session is shown by one window: asking by name for one on show is
    // refused, and its window is asked to come forward.
    let refused = Client::connect_as(&pipe, None, "work", Arc::new(|| {})).err().expect("a second window on a session");
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists, "{refused}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match other.wait(Duration::from_millis(200)) {
            Some(Event::Raise) => break,
            _ => assert!(Instant::now() < deadline, "the session's window was not asked to come forward"),
        }
    }
    // The list says what each runs, and shows the end of a screen.
    let listed = script.sessions().unwrap();
    assert_eq!(listed.iter().map(|s| s.panes).collect::<Vec<_>>(), vec![2, 2]);
    // cmd sets a title; a plain sh started nowhere in particular says
    // nothing of what it runs or where, and is left out of the words.
    if cfg!(windows) {
        assert_eq!(listed.iter().map(|s| s.shells.len()).collect::<Vec<_>>(), vec![2, 2]);
    }
    assert!(listed.iter().all(|s| !s.screen.is_empty()), "{listed:?}");
    // A pane moves to another session: its window gets it, and the one that sent it lets go.
    second.move_pane(extra, "work");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match other.wait(Duration::from_millis(200)) {
            Some(Event::Added { pane: p, .. }) if p == extra => break,
            _ => assert!(Instant::now() < deadline, "the pane did not arrive in the other session"),
        }
    }
    assert_eq!(second.list().unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), vec![pane]);
    // And back, to a session by name from a script.
    other.move_pane(extra, "1");
    let deadline = Instant::now() + Duration::from_secs(10);
    while second.list().unwrap().len() != 2 {
        assert!(Instant::now() < deadline, "the pane did not come back");
        std::thread::sleep(Duration::from_millis(20));
    }
    second.attach(extra);
    // Ending a session ends its shells; with its window gone it is forgotten.
    script.end_session("work");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut gone = 0;
    while gone < 2 {
        match other.wait(Duration::from_millis(200)) {
            Some(Event::Exited { pane: p }) if p == theirs || p == sent => gone += 1,
            _ => assert!(Instant::now() < deadline, "the session's shells did not end"),
        }
    }
    drop(other);
    let deadline = Instant::now() + Duration::from_secs(10);
    while script.sessions().unwrap().len() != 1 {
        assert!(Instant::now() < deadline, "the ended session is still listed: {:?}", script.sessions());
        std::thread::sleep(Duration::from_millis(20));
    }

    // Status: a bell makes the pane wait for the user, and everyone is
    // told; input ends the wait, and the pane then goes quiet.
    let status_of = |c: &mut Client, id| c.list().unwrap().into_iter().find(|p| p.id == id).unwrap().status;
    script.input(extra, os::BELL);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match second.wait(Duration::from_millis(200)) {
            Some(Event::Status { pane: p, status: Status::Waiting }) if p == extra => break,
            _ => assert!(Instant::now() < deadline, "the bell was not reported"),
        }
    }
    assert_eq!(status_of(&mut script, extra), Status::Waiting);
    script.input(extra, b"\r");
    let deadline = Instant::now() + Duration::from_secs(10);
    while status_of(&mut script, extra) != Status::Idle {
        assert!(Instant::now() < deadline, "the pane did not go idle");
        std::thread::sleep(Duration::from_millis(100));
    }
    // A bell in a session no window shows: the windows there are hear of it.
    let far = script.spawn_wait_to(os::SHELL, 60, 10, "", "", "quiet").unwrap();
    script.input(far, os::BELL);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match second.wait(Duration::from_millis(200)) {
            Some(Event::Calling { session, .. }) if session == "quiet" => break,
            _ => assert!(Instant::now() < deadline, "the window did not hear of the waiting session"),
        }
    }
    script.kill(far);
    script.kill(extra);
    drop(script);

    // Ending the last shell with no client left ends the daemon.
    second.kill(pane);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match second.wait(Duration::from_millis(200)) {
            Some(Event::Exited { pane: p }) if p == pane => break,
            _ => assert!(Instant::now() < deadline, "the shell did not exit"),
        }
    }
    drop(second);
    daemon.join().unwrap().unwrap();
}
