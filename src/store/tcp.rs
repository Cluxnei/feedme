//! The connection to an S3 service, under ureq and its TLS. ureq's own gives every call of the system a whole
//! timeout. A write of which the system takes a part ends well, when its timeout is over, and what is left gets a
//! whole one again: a service that hung during an upload was noticed after two or three silences. TLS adds one more,
//! as rustls says nothing of a write that failed and tries again.
//!
//! Here a silence counts from when bytes last moved, and there is one: a connection that had it is over.

use std::fmt::Debug;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectProxyConnector, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout,
    RustlsConnector, ShutdownHandle, Transport,
};
use ureq::{Agent, Error, Timeout, config::Config};

use crate::os::{self, Way};

/// How often a write is tried again, whatever the system says. Linux tells of new room only when a third of its buffer
/// is free. Less of it, seen only once the silence is over, would pass for bytes that moved just then.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// As `Agent::new_with_config`, but for the connection.
pub fn agent(config: Config) -> Agent {
    let connector =
        ().chain(ConnectProxyConnector::default())
            .chain(Tcp)
            .chain(RustlsConnector::default());
    Agent::with_parts(config, connector, DefaultResolver::default())
}

/// What a connection needs of the system, so that tests can have a service and a clock of their own.
pub trait Socket: Debug + Send + Sync + 'static {
    /// These two never wait: `WouldBlock` says that there is nothing to read, or no room to write.
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize>;
    fn write(&self, bytes: &[u8]) -> io::Result<usize>;
    /// Until it may go on, or for `limit`. It may also end for no reason.
    fn wait(&self, way: Way, limit: Option<Duration>) -> io::Result<()>;
    fn now(&self) -> Instant;
    fn close(&self);
}

impl Socket for TcpStream {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        Read::read(&mut &*self, buffer)
    }

    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        Write::write(&mut &*self, bytes)
    }

    fn wait(&self, way: Way, limit: Option<Duration>) -> io::Result<()> {
        os::wait_for(self, way, limit)
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn close(&self) {
        let _ = self.shutdown(Shutdown::Both);
    }
}

#[derive(Debug)]
struct Tcp;

impl<In: Transport> Connector<In> for Tcp {
    type Out = Either<In, Connection<TcpStream>>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        // A proxy's, which was made here too.
        if chained.is_some() {
            return Ok(chained.map(Either::A));
        }
        let limit = details.timeout.not_zero().map(|limit| *limit);
        let stream = connect(&details.addrs, limit)?;
        stream.set_nodelay(details.config.no_delay())?;
        stream.set_nonblocking(true)?;
        Connection::open(stream, details).map(|connection| Some(Either::B(connection)))
    }
}

/// To the first address that answers. Each gets half of the time that is left, and the last one all of it.
fn connect(addresses: &[SocketAddr], limit: Option<Duration>) -> Result<TcpStream, Error> {
    let start = Instant::now();
    let mut refused = Error::Io(ErrorKind::ConnectionRefused.into());
    for (index, address) in addresses.iter().enumerate() {
        let result = match limit {
            None => TcpStream::connect(address),
            Some(limit) => {
                let left = limit.saturating_sub(start.elapsed());
                if left.is_zero() {
                    return Err(Error::Timeout(Timeout::Connect));
                }
                let last = index + 1 == addresses.len();
                let share = if last { left } else { left / 2 };
                TcpStream::connect_timeout(address, share.max(Duration::from_millis(1)))
            }
        };
        refused = match result {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == ErrorKind::TimedOut => Error::Timeout(Timeout::Connect),
            Err(error) => Error::Io(error),
        };
    }
    Err(refused)
}

pub struct Connection<S> {
    socket: Arc<Closing<S>>,
    buffers: LazyBuffers,
    /// It had its silence. Nothing is waited for again, whoever asks.
    over: Option<Timeout>,
}

/// So that dropping the agent ends what is under way.
struct Closing<S>(S);

impl<S: Socket> ShutdownHandle for Closing<S> {
    fn shutdown(&self) {
        self.0.close();
    }
}

impl<S: Socket> Debug for Connection<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Connection").field(&self.socket.0).finish()
    }
}

impl<S: Socket> Connection<S> {
    pub fn open(socket: S, details: &ConnectionDetails) -> Result<Self, Error> {
        let config = details.config;
        let connection = Self {
            socket: Arc::new(Closing(socket)),
            buffers: LazyBuffers::new(config.input_buffer_size(), config.output_buffer_size()),
            over: None,
        };
        let closing: Weak<Closing<S>> = Arc::downgrade(&connection.socket);
        (details.register_shutdown)(closing)?;
        Ok(connection)
    }
}

/// Does it as soon as it can be done, and waits no longer than `timeout` in all.
fn once_ready<S: Socket>(
    socket: &S,
    over: &mut Option<Timeout>,
    way: Way,
    timeout: NextTimeout,
    mut act: impl FnMut(&S) -> io::Result<usize>,
) -> Result<usize, Error> {
    if let Some(reason) = *over {
        return Err(Error::Timeout(reason));
    }
    let start = socket.now();
    let limit = (!timeout.after.is_not_happening()).then_some(*timeout.after);
    loop {
        match act(socket) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            result => return Ok(result?),
        }
        let waited = socket.now().saturating_duration_since(start);
        let left = limit.map(|limit| limit.saturating_sub(waited));
        if left.is_some_and(|left| left.is_zero()) {
            *over = Some(timeout.reason);
            return Err(Error::Timeout(timeout.reason));
        }
        let wait = match way {
            Way::In => left,
            Way::Out => Some(left.map_or(LOOK_AGAIN, |left| left.min(LOOK_AGAIN))),
        };
        match socket.wait(way, wait) {
            Err(error) if error.kind() != ErrorKind::Interrupted => return Err(error.into()),
            _ => {}
        }
    }
}

impl<S: Socket> Transport for Connection<S> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        let mut left = &self.buffers.output()[..amount];
        while !left.is_empty() {
            let (socket, over) = (&self.socket.0, &mut self.over);
            let sent = once_ready(socket, over, Way::Out, timeout.for_write(), |socket| {
                socket.write(left)
            })?;
            if sent == 0 {
                return Err(Error::Io(ErrorKind::WriteZero.into()));
            }
            left = &left[sent..];
        }
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let buffer = self.buffers.input_append_buf();
        let (socket, over) = (&self.socket.0, &mut self.over);
        let read = once_ready(socket, over, Way::In, timeout.for_read(), |socket| {
            socket.read(buffer)
        })?;
        self.buffers.input_appended(read);
        Ok(read > 0)
    }

    /// Whether another request may use it: nothing came that nobody asked for, not even its end.
    fn is_open(&mut self) -> bool {
        let nothing = self.socket.0.read(&mut [0]);
        self.over.is_none() && nothing.is_err_and(|error| error.kind() == ErrorKind::WouldBlock)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::s3::{Client, S3};
    use super::super::{Store, StoreError};
    use super::*;

    const SILENCE: Duration = S3::SILENCE;
    const SECOND: Duration = Duration::from_secs(1);
    /// The last bytes of a file: whoever has them has it all.
    const END: &[u8] = b"the end";

    /// A service with its own clock, which only waiting moves. It takes `room` bytes at once, and as many again
    /// `every` so often, `times` times. After that it is as one that hangs. It answers once it has `END`. As on Linux,
    /// no wait ends because there is room.
    #[derive(Debug)]
    struct Service {
        start: Instant,
        room: usize,
        every: Duration,
        state: Mutex<State>,
    }

    #[derive(Debug)]
    struct State {
        times: u32,
        room: usize,
        clock: Duration,
        /// When there is room again.
        next: Duration,
        got: Vec<u8>,
        answer: &'static [u8],
    }

    impl Service {
        fn new(room: usize, every: Duration, times: u32) -> Arc<Self> {
            let state = State {
                times,
                room,
                clock: Duration::ZERO,
                next: every,
                got: Vec::new(),
                answer: b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
            };
            let (start, state) = (Instant::now(), Mutex::new(state));
            Arc::new(Self {
                start,
                room,
                every,
                state,
            })
        }

        fn clock(&self) -> Duration {
            self.state.lock().unwrap().clock
        }
    }

    impl Socket for Arc<Service> {
        fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
            let mut state = self.state.lock().unwrap();
            if !state.got.ends_with(END) || state.answer.is_empty() {
                return Err(ErrorKind::WouldBlock.into());
            }
            Read::read(&mut state.answer, buffer)
        }

        fn write(&self, bytes: &[u8]) -> io::Result<usize> {
            let mut state = self.state.lock().unwrap();
            let taken = bytes.len().min(state.room);
            if taken == 0 {
                return Err(ErrorKind::WouldBlock.into());
            }
            state.room -= taken;
            state.got.extend(&bytes[..taken]);
            Ok(taken)
        }

        fn wait(&self, _: Way, limit: Option<Duration>) -> io::Result<()> {
            let mut state = self.state.lock().unwrap();
            state.clock += limit.expect("no wait is without a limit");
            while state.times > 0 && state.next <= state.clock {
                state.times -= 1;
                state.room += self.room;
                state.next += self.every;
            }
            Ok(())
        }

        fn now(&self) -> Instant {
            self.start + self.clock()
        }

        fn close(&self) {}
    }

    /// Every connection is one to it.
    #[derive(Debug)]
    struct To(Arc<Service>);

    impl Connector for To {
        type Out = Connection<Arc<Service>>;

        fn connect(
            &self,
            details: &ConnectionDetails,
            _: Option<()>,
        ) -> Result<Option<Self::Out>, Error> {
            Connection::open(self.0.clone(), details).map(Some)
        }
    }

    fn client(service: &Arc<Service>) -> Client {
        let settings = S3 {
            endpoint: "http://127.0.0.1:9".into(),
            region: "auto".into(),
            bucket: "files".into(),
            prefix: String::new(),
            path_style: true,
            access_key: "id".into(),
            secret_key: "secret".into(),
            silence: SILENCE,
        };
        let connector = To(service.clone());
        Client::with_agent(&settings, |config| {
            Agent::with_parts(config, connector, DefaultResolver::default())
        })
        .unwrap()
    }

    fn file(size: usize) -> Vec<u8> {
        let mut file = vec![0; size];
        file.extend(END);
        file
    }

    #[test]
    fn a_service_that_hangs_is_waited_for_once() {
        let failed = |result| assert!(matches!(result, Err(StoreError::Failed(_))));
        // It takes this much of the file, which ends within a piece of what is sent, and then nothing.
        for room in [2_000, 100_000, 300_000, 1_000_000] {
            let service = Service::new(room, SECOND, 0);
            failed(client(&service).put("a/b", &file(3_000_000)));
            assert_eq!(service.clock(), SILENCE, "{room}");
        }
        // All of it, but the end is missing: it never answers.
        let service = Service::new(1_000_000, SECOND, 0);
        failed(client(&service).put("a/b", &[0; 1000]));
        assert_eq!(service.clock(), SILENCE);
        let service = Service::new(1_000_000, SECOND, 0);
        failed(client(&service).get("a/b", None).map(|_| ()));
        assert_eq!(service.clock(), SILENCE);
    }

    #[test]
    fn the_silence_counts_from_when_bytes_last_moved() {
        let service = Service::new(100_000, SECOND * 10, 3);
        assert!(client(&service).put("a/b", &file(3_000_000)).is_err());
        assert_eq!(service.clock(), SECOND * 30 + SILENCE);
        // The last bytes that it takes come at once, and nobody is told.
        let service = Service::new(100_000, Duration::from_millis(1), 1);
        assert!(client(&service).put("a/b", &file(3_000_000)).is_err());
        assert_eq!(service.clock(), LOOK_AGAIN + SILENCE);
        // One that is slow, and goes on, is given its time.
        let service = Service::new(100_000, SECOND * 14, 40);
        client(&service).put("a/b", &file(3_000_000)).unwrap();
        assert!(service.clock() > SILENCE * 20);
    }

    /// rustls hides that a write failed, and tries again with what is asked next.
    #[test]
    fn a_connection_that_had_its_silence_waits_for_nothing_more() {
        let service = Service::new(10, SECOND, 0);
        let mut connection = Connection {
            socket: Arc::new(Closing(service.clone())),
            buffers: LazyBuffers::new(1000, 1000),
            over: None,
        };
        let timeout = NextTimeout {
            per_read: Some(SILENCE.into()),
            per_write: Some(SILENCE.into()),
            ..NextTimeout::default()
        };
        assert!(connection.is_open());
        for _ in 0..3 {
            let sent = connection.transmit_output(100, timeout);
            assert!(matches!(sent, Err(Error::Timeout(Timeout::PerWrite))));
            let read = connection.await_input(timeout);
            assert!(matches!(read, Err(Error::Timeout(_))));
        }
        assert_eq!(service.clock(), SILENCE);
        assert!(!connection.is_open());
    }
}
