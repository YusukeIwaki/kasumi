//! Connections: the operating-system-specific I/O underneath HTTP.
//!
//! The engine sees a connection as something to open, read, write and close,
//! plus a notification that one of those may now make progress. Who owns the
//! socket differs by platform, and stays hidden in here:
//!
//! - Linux / Android: non-blocking sockets on epoll (`epoll.rs`).
//! - Elsewhere: one thread per connection doing blocking I/O (`threads.rs`).
//!   This is a stand-in until the Network.framework implementation exists; it
//!   has the same shape (the connection lives elsewhere and reports back).
//!
//! Only plaintext TCP so far. TLS goes underneath the same interface, using the
//! implementation the operating system provides.
//!
//! Like `kasumi-js`, this crate confines `unsafe` (system calls) to itself.

#[cfg(all(any(target_os = "linux", target_os = "android"), not(kasumi_threads)))]
#[path = "epoll.rs"]
mod imp;

#[cfg(not(all(any(target_os = "linux", target_os = "android"), not(kasumi_threads))))]
#[path = "threads.rs"]
mod imp;

use std::io;
use std::time::Duration;

/// Identifies a connection of one [`Reactor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

/// Wakes the thread blocked in [`Reactor::wait`], from any thread.
#[derive(Clone)]
pub struct Waker(imp::Waker);

impl Waker {
    pub fn wake(&self) {
        self.0.wake();
    }
}

/// The connections of one thread, and the place where that thread sleeps.
pub struct Reactor(imp::Reactor);

impl Reactor {
    pub fn new() -> io::Result<Reactor> {
        imp::Reactor::new().map(Reactor)
    }

    pub fn waker(&self) -> Waker {
        Waker(self.0.waker())
    }

    /// Starts opening a connection to `host:port`. Never blocks: name
    /// resolution and the handshake happen in the background, and a failure
    /// is reported by the first `read` or `write` after the connection was
    /// returned from `wait`.
    pub fn open(&mut self, host: &str, port: u16) -> ConnectionId {
        self.0.open(host, port)
    }

    /// Sleeps until a connection may make progress, a [`Waker`] is used, or
    /// `timeout` passes. Appends to `ready` the connections worth trying again;
    /// each of them must then be read until `WouldBlock`.
    pub fn wait(&mut self, timeout: Option<Duration>, ready: &mut Vec<ConnectionId>) {
        self.0.wait(timeout, ready);
    }

    /// Reads what has arrived. `Ok(0)`: the peer closed the connection.
    /// `WouldBlock`: nothing yet; the connection will be returned from `wait`.
    pub fn read(&mut self, id: ConnectionId, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(id, buffer)
    }

    /// Writes as much of `bytes` as possible without waiting and returns how
    /// much. `WouldBlock`: nothing now; the connection will be returned from `wait`.
    pub fn write(&mut self, id: ConnectionId, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(id, bytes)
    }

    /// Closes the connection and forgets it. Unknown ids are ignored.
    pub fn close(&mut self, id: ConnectionId) {
        self.0.close(id);
    }
}

fn unknown_connection() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "no such connection")
}

/// Copies an error, which `io::Error` cannot do itself.
fn duplicate(error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), error.to_string())
}
