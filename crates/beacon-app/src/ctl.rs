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
//!   beacon ctl sessions [--json]        the sessions: name, shells, windows, status, seconds since left, what runs
//!   beacon ctl rename-session <name> <new name>
//!   beacon ctl end-session <name> [--yes]
//!                                       end a session's shells, and so the session. It
//!                                       asks first; --yes answers for you, and is needed
//!                                       where there is nobody to ask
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
use std::io::{BufRead, ErrorKind, IsTerminal};
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: beacon ctl list [--json] | read <pane> [--lines N] | send <pane> <text> [--enter] | spawn [command] [--session name] | sessions [--json] | rename-session <name> <new> | end-session <name> [--yes] | kill <pane> | wait <pane> <text>|--idle [--timeout seconds]   (all: [--pipe name])";

/// What ending a session does, as the question to ask before it.
fn ending(name: &str, shells: usize, windows: usize) -> String {
    let shells = if shells == 1 { "its shell".to_string() } else { format!("its {shells} shells") };
    let closes = match windows {
        0 => "",
        1 => ", and close its window",
        _ => ", and close its windows",
    };
    format!("End session {name} and {shells}{closes}?")
}

/// Ask `question` of whoever is at the terminal, and return whether the
/// answer read from `input` is yes. Where there is no terminal there is
/// nobody to ask, and that is an error: not asking has to be said.
fn agreed(question: &str, terminal: bool, input: &mut dyn BufRead) -> std::io::Result<bool> {
    if !terminal {
        return Err(std::io::Error::other("there is nobody to ask here; say --yes to end the session without being asked"));
    }
    eprint!("{question} [y/N] ");
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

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
            "--json" | "--enter" | "--idle" | "--yes" => {}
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
                    let items: Vec<serde_json::Value> = sessions.iter().map(|s| serde_json::json!({ "name": s.name, "panes": s.panes, "windows": s.windows, "status": s.status.name(), "about": s.about, "idle": s.idle })).collect();
                    println!("{}", serde_json::Value::Array(items));
                } else {
                    for s in sessions {
                        println!("{}\t{}\t{}\t{}\t{}\t{}", s.name, s.panes, s.windows, s.status.name(), s.idle, s.about);
                    }
                }
            }
            ("rename-session", _) if words.len() == 3 => {
                client.rename_session(&words[1], &words[2])?;
            }
            ("end-session", _) if words.len() == 2 => {
                let Some(session) = client.sessions()?.into_iter().find(|s| s.name == words[1]) else {
                    return Err(std::io::Error::other(format!("there is no session {}", words[1])));
                };
                let stdin = std::io::stdin();
                if !has("--yes") && !agreed(&ending(&session.name, session.panes as usize, session.windows as usize), stdin.is_terminal(), &mut stdin.lock())? {
                    return Err(std::io::Error::other(format!("session {} was kept", session.name)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ending_a_session_takes_a_yes() {
        let answer = |text: &str, terminal: bool| agreed("End it?", terminal, &mut text.as_bytes()).ok();
        assert_eq!(answer("y\n", true), Some(true));
        assert_eq!(answer(" YES \r\n", true), Some(true));
        for no in ["n\n", "\n", "", "yeah\n", "no\n"] {
            assert_eq!(answer(no, true), Some(false), "{no:?}");
        }
        // With nobody to ask, the answer is not taken from what is piped in.
        assert_eq!(answer("y\n", false), None);
    }

    #[test]
    fn the_question_says_what_ends() {
        assert_eq!(ending("work", 1, 0), "End session work and its shell?");
        assert_eq!(ending("work", 3, 1), "End session work and its 3 shells, and close its window?");
        assert_eq!(ending("work", 2, 2), "End session work and its 2 shells, and close its windows?");
    }
}
