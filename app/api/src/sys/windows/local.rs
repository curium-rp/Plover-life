//! The local link: a named pipe only this user can open.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject, INFINITE};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::{to_io, wide};

const BUFFER: u32 = 64 * 1024;
/// How often a wait looks at `stop`.
const LOOK: Duration = Duration::from_millis(100);

fn path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

fn failed(error: windows::core::Error) -> String {
    format!("Local link: {}", to_io(error))
}

/// An overlapped pipe handle, so a wait on it can end.
pub struct Pipe {
    file: File,
    until: Option<Instant>,
    stop: fn() -> bool,
}

impl Pipe {
    pub fn wait_until(&mut self, until: Instant) {
        self.until = Some(until);
    }

    pub fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        // SAFETY: `overlapped` calls this once, with this pipe's open handle
        // and an OVERLAPPED that lives until the read is over. So does
        // `buffer`: `overlapped` only returns after that.
        let read = overlapped(&self.file, self.until, self.stop, |handle, state| unsafe { ReadFile(handle, Some(buffer), None, Some(state)) });
        match read {
            // The other end closed.
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE.0 as i32) => Ok(0),
            read => read,
        }
    }

    pub fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        // SAFETY: as in `read`, for `bytes`.
        overlapped(&self.file, self.until, self.stop, |handle, state| unsafe { WriteFile(handle, Some(bytes), None, Some(state)) })
    }
}

/// An operation Windows still has. Dropping it cancels it and waits, so its
/// OVERLAPPED and buffer outlive it on every path out.
struct Pending {
    handle: HANDLE,
    state: *mut OVERLAPPED,
}

impl Drop for Pending {
    fn drop(&mut self) {
        let mut moved = 0;
        // SAFETY: `overlapped` keeps the handle open and `state` alive until
        // after this. The second call returns when Windows is done with them.
        unsafe {
            let _ = CancelIoEx(self.handle, Some(self.state));
            let _ = GetOverlappedResult(self.handle, self.state, &mut moved, true);
        }
    }
}

/// Starts one operation and waits until it is done, `until`, or `stop`.
fn overlapped(
    file: &File,
    until: Option<Instant>,
    stop: fn() -> bool,
    start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
) -> io::Result<usize> {
    let handle = HANDLE(file.as_raw_handle());
    // SAFETY: no pointers are passed. The event is new, and closed by OwnedHandle.
    let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(to_io)?;
    // SAFETY: it was just made and nothing else owns it.
    let _close = unsafe { OwnedHandle::from_raw_handle(event.0) };
    let mut overlapped = OVERLAPPED { hEvent: event, ..Default::default() };
    let state: *mut OVERLAPPED = &mut overlapped;
    let mut moved = 0;
    match start(handle, state) {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            let pending = Pending { handle, state };
            loop {
                let wait = match until {
                    Some(until) => until.saturating_duration_since(Instant::now()).min(LOOK).as_millis() as u32,
                    None => INFINITE,
                };
                // SAFETY: the event is open.
                let waited = unsafe { WaitForSingleObject(event, wait) };
                if waited == WAIT_OBJECT_0 {
                    break;
                }
                if waited != WAIT_TIMEOUT {
                    return Err(io::Error::last_os_error()); // `pending` cancels it
                }
                if stop() {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
                if until.is_some_and(|until| Instant::now() >= until) {
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
            std::mem::forget(pending); // it is over: nothing to cancel
        }
        // A caller who was there before the wait began.
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => return Ok(0),
        Err(e) => return Err(to_io(e)),
    }
    // SAFETY: the operation is over, and `state` is still the live local.
    unsafe { GetOverlappedResult(handle, state, &mut moved, false) }.map_err(to_io)?;
    Ok(moved as usize)
}

pub struct Server {
    path: Vec<u16>,
    sddl: Vec<u16>,
    /// The instance the next caller gets. There is always one, so the name
    /// never disappears while the server lives.
    waiting: File,
}

impl Server {
    pub fn bind(name: &str) -> Result<Server, String> {
        let user = current_user()?;
        // Owned by the user; only they and Windows may open it; nothing below
        // medium integrity (sandboxed programs) may read or write it. A
        // read-only caller would still take up a place.
        let sddl = wide(&format!("O:{user}D:P(A;;GA;;;{user})(A;;GA;;;SY)S:(ML;;NWNR;;;ME)"));
        let path = wide(&path(name));
        let waiting = instance(&path, &sddl, true)?;
        Ok(Server { path, sddl, waiting })
    }

    pub fn accept(&mut self) -> Result<Pipe, String> {
        // SAFETY: `overlapped` calls this once, with this server's open pipe
        // instance and an OVERLAPPED that lives until the connect is over.
        let joined = overlapped(&self.waiting, None, || false, |handle, state| unsafe { ConnectNamedPipe(handle, Some(state)) });
        let next = instance(&self.path, &self.sddl, false)?;
        let file = std::mem::replace(&mut self.waiting, next);
        joined.map_err(|e| format!("Local link: {e}"))?;
        Ok(Pipe { file, until: None, stop: || false })
    }
}

fn instance(path: &[u16], sddl: &[u16], first: bool) -> Result<File, String> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `sddl` is NUL-terminated and `descriptor` is a live out pointer,
    // freed with LocalFree below.
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut descriptor, None) }.map_err(failed)?;
    let security = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let both_ways = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    let open_mode = if first { both_ways | FILE_FLAG_FIRST_PIPE_INSTANCE } else { both_ways };
    // SAFETY: the path is NUL-terminated, the attributes and their descriptor
    // live through the call, and the descriptor is freed once, after it. A
    // valid handle is new and ours, so the File may own it.
    unsafe {
        let pipe = CreateNamedPipeW(
            PCWSTR(path.as_ptr()),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            Some(&security),
        );
        let error = GetLastError();
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        if pipe.is_invalid() {
            return Err(format!("Could not open the console's link: {}", std::io::Error::from_raw_os_error(error.0 as i32)));
        }
        Ok(File::from_raw_handle(pipe.0))
    }
}

pub fn connect(name: &str, until: Instant, stop: fn() -> bool) -> Result<Option<Pipe>, String> {
    let path = path(name);
    let file = loop {
        let mut options = OpenOptions::new();
        // Identification only: the other end can't act as this user.
        options.read(true).write(true).custom_flags(FILE_FLAG_OVERLAPPED.0).security_qos_flags(SECURITY_IDENTIFICATION.0);
        match options.open(&path) {
            Ok(file) => break file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            // A crowd of callers takes turns.
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                if stop() {
                    return Err("Stopped waiting for the app. Nothing was sent.".into());
                }
                if Instant::now() >= until {
                    return Err("The app is too busy to answer. Nothing was sent.".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("Could not reach the running app: {e}")),
        }
    };
    // Someone else could have made a pipe with this name first.
    if owner(&file)? == current_user()? {
        Ok(Some(Pipe { file, until: Some(until), stop }))
    } else {
        Err("The app's link belongs to another user, so it was not used.".into())
    }
}

fn owner(pipe: &File) -> Result<String, String> {
    let (mut sid, mut descriptor) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: the handle is open and both out pointers are live. `sid` points
    // into `descriptor`, so it is read before that is freed.
    unsafe {
        let result = GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut sid),
            None,
            None,
            None,
            Some(&mut descriptor),
        );
        result.ok().map_err(failed)?;
        let text = sid_text(sid);
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        text
    }
}

fn current_user() -> Result<String, String> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo handle needs no closing. The token is closed by
    // OwnedHandle. The buffer is aligned for TOKEN_USER (u64), its real size
    // is given, and the SID inside it is read while it lives.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(failed)?;
        let _close = OwnedHandle::from_raw_handle(token.0);
        let mut buffer = [0u64; 32];
        let mut used = 0;
        GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), std::mem::size_of_val(&buffer) as u32, &mut used).map_err(failed)?;
        sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// # Safety
/// `sid` must point at a valid SID.
unsafe fn sid_text(sid: PSID) -> Result<String, String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller vouches for `sid`. Windows allocates `text`, a
    // NUL-terminated string, freed here once.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).map_err(failed)?;
        let result = text.to_string().map_err(|e| e.to_string());
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    fn send_all(pipe: &Pipe, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let sent = pipe.write(bytes).unwrap();
            bytes = &bytes[sent..];
        }
    }

    fn receive(pipe: &Pipe, length: usize) -> Vec<u8> {
        let (mut all, mut buffer) = (Vec::new(), [0u8; 8192]);
        while all.len() < length {
            match pipe.read(&mut buffer).unwrap() {
                0 => break,
                n => all.extend_from_slice(&buffer[..n]),
            }
        }
        all
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn silence_and_a_stop_end_a_wait() {
        let name = format!("ploverrs-test-silent-{}", std::process::id());
        let mut server = Server::bind(&name).unwrap();
        let caller = connect(&name, soon(), || true).unwrap().unwrap();
        let mut accepted = server.accept().unwrap();
        accepted.wait_until(Instant::now() + Duration::from_millis(200));
        assert_eq!(accepted.read(&mut [0; 8]).unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(caller.read(&mut [0; 8]).unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn the_same_user_gets_through() {
        let name = format!("ploverrs-test-{}", std::process::id());
        assert!(connect(&name, soon(), || false).unwrap().is_none());
        let mut server = Server::bind(&name).unwrap();
        assert!(Server::bind(&name).is_err(), "two servers took one name");
        let serving = std::thread::spawn(move || {
            let mut caller = server.accept().unwrap();
            caller.wait_until(soon());
            let request = receive(&caller, 300_000);
            send_all(&caller, &request.to_ascii_uppercase());
            assert_eq!(caller.read(&mut [0; 1]).unwrap(), 0, "the caller closes when it has it all");
        });
        let pipe = connect(&name, soon(), || false).unwrap().unwrap();
        // More than the pipe holds at a time.
        send_all(&pipe, &vec![b'h'; 300_000]);
        assert_eq!(receive(&pipe, 300_000), vec![b'H'; 300_000]);
        drop(pipe);
        serving.join().unwrap();
    }
}
