//! The Windows transport: a named pipe, and a daemon started with no
//! console.

use crate::client::Launch;
use std::io;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};

/// One connection, as the daemon and as the client hold it.
pub type ServerStream = NamedPipeServer;
pub type ClientStream = NamedPipeClient;

/// The pipe the current user's daemon listens on.
pub fn default_pipe() -> String {
    pipe_of(crate::protocol::VERSION)
}

/// The pipe of the current user's daemon of protocol version `version`.
pub fn pipe_of(version: u32) -> String {
    let user: String = std::env::var("USERNAME").unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).collect();
    format!(r"\\.\pipe\beacon-mux-v{version}-{user}")
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Whether a daemon listens on `pipe`. Does not connect to it.
pub fn listening(pipe: &str) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_SEM_TIMEOUT, GetLastError};
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
    // SAFETY: the name is a nul-terminated buffer that outlives the call.
    // A pipe that is there but busy times out; one that is not is not found.
    unsafe { WaitNamedPipeW(wide(pipe).as_ptr(), 1) != 0 || GetLastError() == ERROR_SEM_TIMEOUT }
}

/// End the process serving `pipe`, if its program is called beacon,
/// and wait for it to be gone.
pub fn end_daemon(pipe: &str) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject};
    // Every instance of the pipe may be taken for a moment.
    let mut tries = 0;
    let ours = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe) {
            Ok(file) => break file,
            Err(e) if e.kind() == io::ErrorKind::NotFound || tries >= 40 => return Err(e),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    };
    // SAFETY: the handles are open across the calls that use them, the
    // buffers outlive theirs, and the process handle is closed once.
    unsafe {
        let mut pid = 0u32;
        if GetNamedPipeServerProcessId(ours.as_raw_handle() as _, &mut pid) == 0 {
            return Err(io::Error::last_os_error());
        }
        let process = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut name = [0u16; 1024];
        let mut len = name.len() as u32;
        let known = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len) != 0;
        let program = String::from_utf16_lossy(&name[..len as usize]);
        let file = program.rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
        let done = if !known || !file.starts_with("beacon") {
            Err(io::Error::other(format!("the pipe is served by {program}, which is not Beacon; it was left alone")))
        } else if TerminateProcess(process, 0) == 0 {
            Err(io::Error::last_os_error())
        } else if WaitForSingleObject(process, 5000) != WAIT_OBJECT_0 {
            Err(io::Error::new(io::ErrorKind::TimedOut, "the daemon did not end"))
        } else {
            Ok(())
        };
        CloseHandle(process);
        done
    }
}

/// Where the daemon takes connections.
pub struct Listener {
    pipe: String,
    server: NamedPipeServer,
}

impl Listener {
    /// Fails at once if another daemon already owns the pipe.
    pub fn bind(pipe: &str) -> io::Result<Self> {
        Ok(Listener { pipe: pipe.to_string(), server: ServerOptions::new().first_pipe_instance(true).create(pipe)? })
    }

    /// The next client to connect.
    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        self.server.connect().await?;
        Ok(std::mem::replace(&mut self.server, ServerOptions::new().create(&self.pipe)?))
    }
}

/// Connect to the daemon on `pipe`: `NotFound` if none is listening.
pub async fn connect(pipe: &str) -> io::Result<ClientStream> {
    ClientOptions::new().open(pipe)
}

/// Quote one argument the way the Windows command-line rules expect.
fn quote(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                backslashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Start the daemon as a process of its own: no console, and none of
/// our handles, so it does not keep the terminal or pipes of whoever
/// started this program open after we are gone.
pub fn start_detached(launch: &Launch) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW};
    let program: Vec<u16> = launch.program.as_os_str().encode_wide().chain([0]).collect();
    let line = std::iter::once(quote(&launch.program.to_string_lossy())).chain(launch.args.iter().map(|a| quote(a))).collect::<Vec<_>>().join(" ");
    let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
    // SAFETY: every pointer is to a buffer that lives across the call,
    // and the two handles we are given back are closed exactly once.
    unsafe {
        let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut info: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(program.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP, std::ptr::null(), std::ptr::null(), &startup, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(info.hThread);
        CloseHandle(info.hProcess);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn arguments_are_quoted_for_windows() {
        assert_eq!(quote("--daemon"), r#""--daemon""#);
        assert_eq!(quote(r"\\.\pipe\beacon mux"), r#""\\.\pipe\beacon mux""#);
        assert_eq!(quote(r"C:\dir\"), r#""C:\dir\\""#, "a trailing backslash must not escape the quote");
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
    }
}
