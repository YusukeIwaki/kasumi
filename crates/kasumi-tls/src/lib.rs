//! Connections: the operating-system-specific I/O underneath HTTP.
//!
//! The engine sees a connection as something to open, read, write and close,
//! plus a notification that one of those may now make progress. Who owns the
//! socket differs by platform, and stays hidden in here:
//!
//! - Linux / Android: non-blocking sockets on epoll (`epoll.rs`).
//! - macOS / iOS: Network.framework, which owns the connection and reports
//!   back (`network.rs`).
//! - Elsewhere: one thread per connection doing blocking I/O (`threads.rs`).
//!   It has the same shape as Network.framework (the connection lives
//!   elsewhere and reports back), and can be chosen anywhere with
//!   `--cfg kasumi_threads`.
//!
//! TLS is the implementation the operating system provides, underneath the
//! same interface. On Linux it is the system's OpenSSL (`openssl.rs`), run
//! here on top of the connection. On macOS and iOS it is part of the
//! connection itself. Elsewhere there is none yet (`no_tls.rs`).
//!
//! Like `kasumi-js`, this crate confines `unsafe` (system calls, OpenSSL,
//! Network.framework) to itself.

#[cfg(all(any(target_os = "linux", target_os = "android"), not(kasumi_threads)))]
#[path = "epoll.rs"]
mod imp;

#[cfg(all(any(target_os = "macos", target_os = "ios"), not(kasumi_threads)))]
#[path = "network.rs"]
mod imp;

#[cfg(any(
    kasumi_threads,
    not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios"))
))]
#[path = "threads.rs"]
mod imp;

#[cfg(target_os = "linux")]
#[path = "openssl.rs"]
mod tls;

#[cfg(not(target_os = "linux"))]
#[path = "no_tls.rs"]
mod tls;

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::time::Duration;

/// Identifies a connection of one [`Reactor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

/// What protects a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Security {
    /// Nothing: plain TCP.
    Plain,
    /// TLS. With `verify`, the server must present a certificate for the host
    /// that the operating system trusts; without, any certificate will do.
    Tls { verify: bool },
}

/// Wakes the thread blocked in [`Reactor::wait`], from any thread.
#[derive(Clone)]
pub struct Waker(imp::Waker);

impl Waker {
    pub fn wake(&self) {
        self.0.wake();
    }
}

/// How a read or write of plaintext through a TLS session went.
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "no TLS session exists there"))]
enum Progress {
    /// This many bytes were read or written.
    Done(usize),
    /// The server ended the session.
    Closed,
    /// More bytes from the server are needed first.
    Starved,
}

/// The TLS side of a connection.
enum Secure {
    Session(Box<Channel>),
    /// TLS could not even be started. Reported by the first read or write.
    Failed(io::Error),
}

struct Channel {
    session: tls::Session,
    /// Encrypted bytes the connection has not taken yet.
    unsent: Vec<u8>,
    /// The server closed the connection.
    ended: bool,
}

/// The connections of one thread, and the place where that thread sleeps.
pub struct Reactor {
    transport: imp::Reactor,
    /// Created when the first TLS connection is opened.
    tls: Option<tls::Context>,
    secure: HashMap<ConnectionId, Secure>,
}

impl Reactor {
    pub fn new() -> io::Result<Reactor> {
        Ok(Reactor { transport: imp::Reactor::new()?, tls: None, secure: HashMap::new() })
    }

    pub fn waker(&self) -> Waker {
        Waker(self.transport.waker())
    }

    /// Starts opening a connection to `host:port`. Never blocks: name
    /// resolution and the handshakes happen in the background, and a failure
    /// is reported by the first `read` or `write` after the connection was
    /// returned from `wait`.
    pub fn open(&mut self, host: &str, port: u16, security: Security) -> ConnectionId {
        let id = self.transport.open(host, port, security);
        // Where the connection does not do TLS itself, it is run on top of it.
        if !imp::SECURES
            && let Security::Tls { verify } = security
        {
            self.start_tls(id, host, verify);
        }
        id
    }

    /// On Apple platforms Network.framework establishes the tunnel and TLS
    /// together. Other transports need an explicit CONNECT before start_tls.
    pub fn open_tunnel(
        &mut self,
        proxy: (&str, u16),
        server: (&str, u16),
        verify: bool,
    ) -> (ConnectionId, bool) {
        #[cfg(all(any(target_os = "macos", target_os = "ios"), not(kasumi_threads)))]
        {
            (
                self.transport.open_with_proxy(
                    server.0,
                    server.1,
                    Security::Tls { verify },
                    Some(proxy),
                ),
                false,
            )
        }
        #[cfg(not(all(any(target_os = "macos", target_os = "ios"), not(kasumi_threads))))]
        {
            let _ = (server, verify);
            (self.open(proxy.0, proxy.1, Security::Plain), true)
        }
    }

    /// Starts TLS to the origin on an established plain TCP tunnel.
    pub fn start_tls(&mut self, id: ConnectionId, host: &str, verify: bool) {
        let secure = match self.session(host, verify) {
            Ok(session) => {
                Secure::Session(Box::new(Channel { session, unsent: Vec::new(), ended: false }))
            }
            Err(error) => Secure::Failed(error),
        };
        self.secure.insert(id, secure);
    }

    fn session(&mut self, host: &str, verify: bool) -> io::Result<tls::Session> {
        let context = match &mut self.tls {
            Some(context) => context,
            empty => empty.insert(tls::Context::new()?),
        };
        context.session(host, verify)
    }

    /// Sleeps until a connection may make progress, a [`Waker`] is used, or
    /// `timeout` passes. Appends to `ready` the connections worth trying again;
    /// each of them must then be read until `WouldBlock`.
    pub fn wait(&mut self, timeout: Option<Duration>, ready: &mut Vec<ConnectionId>) {
        self.transport.wait(timeout, ready);
    }

    /// Reads what has arrived. `Ok(0)`: the peer closed the connection.
    /// `WouldBlock`: nothing yet; the connection will be returned from `wait`.
    pub fn read(&mut self, id: ConnectionId, buffer: &mut [u8]) -> io::Result<usize> {
        let channel = match self.secure.get_mut(&id) {
            None => return self.transport.read(id, buffer),
            Some(Secure::Failed(error)) => return Err(duplicate(error)),
            Some(Secure::Session(channel)) => channel,
        };
        loop {
            channel.send(&mut self.transport, id)?;
            match channel.session.read(buffer)? {
                Progress::Done(count) => return Ok(count),
                Progress::Closed => return Ok(0),
                Progress::Starved => {}
            }
            // The handshake may have produced something to send.
            channel.send(&mut self.transport, id)?;
            if !channel.receive(&mut self.transport, id)? {
                return if !channel.ended {
                    Err(ErrorKind::WouldBlock.into())
                } else if channel.session.established() {
                    // Closed without a TLS goodbye. Servers commonly do this.
                    Ok(0)
                } else {
                    Err(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "the connection was closed during the TLS handshake",
                    ))
                };
            }
        }
    }

    /// Writes as much of `bytes` as possible without waiting and returns how
    /// much. `WouldBlock`: nothing now; the connection will be returned from `wait`.
    pub fn write(&mut self, id: ConnectionId, bytes: &[u8]) -> io::Result<usize> {
        let channel = match self.secure.get_mut(&id) {
            None => return self.transport.write(id, bytes),
            Some(Secure::Failed(error)) => return Err(duplicate(error)),
            Some(Secure::Session(channel)) => channel,
        };
        loop {
            channel.send(&mut self.transport, id)?;
            if !channel.unsent.is_empty() {
                // The connection is not taking more; do not pile up behind it.
                return Err(ErrorKind::WouldBlock.into());
            }
            match channel.session.write(bytes)? {
                Progress::Done(count) => {
                    channel.send(&mut self.transport, id)?;
                    return Ok(count);
                }
                Progress::Closed => return Err(ErrorKind::BrokenPipe.into()),
                Progress::Starved => {}
            }
            // The handshake is under way: send its part, and look for the server's.
            channel.send(&mut self.transport, id)?;
            if !channel.receive(&mut self.transport, id)? {
                return Err(if channel.ended {
                    io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "the connection was closed during the TLS handshake",
                    )
                } else {
                    ErrorKind::WouldBlock.into()
                });
            }
        }
    }

    /// Closes the connection and forgets it. Unknown ids are ignored.
    pub fn close(&mut self, id: ConnectionId) {
        self.secure.remove(&id);
        self.transport.close(id);
    }
}

impl Channel {
    /// Passes encrypted bytes to the connection, as far as it takes them.
    fn send(&mut self, transport: &mut imp::Reactor, id: ConnectionId) -> io::Result<()> {
        self.session.take(&mut self.unsent);
        let mut sent = 0;
        let result = loop {
            if sent == self.unsent.len() {
                break Ok(());
            }
            match transport.write(id, &self.unsent[sent..]) {
                Ok(count) => sent += count,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        self.unsent.drain(..sent);
        result
    }

    /// Passes the encrypted bytes that have arrived to the session. Returns
    /// whether there were any.
    fn receive(&mut self, transport: &mut imp::Reactor, id: ConnectionId) -> io::Result<bool> {
        let mut buffer = [0; 16 * 1024];
        let mut any = false;
        while !self.ended {
            match transport.read(id, &mut buffer) {
                Ok(0) => self.ended = true,
                Ok(count) => {
                    self.session.feed(&buffer[..count]);
                    any = true;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
        Ok(any)
    }
}

fn unknown_connection() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "no such connection")
}

/// Copies an error, which `io::Error` cannot do itself.
fn duplicate(error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), error.to_string())
}

/// Fill a Web Crypto request from the OS CSPRNG on our Unix targets.
pub fn random_bytes(bytes: &mut [u8]) -> io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(bytes)
}
