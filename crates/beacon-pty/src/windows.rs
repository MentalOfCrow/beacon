//! ConPTY backend.
//!
//! Uses the inbox `CreatePseudoConsole` for now. Shipping builds will load
//! the bundled `conpty.dll` + `OpenConsole.exe` pair instead (same API).

use crate::SpawnOptions;
use std::{
    ffi::{OsStr, c_void},
    fs::File,
    io, mem,
    os::windows::{ffi::OsStrExt, io::FromRawHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole},
        Pipes::CreatePipe,
        Threading::{
            CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
            EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
            InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
            STARTUPINFOEXW,
            TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

struct Handle(HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct Hpc(HPCON);
unsafe impl Send for Hpc {}
unsafe impl Sync for Hpc {}

pub struct Pty {
    hpc: Option<Hpc>,
    process: Handle,
    reader: Option<File>,
    writer: Option<File>,
}

fn pipe() -> io::Result<(Handle, Handle)> {
    let (mut r, mut w): (HANDLE, HANDLE) = (ptr::null_mut(), ptr::null_mut());
    if unsafe { CreatePipe(&mut r, &mut w, ptr::null(), 0) } == 0 {
        return Err(last_err());
    }
    Ok((Handle(r), Handle(w)))
}

/// Build a UTF-16 environment block: ours plus `extra` (extra wins).
fn env_block(extra: &[(String, String)]) -> Vec<u16> {
    let mut vars: Vec<(std::ffi::OsString, std::ffi::OsString)> = std::env::vars_os()
        .filter(|(k, _)| !extra.iter().any(|(ek, _)| k.eq_ignore_ascii_case(ek)))
        .collect();
    vars.extend(extra.iter().map(|(k, v)| (k.into(), v.into())));
    let mut block = Vec::new();
    for (k, v) in vars {
        block.extend(k.encode_wide());
        block.push(b'=' as u16);
        block.extend(v.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

impl Pty {
    pub fn spawn(opts: &SpawnOptions) -> io::Result<Self> {
        // in_*: we write, the console reads. out_*: the console writes, we read.
        let (in_read, in_write) = pipe()?;
        let (out_read, out_write) = pipe()?;

        let size = COORD { X: opts.cols as i16, Y: opts.rows as i16 };
        let mut hpc: HPCON = 0;
        let hr = unsafe { CreatePseudoConsole(size, in_read.0, out_write.0, 0, &mut hpc) };
        if hr != 0 {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let hpc = Hpc(hpc);
        // The console holds its own duplicates of these ends now.
        drop(in_read);
        drop(out_write);

        // Attribute list carrying the pseudo-console handle.
        let mut attr_size = 0usize;
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut attr_size) };
        let mut attr_buf = vec![0u8; attr_size];
        let attr_list = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if unsafe { InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) } == 0 {
            let e = last_err();
            unsafe { ClosePseudoConsole(hpc.0) };
            return Err(e);
        }
        let ok = unsafe {
            UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                hpc.0 as *const c_void,
                mem::size_of::<HPCON>(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if ok == 0 {
            let e = last_err();
            unsafe {
                DeleteProcThreadAttributeList(attr_list);
                ClosePseudoConsole(hpc.0);
            }
            return Err(e);
        }

        let mut si: STARTUPINFOEXW = unsafe { mem::zeroed() };
        si.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = attr_list;
        // If our own standard handles are redirected (service, test runner,
        // GUI launched from a pipe), the child would inherit them and bypass
        // the pseudo-console. Null handles force it onto the console.
        si.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;

        let mut cmd = wide(OsStr::new(&opts.command_line));
        let cwd = opts.cwd.as_ref().map(|p| wide(p.as_os_str()));
        let env = env_block(&opts.env);
        let mut pi: PROCESS_INFORMATION = unsafe { mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                ptr::null(),
                cmd.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env.as_ptr() as *const c_void,
                cwd.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                &si.StartupInfo,
                &mut pi,
            )
        };
        let spawn_err = if ok == 0 { Some(last_err()) } else { None };
        unsafe { DeleteProcThreadAttributeList(attr_list) };
        if let Some(e) = spawn_err {
            unsafe { ClosePseudoConsole(hpc.0) };
            return Err(e);
        }
        unsafe { CloseHandle(pi.hThread) };

        let reader = unsafe { File::from_raw_handle(out_read.0 as _) };
        let writer = unsafe { File::from_raw_handle(in_write.0 as _) };
        mem::forget(out_read);
        mem::forget(in_write);

        Ok(Pty { hpc: Some(hpc), process: Handle(pi.hProcess), reader: Some(reader), writer: Some(writer) })
    }

    pub fn take_reader(&mut self) -> Option<Box<dyn io::Read + Send>> {
        self.reader.take().map(|f| Box::new(f) as _)
    }

    pub fn take_writer(&mut self) -> Option<Box<dyn io::Write + Send>> {
        self.writer.take().map(|f| Box::new(f) as _)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let Some(hpc) = &self.hpc else {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "pty closed"));
        };
        let hr = unsafe { ResizePseudoConsole(hpc.0, COORD { X: cols as i16, Y: rows as i16 }) };
        if hr != 0 { Err(io::Error::from_raw_os_error(hr)) } else { Ok(()) }
    }

    fn exit_code(&self) -> io::Result<u32> {
        let mut code = 0u32;
        if unsafe { GetExitCodeProcess(self.process.0, &mut code) } == 0 {
            return Err(last_err());
        }
        Ok(code)
    }

    pub fn wait(&self) -> io::Result<u32> {
        if unsafe { WaitForSingleObject(self.process.0, INFINITE) } != WAIT_OBJECT_0 {
            return Err(last_err());
        }
        self.exit_code()
    }

    pub fn try_wait(&self) -> io::Result<Option<u32>> {
        match unsafe { WaitForSingleObject(self.process.0, 0) } {
            WAIT_OBJECT_0 => self.exit_code().map(Some),
            WAIT_TIMEOUT => Ok(None),
            _ => Err(last_err()),
        }
    }

    pub fn kill(&self) -> io::Result<()> {
        if unsafe { TerminateProcess(self.process.0, 1) } == 0 { Err(last_err()) } else { Ok(()) }
    }

    pub fn close(&mut self) {
        if let Some(hpc) = self.hpc.take() {
            // Older Windows blocks here until the output pipe is drained, so
            // the reader must keep reading on its own thread.
            unsafe { ClosePseudoConsole(hpc.0) };
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.close();
    }
}
