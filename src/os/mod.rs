//! What Unix and Windows do differently, behind the same functions: files that only their owner can
//! read, being told to stop, running a command that can be stopped with all it started, and waiting for a
//! connection.
//!
//! The only place in `src/` that asks which system it is on. Where Windows cannot keep a promise that
//! Unix does, docs/cli.md or docs/operations.md says so.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// A connection to a program on this machine or another, once it is open.
pub trait Connection: std::io::Read + std::io::Write + Send {}

impl<T: std::io::Read + std::io::Write + Send> Connection for T {}

/// Which way bytes go on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    In,
    Out,
}
