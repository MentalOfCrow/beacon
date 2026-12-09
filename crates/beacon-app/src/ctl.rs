//! `beacon ctl`: drive the session daemon from a command line, for
//! scripts and agents.
//!
//!   beacon ctl list [--json]            the panes: id, size, status, session, agent name, title
//!                                       (status: idle, busy or waiting)
//!   beacon ctl read <pane> [--lines N]  a pane's text (the last N lines)
//!   beacon ctl send <pane> <text> [--enter]
//!                                       type text into a pane
//!   beacon ctl spawn [command] [--session name]
//!                                       start a shell; prints its pane id. Without a
//!                                       session it joins the newest window's
//!   beacon ctl sessions [--json]        the sessions: name, shells, windows, status
//!   beacon ctl rename-session <name> <new name>
//!   beacon ctl end-session <name>       end a session's shells, and so the session
//!   beacon ctl kill <pane>              end a pane's shell
//!   beacon ctl wait <pane> <text> [--timeout seconds]
//!                                       wait until the pane shows the text
//!   beacon ctl wait <pane> --idle [--timeout seconds]
//!                                       wait until the pane is not busy
//!
//! All take `--pipe <name>` to talk to a daemon other than the user's
//! own. The exit code is 0 on success, 1 on failure, 2 on bad usage.

use crate::mcp::tail;
use beacon_mux::{Client, Launch};
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: beacon ctl list [--json] | read <pane> [--lines N] | send <pane> <text> [--enter] | spawn [command] [--session name] | sessions [--json] | rename-session <name> <new> | end-session <name> | kill <pane> | wait <pane> <text>|--idle [--timeout seconds]   (all: [--pipe name])";

/// Run a `ctl` command; `args` are the words after `ctl`. `shell` is the
/// command `spawn` runs when none is given. Returns the exit code.
pub fn run(args: &[String], shell: &str) -> i32 {
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let has = |name: &str| args.iter().any(|a| a == name);
    // Positional words: everything that is not a flag or a flag's value.
    let mut words = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pipe" | "--lines" | "--timeout" | "--session" => i += 1,
            "--json" | "--enter" | "--idle" => {}
            word => words.push(word.to_string()),
        }
        i += 1;
    }
    let Some(command) = words.first().cloned() else {
        eprintln!("{USAGE}");
        return 2;
    };
    let pane = || words.get(1).and_then(|w| w.parse::<u64>().ok());
    let pipe = flag("--pipe").unwrap_or_else(beacon_mux::default_pipe);

    // Only `spawn` starts a daemon; everything else needs one running.
    let launch = (command == "spawn").then(|| std::env::current_exe().ok()).flatten().map(|program| Launch { program, args: vec!["--daemon".into(), "--pipe".into(), pipe.clone()] });
    let mut client = match Client::connect(&pipe, launch, Arc::new(|| {})) {
        Ok(client) => client,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            eprintln!("beacon: no session daemon is running (start Beacon with session.persist, or use `beacon ctl spawn`)");
            return 1;
        }
        Err(e) => {
            eprintln!("beacon: session daemon: {e}");
            return 1;
        }
    };

    let result: std::io::Result<()> = (|| {
        match (command.as_str(), pane()) {
            ("list", _) => {
                let panes = client.list()?;
                if has("--json") {
                    let items: Vec<serde_json::Value> = panes.iter().map(|p| serde_json::json!({ "id": p.id, "cols": p.cols, "rows": p.rows, "status": p.status.name(), "title": p.title, "agent": p.label, "cwd": p.cwd, "session": p.session })).collect();
                    println!("{}", serde_json::Value::Array(items));
                } else {
                    for p in panes {
                        println!("{}\t{}x{}\t{}\t{}\t{}\t{}", p.id, p.cols, p.rows, p.status.name(), p.session, if p.label.is_empty() { "-" } else { &p.label }, p.title);
                    }
                }
            }
            ("read", Some(pane)) => {
                let text = client.read(pane)?;
                let lines = flag("--lines").and_then(|n| n.parse().ok()).unwrap_or(usize::MAX);
                println!("{}", tail(&text, lines));
            }
            ("send", Some(pane)) if words.len() >= 3 => {
                let mut text = words[2..].join(" ");
                if has("--enter") {
                    text.push('\r');
                }
                client.read(pane)?; // fails if there is no such pane
                client.input(pane, text.as_bytes());
                client.list()?; // an answer after the input proves it was taken
            }
            ("spawn", _) => {
                let line = if words.len() > 1 { words[1..].join(" ") } else { shell.to_string() };
                println!("{}", client.spawn_wait_to(&line, 120, 30, "", "", &flag("--session").unwrap_or_default())?);
            }
            ("sessions", _) => {
                let sessions = client.sessions()?;
                if has("--json") {
                    let items: Vec<serde_json::Value> = sessions.iter().map(|s| serde_json::json!({ "name": s.name, "panes": s.panes, "windows": s.windows, "status": s.status.name() })).collect();
                    println!("{}", serde_json::Value::Array(items));
                } else {
                    for s in sessions {
                        println!("{}\t{}\t{}\t{}", s.name, s.panes, s.windows, s.status.name());
                    }
                }
            }
            ("rename-session", _) if words.len() == 3 => {
                client.rename_session(&words[1], &words[2])?;
            }
            ("end-session", _) if words.len() == 2 => {
                if !client.sessions()?.iter().any(|s| s.name == words[1]) {
                    return Err(std::io::Error::other(format!("there is no session {}", words[1])));
                }
                client.end_session(&words[1]);
                client.sessions()?; // an answer after the request proves it was taken
            }
            ("kill", Some(pane)) => {
                client.read(pane)?;
                client.kill(pane);
                client.list()?;
            }
            ("wait", Some(pane)) if has("--idle") => {
                let deadline = Instant::now() + Duration::from_secs_f64(flag("--timeout").and_then(|s| s.parse().ok()).unwrap_or(30.0));
                // Prints what it ended as: idle, or waiting for the user.
                loop {
                    let Some(info) = client.list()?.into_iter().find(|p| p.id == pane) else {
                        return Err(std::io::Error::other(format!("there is no pane {pane}")));
                    };
                    if info.status != beacon_vt::Status::Busy {
                        println!("{}", info.status.name());
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(std::io::Error::new(ErrorKind::TimedOut, format!("pane {pane} was still busy")));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            ("wait", Some(pane)) if words.len() >= 3 => {
                let needle = words[2..].join(" ");
                let deadline = Instant::now() + Duration::from_secs_f64(flag("--timeout").and_then(|s| s.parse().ok()).unwrap_or(30.0));
                while !client.read(pane)?.contains(&needle) {
                    if Instant::now() >= deadline {
                        return Err(std::io::Error::new(ErrorKind::TimedOut, format!("pane {pane} did not show {needle:?} in time")));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            _ => return Err(std::io::Error::new(ErrorKind::InvalidInput, USAGE)),
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) if e.kind() == ErrorKind::InvalidInput => {
            eprintln!("{e}");
            2
        }
        Err(e) => {
            eprintln!("beacon: {e}");
            1
        }
    }
}
