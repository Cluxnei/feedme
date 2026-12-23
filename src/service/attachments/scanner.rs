//! Asking an antivirus, `clamd`, about the bytes of a file. Off unless the instance says where one is.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::os;
use crate::time::Timestamp;

/// To be connected, and for each piece after that. A large archive takes it a while.
const CONNECT: Duration = Duration::from_secs(5);
const SILENCE: Duration = Duration::from_secs(120);
const PIECE: usize = 256 * 1024;
/// The longest answer that is read.
const ANSWER: u64 = 4096;

/// Where it listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Address {
    Tcp(String),
    Socket(PathBuf),
}

impl FromStr for Address {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let path = text.strip_prefix("unix:").unwrap_or(text);
        if path.starts_with('/') {
            return Ok(Self::Socket(path.into()));
        }
        let address = text.strip_prefix("tcp:").unwrap_or(text);
        let address = address.trim_start_matches("//");
        match address.rsplit_once(':') {
            Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok() => {
                Ok(Self::Tcp(address.to_owned()))
            }
            _ => Err("use HOST:PORT, or the path of a socket that starts with /".into()),
        }
    }
}

/// What to do with a new file while it does not answer. It is never to let it through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum WhenDown {
    /// Refuse it, and say to try again later
    Refuse,
    /// Attach it, and give its bytes to nobody until it was found clean
    Hold,
}

#[derive(Debug, Clone)]
pub struct ScannerConfig {
    pub address: Address,
    pub when_down: WhenDown,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Clean,
    /// What it calls it.
    Infected(String),
}

pub struct Scanner {
    config: ScannerConfig,
    /// Since when it does not answer.
    down: Mutex<Option<Timestamp>>,
    asked: Mutex<bool>,
}

impl Scanner {
    pub fn new(config: ScannerConfig) -> Self {
        Self {
            config,
            down: Mutex::default(),
            asked: Mutex::default(),
        }
    }

    pub fn when_down(&self) -> WhenDown {
        self.config.when_down
    }

    pub fn down_since(&self) -> Option<Timestamp> {
        *self.down.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn connect(&self) -> io::Result<Box<dyn os::Connection>> {
        let address = match &self.config.address {
            Address::Socket(path) => return os::connect_to_socket(path, SILENCE),
            Address::Tcp(address) => address,
        };
        let mut failed = io::Error::other("its address leads nowhere");
        for address in address.to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, CONNECT) {
                Ok(stream) => {
                    stream.set_read_timeout(Some(SILENCE))?;
                    stream.set_write_timeout(Some(SILENCE))?;
                    return Ok(Box::new(stream));
                }
                Err(error) => failed = error,
            }
        }
        Err(failed)
    }

    fn ask(&self, bytes: Option<&[u8]>) -> io::Result<String> {
        let mut stream = self.connect()?;
        let sent = match bytes {
            None => stream.write_all(b"zPING\0"),
            Some(bytes) => (|| {
                stream.write_all(b"zINSTREAM\0")?;
                for piece in bytes.chunks(PIECE) {
                    stream.write_all(&(piece.len() as u32).to_be_bytes())?;
                    stream.write_all(piece)?;
                }
                stream.write_all(&[0; 4])
            })(),
        };
        let mut answer = Vec::new();
        let read = stream.take(ANSWER).read_to_end(&mut answer);
        // It hangs up on a file over its limit, and says so first.
        if answer.is_empty() {
            sent?;
            read?;
        }
        let answer = String::from_utf8_lossy(&answer);
        Ok(answer.trim_matches(['\0', '\n', ' ']).to_owned())
    }

    /// Err if it did not say, which is noted for the instance's admins. Never inside a transaction.
    pub(super) fn scan(&self, bytes: &[u8]) -> io::Result<Verdict> {
        let verdict = self.ask(Some(bytes)).and_then(|answer| {
            if answer == "stream: OK" {
                return Ok(Verdict::Clean);
            }
            let found = answer.strip_prefix("stream: ");
            match found.and_then(|found| found.strip_suffix(" FOUND")) {
                Some(name) => Ok(Verdict::Infected(name.chars().take(200).collect())),
                None => Err(io::Error::other(format!("it answered {answer:?}"))),
            }
        });
        self.note(verdict.as_ref().err());
        verdict
    }

    /// Whether nobody knows if it answers, or it did not the last time.
    pub fn is_to_be_asked(&self) -> bool {
        !*self.asked.lock().unwrap_or_else(PoisonError::into_inner) || self.down_since().is_some()
    }

    /// Whether it answers, to say so from the start and not at the first file.
    pub fn check(&self) {
        let answer = self.ask(None).and_then(|answer| match answer.as_str() {
            "PONG" => Ok(()),
            _ => Err(io::Error::other("it is not clamd that answers")),
        });
        self.note(answer.as_ref().err());
    }

    fn note(&self, error: Option<&io::Error>) {
        *self.asked.lock().unwrap_or_else(PoisonError::into_inner) = true;
        let mut down = self.down.lock().unwrap_or_else(PoisonError::into_inner);
        match (error, *down) {
            (Some(error), None) => {
                let then = match self.config.when_down {
                    WhenDown::Refuse => "refused",
                    WhenDown::Hold => "held",
                };
                tracing::warn!("the antivirus does not answer: new files are {then}. {error}");
                *down = Some(Timestamp::now());
            }
            (None, Some(_)) => {
                tracing::info!("the antivirus answers again");
                *down = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (text, expected) in [
            ("clamav:3310", Some(Address::Tcp("clamav:3310".into()))),
            ("tcp://[::1]:3310", Some(Address::Tcp("[::1]:3310".into()))),
            (
                "/run/clamd.sock",
                Some(Address::Socket("/run/clamd.sock".into())),
            ),
            ("unix:/run/a", Some(Address::Socket("/run/a".into()))),
            ("clamav", None),
            (":3310", None),
            ("", None),
        ] {
            assert_eq!(text.parse().ok(), expected, "{text}");
        }
    }
}
