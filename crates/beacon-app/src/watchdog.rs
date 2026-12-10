//! A watch on the window's thread. When it has been at one turn of its
//! loop for longer than a window may take, a note of what it was doing
//! is written, and on Windows a dump of every thread's stack with it,
//! so that a window that stopped answering can be explained afterwards.
//! Nothing leaves the machine: the files stay in the folder `folder`
//! names.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long one turn of the loop may take before it is written up.
const TOO_LONG: Duration = Duration::from_secs(5);
/// How many write-ups are kept; older ones are deleted.
const KEPT: usize = 4;

/// What the window's thread is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    Events,
    Output,
    Frame,
    Drawing,
    Showing,
    Settings,
}

impl Stage {
    fn about(n: u8) -> &'static str {
        match n {
            1 => "reading what the shells wrote",
            2 => "waiting for a frame to draw into",
            3 => "drawing a frame",
            4 => "showing a frame",
            5 => "applying a change of settings",
            _ => "handling an event of the window",
        }
    }
}

/// When this turn of the loop began, in milliseconds since the watch
/// started, plus one; zero while the loop waits for something to happen.
static BUSY: AtomicU64 = AtomicU64::new(0);
static STAGE: AtomicU8 = AtomicU8::new(0);
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn now() -> u64 {
    START.get().map_or(0, |start| start.elapsed().as_millis() as u64 + 1)
}

/// A turn of the loop begins.
pub fn busy() {
    STAGE.store(Stage::Events as u8, Ordering::Relaxed);
    BUSY.store(now(), Ordering::Relaxed);
}

/// The loop has nothing to do and waits.
pub fn idle() {
    BUSY.store(0, Ordering::Relaxed);
}

pub fn stage(stage: Stage) {
    STAGE.store(stage as u8, Ordering::Relaxed);
}

/// Where the write-ups go.
pub fn folder() -> Option<PathBuf> {
    if cfg!(windows) {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Beacon").join("hangs"))
    } else {
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local").join("state")))?;
        Some(state.join("beacon").join("hangs"))
    }
}

/// Start watching the thread that calls [`busy`] and [`idle`].
pub fn start() {
    let Some(dir) = folder() else { return };
    if START.set(Instant::now()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("watchdog".into()).spawn(move || {
        let mut written = 0;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let since = BUSY.load(Ordering::Relaxed);
            // One write-up for each turn that takes too long.
            if since != 0 && since != written && now().saturating_sub(since) > TOO_LONG.as_millis() as u64 {
                written = since;
                write_up(&dir, Stage::about(STAGE.load(Ordering::Relaxed)));
            }
        }
    });
}

fn write_up(dir: &Path, doing: &str) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let note = format!("Beacon {} stopped answering for more than {} seconds.\nIt was {doing}.\nProcess {}, {at} seconds after 1970.\n", env!("CARGO_PKG_VERSION"), TOO_LONG.as_secs(), std::process::id());
    let _ = std::fs::write(dir.join(format!("hang-{at}.txt")), note);
    dump(&dir.join(format!("hang-{at}.dmp")));
    prune(dir);
}

/// Keep the newest write-ups only.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut notes: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt") && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("hang-"))).collect();
    notes.sort();
    let extra = notes.len().saturating_sub(KEPT);
    for note in notes.into_iter().take(extra) {
        let _ = std::fs::remove_file(note.with_extension("dmp"));
        let _ = std::fs::remove_file(note);
    }
}

/// The stacks of every thread, for a debugger to read.
#[cfg(windows)]
fn dump(to: &Path) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{MiniDumpNormal, MiniDumpWithThreadInfo, MiniDumpWriteDump};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
    let Ok(file) = std::fs::File::create(to) else { return };
    // SAFETY: the process handle is the pseudo-handle of this process,
    // the file handle is open for writing until `file` is dropped after
    // the call, and the three optional pointers are null.
    let ok = unsafe { MiniDumpWriteDump(GetCurrentProcess(), GetCurrentProcessId(), file.as_raw_handle() as _, MiniDumpNormal | MiniDumpWithThreadInfo, std::ptr::null(), std::ptr::null(), std::ptr::null()) };
    drop(file);
    if ok == 0 {
        let _ = std::fs::remove_file(to);
    }
}

#[cfg(not(windows))]
fn dump(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_up_says_what_the_window_was_doing_and_old_ones_go() {
        let dir = std::env::temp_dir().join(format!("beacon-hangs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..KEPT + 2 {
            std::fs::write(dir.join(format!("hang-100000000{n}.txt")), "old").unwrap();
            std::fs::write(dir.join(format!("hang-100000000{n}.dmp")), "old").unwrap();
        }
        write_up(&dir, Stage::about(Stage::Frame as u8));
        let mut notes: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".txt")).collect();
        notes.sort();
        assert_eq!(notes.len(), KEPT);
        assert!(!notes.contains(&"hang-1000000000.txt".to_string()) && !dir.join("hang-1000000000.dmp").exists(), "the oldest went, with its dump");
        let newest = std::fs::read_to_string(dir.join(notes.last().unwrap())).unwrap();
        assert!(newest.contains("waiting for a frame to draw into"), "{newest}");
        // On Windows the stacks are written beside the note.
        if cfg!(windows) {
            let dump = dir.join(notes.last().unwrap()).with_extension("dmp");
            assert!(std::fs::metadata(&dump).is_ok_and(|m| m.len() > 1000), "a dump was written");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
