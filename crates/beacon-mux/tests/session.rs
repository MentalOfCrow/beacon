//! End to end: a real daemon, real shells, clients that come and go.
#![cfg(windows)]

use beacon_mux::{Client, Event};
use beacon_vt::{Status, Terminal};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn connect(pipe: &str) -> Client {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Client::connect(pipe, None, Arc::new(|| {})) {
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
    let pipe = format!(r"\\.\pipe\beacon-mux-test-{}", std::process::id());
    let daemon = {
        let pipe = pipe.clone();
        std::thread::spawn(move || beacon_mux::daemon::run(&pipe))
    };

    // First client: start a shell and run something in it.
    let mut first = connect(&pipe);
    assert!(first.panes.is_empty() && first.layout.is_empty());
    let req = first.spawn("cmd.exe /d /q /k prompt $G", 80, 24);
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
    let mut second = connect(&pipe);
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
    let extra = script.spawn_wait_in("cmd.exe /d /q /k prompt $G", 60, 10, &home, "helper").unwrap();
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
    script.input(extra, b"cd\r");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !script.read(extra).unwrap().to_lowercase().contains(&home.to_lowercase()) {
        assert!(Instant::now() < deadline, "the pane is not in {home}: {:?}", script.read(extra));
        std::thread::sleep(Duration::from_millis(100));
    }

    // Status: a bell makes the pane wait for the user, and everyone is
    // told; input ends the wait, and the pane then goes quiet.
    let status_of = |c: &mut Client, id| c.list().unwrap().into_iter().find(|p| p.id == id).unwrap().status;
    script.input(extra, b"echo \x07\r");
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
