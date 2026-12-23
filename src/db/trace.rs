//! What SQLite tells of each statement that it runs. rusqlite's `trace_v2` does too, but there a statement is only
//! known by its text, read again whole for each row: that took a fifth of a request.

use std::ffi::{CStr, c_int, c_uint, c_void};
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};

use rusqlite::{Connection, ffi};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Told again for each trigger that it runs.
    Began,
    /// It answered with one more row.
    Row,
    Ended,
}

/// A statement, for as long as SQLite tells of it.
pub struct Running<'s> {
    statement: *mut ffi::sqlite3_stmt,
    told: PhantomData<&'s ()>,
}

impl Running<'_> {
    /// No other that exists now has it. One that is prepared after this one is gone may.
    pub fn id(&self) -> usize {
        self.statement as usize
    }

    /// As the code has it, without the values.
    pub fn text(&self) -> &[u8] {
        // SAFETY: the statement is alive during the callback that `self` cannot outlive, and has its text until it is
        // finalized. SQLite ends the text in a NUL, or has none.
        unsafe {
            let text = ffi::sqlite3_sql(self.statement);
            if text.is_null() {
                b""
            } else {
                CStr::from_ptr(text).to_bytes()
            }
        }
    }

    /// One of its counters since it was prepared, such as `SQLITE_STMTSTATUS_RUN`.
    pub fn status(&self, counter: c_int) -> u64 {
        // SAFETY: the statement is alive, as above. An unknown counter is 0.
        let count = unsafe { ffi::sqlite3_stmt_status(self.statement, counter, 0) };
        u64::try_from(count).unwrap_or(0)
    }
}

/// Tells `hook` of every statement on this connection from now on, instead of whoever was told before.
pub fn trace<F>(connection: &Connection, hook: F) -> rusqlite::Result<()>
where
    F: FnMut(Event, Running) + Send + 'static,
{
    unsafe extern "C" fn told<F: FnMut(Event, Running)>(
        kind: c_uint,
        hook: *mut c_void,
        statement: *mut c_void,
        _: *mut c_void,
    ) -> c_int {
        let event = match kind {
            ffi::SQLITE_TRACE_STMT => Event::Began,
            ffi::SQLITE_TRACE_ROW => Event::Row,
            ffi::SQLITE_TRACE_PROFILE => Event::Ended,
            _ => return 0,
        };
        let running = Running {
            statement: statement.cast(),
            told: PhantomData,
        };
        // SAFETY: `hook` is the box below, which lives as long as the connection. A connection is used by one thread
        // at a time, and the hook runs no statement, so nothing else has it. A panic does not get to SQLite.
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            (*hook.cast::<F>())(event, running)
        }));
        0
    }
    unsafe extern "C" fn drop_hook<F>(hook: *mut c_void) {
        // SAFETY: SQLite calls this once, with what `Box::into_raw` gave, when it closes or gets another hook.
        drop(unsafe { Box::from_raw(hook.cast::<F>()) });
    }

    let hook = Box::into_raw(Box::new(hook)).cast::<c_void>();
    let events = ffi::SQLITE_TRACE_STMT | ffi::SQLITE_TRACE_ROW | ffi::SQLITE_TRACE_PROFILE;
    // SAFETY: the connection is open. Nobody is told while the hook changes, and the new one belongs to the connection,
    // which drops it as it closes, or at once if it cannot take it.
    unsafe {
        let db = connection.handle();
        ffi::sqlite3_trace_v2(db, 0, None, std::ptr::null_mut());
        let name = c"feedme-trace".as_ptr();
        check(ffi::sqlite3_set_clientdata(
            db,
            name,
            hook,
            Some(drop_hook::<F>),
        ))?;
        check(ffi::sqlite3_trace_v2(db, events, Some(told::<F>), hook))
    }
}

fn check(code: c_int) -> rusqlite::Result<()> {
    if code == ffi::SQLITE_OK {
        return Ok(());
    }
    Err(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None))
}
