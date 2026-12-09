//! Spike 4: a daemon owns the shell; clients attach, detach and reattach.
//!
//!   beacon-spike-mux daemon
//!   beacon-spike-mux attach [--send "<line>"] [--expect "<text>"] [--kill]
//!
//! `attach` starts the daemon detached if it is not running. On attach the
//! daemon replays the terminal state, then streams live output. The client
//! keeps its own terminal and prints what it sees.
//!
//! Wire format, both directions: [type: u8][len: u32 LE][payload].

use beacon_pty::{Pty, SpawnOptions};
use beacon_vt::{Format, Terminal};
use std::{
    io::{self, Read, Write},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, WriteHalf},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    sync::mpsc,
};

const PIPE: &str = r"\\.\pipe\beacon-spike-mux";
const GRID: (u16, u16) = (100, 30);

// client -> daemon
const C_INPUT: u8 = 1;
const C_KILL: u8 = 2;
// daemon -> client
const S_REPLAY: u8 = 10;
const S_OUTPUT: u8 = 11;
const S_EXITED: u8 = 12;

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, ty: u8, payload: &[u8]) -> io::Result<()> {
    let mut head = [0u8; 5];
    head[0] = ty;
    head[1..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&head).await?;
    w.write_all(payload).await?;
    w.flush().await
}

async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head).await?;
    let len = u32::from_le_bytes(head[1..].try_into().unwrap()) as usize;
    if len > 64 << 20 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).await?;
    Ok((head[0], payload))
}

// ------------------------------------------------------------------ daemon

async fn daemon() -> io::Result<()> {
    let mut pty = Pty::spawn(&SpawnOptions {
        command_line: "cmd.exe /d /q /k prompt $G".into(),
        cwd: None,
        env: vec![],
        cols: GRID.0,
        rows: GRID.1,
    })?;
    let mut pty_in = pty.take_writer().unwrap();
    let mut reader = pty.take_reader().unwrap();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || out_tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    // The authoritative terminal: always present, whether or not anyone is attached.
    let mut term = Terminal::new(GRID.0, GRID.1).map_err(io::Error::other)?;

    let mut server = ServerOptions::new().first_pipe_instance(true).create(PIPE)?;
    let mut client: Option<WriteHalf<NamedPipeServer>> = None;
    let mut generation = 0u64;
    let (frame_tx, mut frame_rx) = mpsc::unbounded_channel::<(u64, Option<(u8, Vec<u8>)>)>();

    // ConPTY does not close its output when the shell exits, so watch the
    // child and close the pseudo-console ourselves; the reader then drains.
    let mut child_check = tokio::time::interval(Duration::from_millis(100));

    loop {
        tokio::select! {
            _ = child_check.tick() => {
                if pty.try_wait()?.is_some() { pty.close(); }
            }
            connected = server.connect() => {
                connected?;
                let pipe = std::mem::replace(&mut server, ServerOptions::new().create(PIPE)?);
                let (mut r, mut w) = tokio::io::split(pipe);
                let replay = term.format(Format::Vt).map_err(io::Error::other)?;
                if write_frame(&mut w, S_REPLAY, &replay).await.is_ok() {
                    generation += 1;
                    let (generation, tx) = (generation, frame_tx.clone());
                    tokio::spawn(async move {
                        loop {
                            let frame = read_frame(&mut r).await.ok();
                            let done = frame.is_none();
                            if tx.send((generation, frame)).is_err() || done { break; }
                        }
                    });
                    client = Some(w); // a new client replaces the old one
                }
            }
            chunk = out_rx.recv() => {
                let Some(chunk) = chunk else {
                    if let Some(w) = &mut client { let _ = write_frame(w, S_EXITED, &[]).await; }
                    return Ok(()); // shell exited
                };
                term.write(&chunk);
                if let Some(w) = &mut client
                    && write_frame(w, S_OUTPUT, &chunk).await.is_err()
                {
                    client = None;
                }
            }
            Some((from, frame)) = frame_rx.recv() => {
                if from != generation { continue; } // stale client
                match frame {
                    Some((C_INPUT, bytes)) => { pty_in.write_all(&bytes)?; }
                    Some((C_KILL, _)) => { pty.kill()?; }
                    Some(_) => {}
                    None => client = None, // detached; the shell keeps running
                }
            }
        }
    }
}

// ------------------------------------------------------------------ client

fn spawn_daemon_detached() -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = CREATE_NO_WINDOW;
    std::process::Command::new(std::env::current_exe()?)
        .arg("daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map(|_| ())
}

async fn connect() -> io::Result<(tokio::net::windows::named_pipe::NamedPipeClient, bool)> {
    let mut started = false;
    for _ in 0..100 {
        match ClientOptions::new().open(PIPE) {
            Ok(c) => return Ok((c, started)),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !started => {
                spawn_daemon_detached()?;
                started = true;
            }
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "daemon did not come up"))
}

async fn attach(send: Option<String>, expect: Option<String>, kill: bool) -> io::Result<bool> {
    let (pipe, started) = connect().await?;
    println!("daemon: {}", if started { "started by this client" } else { "already running" });
    let (mut r, mut w) = tokio::io::split(pipe);
    let mut term = Terminal::new(GRID.0, GRID.1).map_err(io::Error::other)?;

    let (ty, replay) = read_frame(&mut r).await?;
    assert_eq!(ty, S_REPLAY);
    term.write(&replay);
    println!("--- screen restored on attach ({} replay bytes) ---", replay.len());
    println!("{}", term.plain_text().map_err(io::Error::other)?);
    println!("--- end ---");

    if kill {
        write_frame(&mut w, C_KILL, &[]).await?;
    }
    if let Some(line) = &send {
        write_frame(&mut w, C_INPUT, format!("{line}\r").as_bytes()).await?;
    }
    let mut ok = expect.is_none() && !kill;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !ok {
        let Ok(frame) = tokio::time::timeout_at(deadline, read_frame(&mut r)).await else { break };
        match frame {
            Ok((S_OUTPUT, bytes)) => {
                term.write(&bytes);
                if let Some(e) = &expect {
                    ok = term.plain_text().map_err(io::Error::other)?.contains(e.as_str());
                }
            }
            Ok((S_EXITED, _)) | Err(_) => {
                println!("daemon: shell exited");
                ok = kill;
                break;
            }
            Ok(_) => {}
        }
    }
    if send.is_some() || expect.is_some() {
        println!("--- screen at detach ---");
        println!("{}", term.plain_text().map_err(io::Error::other)?);
        println!("--- end ---");
    }
    Ok(ok)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let result = match args.first().map(String::as_str) {
        Some("daemon") => rt.block_on(daemon()).map(|_| true),
        Some("attach") => rt.block_on(attach(get("--send"), get("--expect"), args.iter().any(|a| a == "--kill"))),
        _ => {
            eprintln!("usage: beacon-spike-mux daemon | attach [--send <line>] [--expect <text>] [--kill]");
            std::process::exit(2);
        }
    };
    match result {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("expectation not met");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
