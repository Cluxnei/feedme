use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::future::poll_fn;
use std::io::{Error, ErrorKind, Result};
use std::net::TcpStream;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::task::Poll;
use std::time::Duration;

use rusqlite::ffi;
use tokio::signal::windows::{
    CtrlBreak, CtrlC, CtrlClose, CtrlLogoff, CtrlShutdown, ctrl_break, ctrl_c, ctrl_close,
    ctrl_logoff, ctrl_shutdown,
};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    STATUS_CONTROL_C_EXIT, SetLastError,
};
use windows_sys::Win32::Networking::WinSock::{
    POLLRDNORM, POLLWRNORM, SOCKET, SOCKET_ERROR, WSAGetLastError, WSAPOLLFD, WSAPoll,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, OPEN_ALWAYS,
};
use windows_sys::Win32::System::Console::{
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleMode,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, GetCurrentProcess, OpenProcessToken, OpenThread, ResumeThread,
    THREAD_SUSPEND_RESUME,
};
use windows_sys::core::{BOOL, PCWSTR};

fn check(result: BOOL) -> Result<()> {
    if result == 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

/// Takes a new handle from a function that returns null or `INVALID_HANDLE_VALUE` when it fails.
fn owned(handle: HANDLE) -> Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(Error::last_os_error());
    }
    // SAFETY: it is open, and nobody else has it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn wide(text: &OsStr) -> Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.encode_wide().collect();
    if wide.contains(&0) {
        return Err(Error::new(ErrorKind::InvalidInput, "a path with a NUL"));
    }
    wide.push(0);
    Ok(wide)
}

/// The security identifier of the user that this process runs as, like S-1-5-21-….
fn user() -> Result<String> {
    // SAFETY: each call gets valid pointers. The buffer is large enough for a TOKEN_USER and the
    // longest SID, and aligned for it; the string is read up to its NUL, and freed once.
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = owned(token)?;
        let mut buffer = [0u64; 32];
        let size = size_of_val(&buffer) as u32;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut 0,
        ))?;
        let sid = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut text = null_mut();
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let length = (0..).take_while(|&at| *text.add(at) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// What to create a file or a directory with, for it to be this user's alone: access for them, and
/// nothing inherited (`P`). In a directory, what is created gets the same (`OICI`).
fn only_for_us(directory: bool) -> Result<SECURITY_ATTRIBUTES> {
    // Addresses of descriptors that are never freed.
    static FILE: OnceLock<usize> = OnceLock::new();
    static DIRECTORY: OnceLock<usize> = OnceLock::new();
    let (known, inherit) = if directory {
        (&DIRECTORY, "OICI")
    } else {
        (&FILE, "")
    };
    let descriptor = match known.get() {
        Some(descriptor) => *descriptor,
        None => {
            let text = wide(format!("D:P(A;{inherit};FA;;;{})", user()?).as_ref())?;
            let mut made = null_mut();
            // SAFETY: the text ends in a NUL, and `made` is where the descriptor's address goes.
            check(unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    text.as_ptr(),
                    SDDL_REVISION_1,
                    &mut made,
                    null_mut(),
                )
            })?;
            *known.get_or_init(|| made as usize)
        }
    };
    Ok(SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor as *mut c_void,
        bInheritHandle: 0,
    })
}

/// Opens a file to write, and creates it if missing, for its owner alone. With `new`, it must be
/// missing.
pub fn private_file(path: &Path, new: bool) -> Result<File> {
    let path = wide(path.as_os_str())?;
    let attributes = only_for_us(false)?;
    // SAFETY: the path ends in a NUL, and the attributes outlive the call.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &attributes,
            if new { CREATE_NEW } else { OPEN_ALWAYS },
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    Ok(owned(handle)?.into())
}

/// Creates a directory, and those above it, for their owner alone. Those that exist stay as they are.
pub fn private_directory(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        private_directory(parent)?;
    }
    let name = wide(path.as_os_str())?;
    let attributes = only_for_us(true)?;
    // SAFETY: the path ends in a NUL, and the attributes outlive the call.
    match check(unsafe { CreateDirectoryW(name.as_ptr(), &attributes) }) {
        // Somebody else made it meanwhile.
        Err(error)
            if error.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) && path.is_dir() =>
        {
            Ok(())
        }
        result => result,
    }
}

/// The bytes that can still be written to the disk that this is on.
pub fn free_space(path: &Path) -> Result<u64> {
    let name = wide(path.as_os_str())?;
    let mut free = 0u64;
    // SAFETY: the path ends in a NUL, and what it is written to outlives the call. The rest is not asked for.
    check(unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &mut free, null_mut(), null_mut()) })?;
    Ok(free)
}

/// Nothing to do: NTFS journals a rename.
pub fn sync_directory(_path: &Path) -> Result<()> {
    Ok(())
}

/// Whether a name from elsewhere means a file of that name here: not a hidden stream of another, not a
/// device, and not a name that Windows would cut. It may not have a separator of paths.
pub fn is_file_name(name: &str) -> bool {
    if name.contains(['<', '>', ':', '"', '|', '?', '*']) || name.ends_with(['.', ' ']) {
        return false;
    }
    // A device is one whatever follows the first dot.
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    match stem.as_bytes() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" => false,
        [b'C', b'O', b'M', digit] | [b'L', b'P', b'T', digit] => !digit.is_ascii_digit(),
        _ => true,
    }
}

/// Makes every file that SQLite creates its owner's alone. The ones beside a database (-wal, -shm)
/// have the same content, and on Windows would get the permissions of the directory instead.
pub fn private_sqlite_files() -> Result<()> {
    unsafe extern "system" fn create(
        path: PCWSTR,
        access: u32,
        share: u32,
        given: *const SECURITY_ATTRIBUTES,
        disposition: u32,
        flags: u32,
        template: HANDLE,
    ) -> HANDLE {
        let ours = match only_for_us(false) {
            Ok(ours) => ours,
            Err(error) => {
                // SAFETY: always safe. It is where SQLite looks for what went wrong.
                unsafe { SetLastError(error.raw_os_error().unwrap_or(0) as u32) };
                return INVALID_HANDLE_VALUE;
            }
        };
        let attributes = if given.is_null() { &ours } else { given };
        // SAFETY: the caller's own arguments, and attributes that outlive the call.
        unsafe {
            CreateFileW(
                path,
                access,
                share,
                attributes,
                disposition,
                flags,
                template,
            )
        }
    }

    static DONE: OnceLock<bool> = OnceLock::new();
    let done = *DONE.get_or_init(|| {
        // SAFETY: SQLite's own way to replace a system call, by a function with its signature
        // (`aSyscall` in its os_win.c). The default VFS is there for as long as the process.
        unsafe {
            let vfs = ffi::sqlite3_vfs_find(null());
            let Some(replace) = vfs.as_ref().and_then(|vfs| vfs.xSetSystemCall) else {
                return false;
            };
            let create =
                std::mem::transmute::<*const (), ffi::sqlite3_syscall_ptr>(create as *const ());
            replace(vfs, c"CreateFileW".as_ptr(), create) == ffi::SQLITE_OK
        }
    });
    if done {
        return Ok(());
    }
    Err(Error::other("cannot make SQLite's files private"))
}

/// Where programs keep their configuration, by the environment. Not the roaming one (`APPDATA`),
/// which a domain copies to other machines.
pub fn config_directory(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    variable("LOCALAPPDATA").map(PathBuf::from)
}

/// Older consoles print colours as codes unless asked not to.
pub fn prepare_terminal() {
    for stream in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: these take any handle, and fail on one that is not a console.
        unsafe {
            let (console, mut mode) = (GetStdHandle(stream), 0);
            if GetConsoleMode(console, &mut mode) != 0 {
                SetConsoleMode(console, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

/// The program that a shell would run by this name. Windows itself only looks for an .exe, and what
/// npm installs, agents among it, is a .cmd.
pub fn program(name: &str) -> PathBuf {
    let path = Path::new(name);
    if path.extension().is_some() {
        return path.into();
    }
    let directories = if path.components().count() > 1 {
        vec![PathBuf::new()]
    } else {
        let variable = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&variable).collect()
    };
    let files = directories.iter().flat_map(|directory| {
        ["exe", "cmd", "bat"].map(|extension| directory.join(path).with_extension(extension))
    });
    files
        .into_iter()
        .find(|file| file.is_file())
        .unwrap_or_else(|| path.into())
}

/// What asks a console's processes to end. The numbers are those of the closest Unix signals, so
/// that the exit codes are the same everywhere.
#[derive(Clone, Copy)]
pub enum Stop {
    /// Ctrl+C
    Interrupt = 2,
    /// Ctrl+Break
    Break = 3,
    /// The window was closed
    Close = 1,
    /// The session or the machine is ending
    End = 15,
}

impl Stop {
    pub fn exit_code(self) -> u8 {
        128 + self as u8
    }

    /// From asking a command to stop to making it. Windows itself ends us 5 seconds after a window
    /// is closed, and the claim has to be released by then.
    pub fn grace(self) -> Duration {
        match self {
            Self::Interrupt | Self::Break => GRACE,
            Self::Close | Self::End => Duration::from_secs(2),
        }
    }
}

pub const GRACE: Duration = Duration::from_secs(10);

/// The console's events that ask this process to end, which from here on do not end it.
pub struct Stops {
    interrupt: CtrlC,
    r#break: CtrlBreak,
    close: CtrlClose,
    logoff: CtrlLogoff,
    shutdown: CtrlShutdown,
}

impl Stops {
    /// Within a Tokio runtime.
    pub fn listen() -> Result<Self> {
        Ok(Self {
            interrupt: ctrl_c()?,
            r#break: ctrl_break()?,
            close: ctrl_close()?,
            logoff: ctrl_logoff()?,
            shutdown: ctrl_shutdown()?,
        })
    }

    pub async fn next(&mut self) -> Stop {
        poll_fn(|cx| {
            let stop = if self.close.poll_recv(cx).is_ready() {
                Stop::Close
            } else if self.logoff.poll_recv(cx).is_ready() || self.shutdown.poll_recv(cx).is_ready()
            {
                Stop::End
            } else if self.interrupt.poll_recv(cx).is_ready() {
                Stop::Interrupt
            } else if self.r#break.poll_recv(cx).is_ready() {
                Stop::Break
            } else {
                return Poll::Pending;
            };
            Poll::Ready(stop)
        })
        .await
    }
}

/// A command and what it started: a job object, which Windows ends when we end, however that is.
pub struct Group(OwnedHandle);

impl Group {
    pub fn spawn(command: &mut Command) -> Result<(Child, Self)> {
        // SAFETY: both arguments may be null.
        let group = Self(owned(unsafe { CreateJobObjectW(null(), null()) })?);
        group.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
        // Suspended, so that it starts nothing before it is in the job.
        let mut child = command.creation_flags(CREATE_SUSPENDED).spawn()?;
        // SAFETY: both handles are open.
        let joined = check(unsafe {
            AssignProcessToJobObject(group.0.as_raw_handle(), child.as_raw_handle())
        });
        if let Err(error) = joined.and_then(|()| resume(child.id())) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, group))
    }

    fn limit(&self, flags: u32) -> Result<()> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = flags;
        // SAFETY: the structure is the one that this class of information takes.
        check(unsafe {
            SetInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        })
    }

    /// The console told every process in it, the command's too.
    pub fn pass_on(&self, _: Stop) {}

    /// There is no way to ask one process in a console to end and not the others, so this makes it.
    pub fn stop(&self) {
        self.kill();
    }

    pub fn kill(&self) {
        // SAFETY: the job is open. It may have nothing in it any more.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }

    /// What the command leaves behind when it is stopped would go on without the claim.
    pub fn end_the_rest(&self) {
        self.kill();
    }

    /// The command ended by itself: what it left running goes on.
    pub fn let_go(&self) {
        let _ = self.limit(0);
    }
}

/// Starts a process that was created suspended. The standard library keeps its thread's handle to
/// itself, so this looks for the thread.
fn resume(process: u32) -> Result<()> {
    // SAFETY: the snapshot and the thread are open while they are used, and the entry says its size.
    unsafe {
        let snapshot = owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))?;
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut resumed = false;
        let mut more = Thread32First(snapshot.as_raw_handle(), &mut entry);
        while more != 0 {
            if entry.th32OwnerProcessID == process {
                let thread = owned(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID))?;
                if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                    return Err(Error::from_raw_os_error(GetLastError() as i32));
                }
                resumed = true;
            }
            more = Thread32Next(snapshot.as_raw_handle(), &mut entry);
        }
        if resumed {
            Ok(())
        } else {
            Err(Error::other("the command has no thread to start"))
        }
    }
}

/// How long to wait, after a command ended, for the reason to reach us too: a console tells its
/// processes one after the other, and the command may be the first. It would look like it ended by
/// itself: its card could be finished, and what it started would be left running.
pub const TOLD_LATER: Option<Duration> = Some(Duration::from_millis(500));

/// Windows has exit codes of 32 bits, and ours have 8. Cutting them could make a failure a 0.
pub fn exit_code(status: ExitStatus) -> u8 {
    match status.code() {
        Some(STATUS_CONTROL_C_EXIT) => Stop::Interrupt.exit_code(),
        code => code.and_then(|code| code.try_into().ok()).unwrap_or(255),
    }
}

/// Programs here listen on an address and a port instead.
pub fn connect_to_socket(_path: &Path, _silence: Duration) -> Result<Box<dyn super::Connection>> {
    Err(Error::new(
        ErrorKind::Unsupported,
        "there are no such sockets on Windows: use HOST:PORT",
    ))
}

/// Waits until a connection may go on that way, or it ended, or `limit` is over. It may also end before.
pub fn wait_for(stream: &TcpStream, way: super::Way, limit: Option<Duration>) -> Result<()> {
    let mut asked = WSAPOLLFD {
        fd: stream.as_raw_socket() as SOCKET,
        events: match way {
            super::Way::In => POLLRDNORM,
            super::Way::Out => POLLWRNORM,
        },
        revents: 0,
    };
    // In whole milliseconds, rounded up: with none it would not wait at all.
    let limit = limit.map_or(-1, |limit| {
        i32::try_from(limit.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX)
    });
    // SAFETY: one entry, which outlives the call, of a socket that `stream` keeps open.
    if unsafe { WSAPoll(&mut asked, 1, limit) } == SOCKET_ERROR {
        // SAFETY: it only reads the error of this thread.
        return Err(Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_file_name;

    #[test]
    fn a_name_of_a_stream_or_a_device_is_not_of_a_file() {
        for name in [
            "login.png",
            "Tela é.png",
            "console.log",
            "com10",
            "null",
            "a.nul",
        ] {
            assert!(is_file_name(name), "{name}");
        }
        for name in [
            "a:b",
            "a?.txt",
            "a*",
            "<a>",
            "a|b",
            "a\"b",
            "a.",
            "a ",
            "NUL",
            "nul.txt",
            "Con",
            "aux.tar.gz",
            "COM0",
            "lpt9.log",
            "PRN .txt",
        ] {
            assert!(!is_file_name(name), "{name}");
        }
    }
}
