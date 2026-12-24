use std::fs::{DirBuilder, File, OpenOptions};
use std::future::poll_fn;
use std::io::{IsTerminal, Result};
use std::net::TcpStream;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::task::Poll;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, Signal as Unix, kill_process, kill_process_group};
use tokio::signal::unix::{Signal, SignalKind, signal};

/// Opens a file to write at its end, and creates it if missing, for its owner alone. With `new`, it
/// must be missing.
pub fn private_file(path: &Path, new: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options.append(true).create(true).create_new(new);
    options.mode(0o600).open(path)
}

/// Creates a directory, and those above it, for their owner alone. Those that exist stay as they are.
pub fn private_directory(path: &Path) -> Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// The bytes that can still be written to the disk that this is on.
pub fn free_space(path: &Path) -> Result<u64> {
    let disk = rustix::fs::statvfs(path)?;
    Ok(disk.f_bavail.saturating_mul(disk.f_frsize))
}

/// Puts on the disk what was created or renamed in a directory, so that it outlasts a power cut.
pub fn sync_directory(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()
}

/// Whether a name from elsewhere means a file of that name here. It may not have a separator of paths.
pub fn is_file_name(_name: &str) -> bool {
    true
}

/// SQLite gives the files it puts beside a database (-wal, -shm) the database's own permissions.
pub fn private_sqlite_files() -> Result<()> {
    Ok(())
}

/// Where programs keep their configuration, by the environment.
pub fn config_directory(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match variable("XDG_CONFIG_HOME") {
        Some(config) => Some(config.into()),
        None => variable("HOME").map(|home| PathBuf::from(home).join(".config")),
    }
}

/// Terminals understand colours by themselves.
pub fn prepare_terminal() {}

/// The program that a shell would run by this name.
pub fn program(name: &str) -> PathBuf {
    name.into()
}

/// A signal that asks a process to end.
#[derive(Clone, Copy)]
pub struct Stop(i32);

impl Stop {
    pub fn exit_code(self) -> u8 {
        128 + self.0 as u8
    }

    /// From asking a command to stop to making it.
    pub fn grace(self) -> Duration {
        GRACE
    }
}

pub const GRACE: Duration = Duration::from_secs(10);

/// The signals that ask this process to end, which from here on do not end it.
pub struct Stops(Vec<(i32, Signal)>);

impl Stops {
    /// Within a Tokio runtime.
    pub fn listen() -> Result<Self> {
        let ignored = ignored_signals();
        let mut signals = Vec::new();
        for (kind, number) in [
            (SignalKind::hangup(), 1),
            (SignalKind::interrupt(), 2),
            (SignalKind::quit(), 3),
            (SignalKind::terminate(), 15),
        ] {
            if ignored & (1 << (number - 1)) == 0 {
                signals.push((number, signal(kind)?));
            }
        }
        Ok(Self(signals))
    }

    pub async fn next(&mut self) -> Stop {
        poll_fn(|cx| {
            for (number, signal) in &mut self.0 {
                if let Poll::Ready(Some(())) = signal.poll_recv(cx) {
                    return Poll::Ready(Stop(*number));
                }
            }
            Poll::Pending
        })
        .await
    }
}

/// The signals that this process was started to ignore, as `nohup` does: they stay ignored. A bit
/// each, from 1. None where there is no /proc to ask.
fn ignored_signals() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mask = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    mask.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or(0)
}

/// A command and what it started.
pub struct Group {
    pid: Option<Pid>,
    own: bool,
}

impl Group {
    pub fn spawn(command: &mut Command) -> Result<(Child, Self)> {
        // So that a signal reaches all that the command started. At a terminal it stays in our
        // group, or it could not read from it, and the terminal's own signals reach it anyway.
        let own = !std::io::stdin().is_terminal();
        if own {
            command.process_group(0);
        }
        let child = command.spawn()?;
        let pid = Pid::from_raw(child.id() as i32);
        Ok((child, Self { pid, own }))
    }

    fn signal(&self, signal: Unix) {
        if let Some(pid) = self.pid {
            // It may have just ended.
            let _ = if self.own {
                kill_process_group(pid, signal)
            } else {
                kill_process(pid, signal)
            };
        }
    }

    /// Asks it to stop, as we were asked.
    pub fn pass_on(&self, stop: Stop) {
        self.signal(match stop.0 {
            // Typed at the terminal, so the command has it already.
            2 | 3 if !self.own => return,
            1 => Unix::HUP,
            2 => Unix::INT,
            3 => Unix::QUIT,
            _ => Unix::TERM,
        });
    }

    /// Asks it to stop.
    pub fn stop(&self) {
        self.signal(Unix::TERM);
    }

    pub fn kill(&self) {
        self.signal(Unix::KILL);
    }

    /// What the command leaves behind when it is stopped would go on without the claim. A shell's
    /// background jobs, for one, ignore the interruption that ends the shell.
    pub fn end_the_rest(&self) {
        if self.own {
            self.signal(Unix::TERM);
        }
    }

    /// The command ended by itself: what it left running goes on.
    pub fn let_go(&self) {}
}

/// How long to wait, after a command ended, for the reason to reach us too. Not needed: a signal is
/// ours to pass on, or the terminal's, which sends it to both at once.
pub const TOLD_LATER: Option<Duration> = None;

/// The exit code that a shell would give for it.
pub fn exit_code(status: ExitStatus) -> u8 {
    match (status.code(), status.signal()) {
        (Some(code), _) => code as u8,
        (None, signal) => 128 + signal.unwrap_or(0) as u8,
    }
}

/// Connects to a program that listens on a socket in the file system. It waits no longer than `silence` for
/// anything after that.
pub fn connect_to_socket(path: &Path, silence: Duration) -> Result<Box<dyn super::Connection>> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(silence))?;
    stream.set_write_timeout(Some(silence))?;
    Ok(Box::new(stream))
}

/// Waits until a connection may go on that way, or it ended, or `limit` is over. It may also end before.
pub fn wait_for(stream: &TcpStream, way: super::Way, limit: Option<Duration>) -> Result<()> {
    let events = match way {
        super::Way::In => PollFlags::IN,
        super::Way::Out => PollFlags::OUT,
    };
    // One that is too long for the system is as good as none.
    let limit = limit.and_then(|limit| Timespec::try_from(limit).ok());
    poll(&mut [PollFd::new(stream, events)], limit.as_ref())?;
    Ok(())
}
