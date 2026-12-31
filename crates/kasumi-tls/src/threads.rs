//! One thread per connection doing blocking I/O. Portable, and only meant to
//! keep other platforms working until they get an implementation of their own.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::{ConnectionId, Security, duplicate, unknown_connection};

/// The connections are plain: TLS, if any, is run on top of them.
pub(crate) const SECURES: bool = false;

/// `None`: a plain wake-up. `Some`: that connection has news.
type Notice = Option<u64>;

#[derive(Clone)]
pub(crate) struct Waker(Sender<Notice>);

impl Waker {
    pub fn wake(&self) {
        let _ = self.0.send(None);
    }
}

#[derive(Default)]
struct Shared {
    /// Set once connected. Writes go through it from the reactor's thread.
    stream: Option<TcpStream>,
    /// Bytes read and not yet taken.
    received: VecDeque<u8>,
    /// The peer closed the connection.
    ended: bool,
    failure: Option<io::Error>,
    /// The reactor closed the connection; the thread should stop.
    closed: bool,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // A poisoned lock only means another thread panicked; the data is still usable.
    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) struct Reactor {
    notices: Receiver<Notice>,
    notify: Sender<Notice>,
    connections: HashMap<u64, Arc<Mutex<Shared>>>,
    next: u64,
}

impl Reactor {
    pub fn new() -> io::Result<Reactor> {
        let (notify, notices) = mpsc::channel();
        Ok(Reactor { notices, notify, connections: HashMap::new(), next: 1 })
    }

    pub fn waker(&self) -> Waker {
        Waker(self.notify.clone())
    }

    /// `_security` is not looked at: the connection is plain, and TLS is run
    /// on top of it by the caller.
    pub fn open(&mut self, host: &str, port: u16, _security: Security) -> ConnectionId {
        let id = self.next;
        self.next += 1;
        let shared = Arc::new(Mutex::new(Shared::default()));
        self.connections.insert(id, Arc::clone(&shared));

        let (host, notify) = (host.to_owned(), self.notify.clone());
        let failed = Arc::clone(&shared);
        let run = move || {
            if let Err(error) = serve(&host, port, &shared, &notify, id) {
                lock(&shared).failure = Some(error);
            }
            let _ = notify.send(Some(id));
        };
        if let Err(error) = thread::Builder::new().name("kasumi-connection".into()).spawn(run) {
            lock(&failed).failure = Some(error);
            let _ = self.notify.send(Some(id));
        }
        ConnectionId(id)
    }

    pub fn wait(&mut self, timeout: Option<Duration>, ready: &mut Vec<ConnectionId>) {
        let first = match timeout {
            Some(timeout) => self.notices.recv_timeout(timeout).ok(),
            // The reactor holds a sender itself, so the channel cannot disconnect.
            None => self.notices.recv().ok(),
        };
        for notice in first.into_iter().chain(self.notices.try_iter()) {
            if let Some(id) = notice.filter(|id| self.connections.contains_key(id))
                && !ready.contains(&ConnectionId(id))
            {
                ready.push(ConnectionId(id));
            }
        }
    }

    pub fn read(&mut self, id: ConnectionId, buffer: &mut [u8]) -> io::Result<usize> {
        let shared = self.connections.get(&id.0).ok_or_else(unknown_connection)?;
        let mut shared = lock(shared);
        if shared.received.is_empty() {
            return match &shared.failure {
                Some(error) => Err(duplicate(error)),
                None if shared.ended => Ok(0),
                None => Err(io::ErrorKind::WouldBlock.into()),
            };
        }
        shared.received.read(buffer)
    }

    pub fn write(&mut self, id: ConnectionId, bytes: &[u8]) -> io::Result<usize> {
        let shared = self.connections.get(&id.0).ok_or_else(unknown_connection)?;
        let stream = {
            let shared = lock(shared);
            match (&shared.failure, &shared.stream) {
                (Some(error), _) => return Err(duplicate(error)),
                (None, Some(stream)) => stream.try_clone()?,
                (None, None) => return Err(io::ErrorKind::WouldBlock.into()),
            }
        };
        // Blocks while the peer is not reading. Requests are small enough for
        // this never to happen in practice.
        (&stream).write(bytes)
    }

    pub fn close(&mut self, id: ConnectionId) {
        if let Some(shared) = self.connections.remove(&id.0) {
            let mut shared = lock(&shared);
            shared.closed = true;
            if let Some(stream) = &shared.stream {
                // Makes the blocked `read` of the connection's thread return.
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

/// The body of a connection's thread: connects, then reads until the end.
fn serve(
    host: &str,
    port: u16,
    shared: &Mutex<Shared>,
    notify: &Sender<Notice>,
    id: u64,
) -> io::Result<()> {
    let mut stream = TcpStream::connect((host, port))?;
    stream.set_nodelay(true)?;
    {
        let mut shared = lock(shared);
        if shared.closed {
            return Ok(());
        }
        shared.stream = Some(stream.try_clone()?);
    }
    // Connected: writing is possible now.
    let _ = notify.send(Some(id));

    let mut buffer = [0; 16 * 1024];
    loop {
        let count = stream.read(&mut buffer)?;
        let mut shared = lock(shared);
        if shared.closed {
            return Ok(());
        }
        if count == 0 {
            shared.ended = true;
            return Ok(());
        }
        shared.received.extend(&buffer[..count]);
        drop(shared);
        let _ = notify.send(Some(id));
    }
}
