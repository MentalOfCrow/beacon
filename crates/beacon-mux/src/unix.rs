//! The Unix transport: a socket in the user's runtime directory, and a
//! daemon started in a session of its own.

use crate::client::Launch;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tokio::net::{UnixListener, UnixStream};

/// One connection, as the daemon and as the client hold it.
pub type ServerStream = UnixStream;
pub type ClientStream = UnixStream;

/// The socket the current user's daemon listens on. It is called a
/// pipe everywhere, after the Windows transport.
pub fn default_pipe() -> String {
    pipe_of(crate::protocol::VERSION)
}

/// Whether a daemon listens on `pipe`.
pub fn listening(pipe: &str) -> bool {
    std::os::unix::net::UnixStream::connect(pipe).is_ok()
}

/// End the process serving `pipe`, if its program is called beacon,
/// and wait for it to be gone.
#[cfg(target_os = "linux")]
pub fn end_daemon(pipe: &str) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let ours = std::os::unix::net::UnixStream::connect(pipe)?;
    // SAFETY: the structure and its length are ours and outlive the call.
    let pid = unsafe {
        let mut peer: libc::ucred = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        if libc::getsockopt(ours.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut peer as *mut libc::ucred).cast(), &mut len) != 0 {
            return Err(io::Error::last_os_error());
        }
        peer.pid
    };
    let program = std::fs::read_link(format!("/proc/{pid}/exe"))?;
    if !program.file_name().is_some_and(|name| name.to_string_lossy().starts_with("beacon")) {
        return Err(io::Error::other(format!("the socket is served by {}, which is not Beacon; it was left alone", program.display())));
    }
    // SAFETY: a plain system call.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(io::Error::last_os_error());
    }
    drop(ours);
    for _ in 0..200 {
        if !listening(pipe) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "the daemon did not end"))
}

#[cfg(not(target_os = "linux"))]
pub fn end_daemon(_pipe: &str) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "ending a daemon of another version is not supported here"))
}

/// The socket of the current user's daemon of protocol version `version`.
pub fn pipe_of(version: u32) -> String {
    let name = |user: &str| format!("beacon-mux-v{version}{user}.sock");
    let path = match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir).join(name("")),
        // SAFETY: a plain system call that cannot fail.
        None => std::env::temp_dir().join(name(&format!("-{}", unsafe { libc::getuid() }))),
    };
    path.to_string_lossy().into_owned()
}

/// Where the daemon takes connections.
pub struct Listener {
    pipe: String,
    server: UnixListener,
}

impl Listener {
    /// Fails at once if another daemon already owns the socket.
    pub fn bind(pipe: &str) -> io::Result<Self> {
        let server = match UnixListener::bind(pipe) {
            // The file may be what a daemon that was killed left behind:
            // it is in use only if somebody answers there.
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && std::os::unix::net::UnixStream::connect(pipe).is_err() => {
                std::fs::remove_file(pipe)?;
                UnixListener::bind(pipe)?
            }
            other => other?,
        };
        // Only this user may connect, wherever the socket is.
        std::fs::set_permissions(pipe, std::fs::Permissions::from_mode(0o600))?;
        Ok(Listener { pipe: pipe.to_string(), server })
    }

    /// The next client to connect.
    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        Ok(self.server.accept().await?.0)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.pipe);
    }
}

/// Connect to the daemon on `pipe`: `NotFound` if none is listening.
pub async fn connect(pipe: &str) -> io::Result<ClientStream> {
    UnixStream::connect(pipe).await.map_err(|e| match e.kind() {
        // The socket of a daemon that is gone.
        io::ErrorKind::ConnectionRefused => io::Error::new(io::ErrorKind::NotFound, e),
        _ => e,
    })
}

/// Start the daemon as a process of its own: in a new session, with no
/// terminal and none of our standard streams, so it does not keep the
/// terminal or pipes of whoever started this program open after we are
/// gone, and is not ended along with us.
pub fn start_detached(launch: &Launch) -> io::Result<()> {
    let mut command = Command::new(&launch.program);
    command.args(&launch.args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: only system calls that are safe after fork. The process
    // we wait for below is the one in between, which ends at once: the
    // daemon is its child, and so is nobody's to wait for.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            match libc::fork() {
                0 => Ok(()),
                pid if pid > 0 => libc::_exit(0),
                _ => Err(io::Error::last_os_error()),
            }
        });
    }
    command.spawn()?.wait().map(drop)
}
