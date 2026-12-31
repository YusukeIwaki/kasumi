//! Non-blocking sockets on epoll (Linux, Android).

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use crate::{ConnectionId, Security, duplicate, unknown_connection};

/// The slice of the C library used here. Constants are those of the generic
/// Linux ABI (x86, ARM, RISC-V); MIPS and SPARC differ and are not supported.
mod sys {
    use std::ffi::{c_int, c_uint, c_void};

    pub const EPOLL_CLOEXEC: c_int = 0o2000000;
    pub const EPOLL_CTL_ADD: c_int = 1;
    pub const EPOLLIN: u32 = 0x001;
    pub const EPOLLOUT: u32 = 0x004;
    pub const EPOLLERR: u32 = 0x008;
    pub const EPOLLHUP: u32 = 0x010;
    pub const EPOLLRDHUP: u32 = 0x2000;
    pub const EPOLLET: u32 = 1 << 31;

    pub const EFD_CLOEXEC: c_int = 0o2000000;
    pub const EFD_NONBLOCK: c_int = 0o4000;

    pub const AF_INET: c_int = 2;
    pub const AF_INET6: c_int = 10;
    pub const SOCK_STREAM: c_int = 1;
    pub const SOCK_NONBLOCK: c_int = 0o4000;
    pub const SOCK_CLOEXEC: c_int = 0o2000000;
    pub const EINPROGRESS: i32 = 115;
    pub const EINTR: i32 = 4;

    /// `struct epoll_event`. The kernel packs it on x86-64 only.
    #[repr(C)]
    #[cfg_attr(target_arch = "x86_64", repr(packed))]
    #[derive(Clone, Copy)]
    pub struct EpollEvent {
        pub events: u32,
        pub data: u64,
    }

    /// `struct sockaddr_in`. Port and address are in network byte order.
    #[repr(C)]
    pub struct SockaddrIn {
        pub family: u16,
        pub port: [u8; 2],
        pub address: [u8; 4],
        pub zero: [u8; 8],
    }

    /// `struct sockaddr_in6`.
    #[repr(C)]
    pub struct SockaddrIn6 {
        pub family: u16,
        pub port: [u8; 2],
        pub flow_info: u32,
        pub address: [u8; 16],
        pub scope_id: u32,
    }

    unsafe extern "C" {
        pub fn epoll_create1(flags: c_int) -> c_int;
        pub fn epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut EpollEvent) -> c_int;
        pub fn epoll_wait(
            epfd: c_int,
            events: *mut EpollEvent,
            max_events: c_int,
            timeout: c_int,
        ) -> c_int;
        pub fn eventfd(initial: c_uint, flags: c_int) -> c_int;
        pub fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
        pub fn connect(fd: c_int, address: *const c_void, length: u32) -> c_int;
    }
}

/// The `data` of the eventfd's registration. Connection ids start at 1.
const WAKE: u64 = 0;

/// Takes ownership of a file descriptor a system call just returned.
fn owned(fd: i32) -> io::Result<OwnedFd> {
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a freshly created descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// The connections are plain: TLS, if any, is run on top of them.
pub(crate) const SECURES: bool = false;

#[derive(Clone)]
pub(crate) struct Waker(Arc<File>);

impl Waker {
    pub fn wake(&self) {
        // Adds one to the eventfd's counter. It can only fail when the counter
        // is about to overflow, and then the reactor is being woken anyway.
        let _ = (&*self.0).write(&1u64.to_ne_bytes());
    }
}

enum State {
    /// The name is being resolved on another thread.
    Resolving,
    /// `connect` is in progress. `rest`: the addresses to try if it fails.
    Connecting(TcpStream, Vec<SocketAddr>),
    Open(TcpStream),
    Failed(io::Error),
}

type Resolved = (u64, io::Result<Vec<SocketAddr>>);

pub(crate) struct Reactor {
    epoll: OwnedFd,
    wake: Arc<File>,
    connections: HashMap<u64, State>,
    next: u64,
    resolved: Receiver<Resolved>,
    resolver: Sender<Resolved>,
    /// Connections that failed without a socket that could announce it.
    failed: Vec<u64>,
}

impl Reactor {
    pub fn new() -> io::Result<Reactor> {
        // SAFETY: both calls only take flags and return a new descriptor or -1.
        let epoll = owned(unsafe { sys::epoll_create1(sys::EPOLL_CLOEXEC) })?;
        let wake = owned(unsafe { sys::eventfd(0, sys::EFD_CLOEXEC | sys::EFD_NONBLOCK) })?;
        register(&epoll, wake.as_raw_fd(), sys::EPOLLIN, WAKE)?;
        let (resolver, resolved) = mpsc::channel();
        Ok(Reactor {
            epoll,
            wake: Arc::new(File::from(wake)),
            connections: HashMap::new(),
            next: 1,
            resolved,
            resolver,
            failed: Vec::new(),
        })
    }

    pub fn waker(&self) -> Waker {
        Waker(Arc::clone(&self.wake))
    }

    /// `_security` is not looked at: the connection is plain, and TLS is run
    /// on top of it by the caller.
    pub fn open(&mut self, host: &str, port: u16, _security: Security) -> ConnectionId {
        let id = self.next;
        self.next += 1;
        if let Ok(address) = host.parse::<IpAddr>() {
            let state = self.connect(id, vec![SocketAddr::new(address, port)]);
            self.connections.insert(id, state);
        } else {
            // getaddrinfo blocks, so it runs on its own thread.
            self.connections.insert(id, State::Resolving);
            let (host, resolver, waker) = (host.to_owned(), self.resolver.clone(), self.waker());
            let lookup = move || {
                let addresses = (host.as_str(), port).to_socket_addrs().map(Iterator::collect);
                let _ = resolver.send((id, addresses));
                waker.wake();
            };
            if let Err(error) = thread::Builder::new().name("kasumi-resolve".into()).spawn(lookup) {
                self.connections.insert(id, State::Failed(error));
                self.failed.push(id);
            }
        }
        ConnectionId(id)
    }

    /// Starts connecting to the first address that can be tried.
    fn connect(&mut self, id: u64, mut addresses: Vec<SocketAddr>) -> State {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "the name has no address");
        while !addresses.is_empty() {
            let address = addresses.remove(0);
            let started = start_connect(&address).and_then(|stream| {
                let interest = sys::EPOLLIN | sys::EPOLLOUT | sys::EPOLLRDHUP | sys::EPOLLET;
                register(&self.epoll, stream.as_raw_fd(), interest, id)?;
                Ok(stream)
            });
            match started {
                Ok(stream) => return State::Connecting(stream, addresses),
                Err(error) => last = error,
            }
        }
        self.failed.push(id);
        State::Failed(last)
    }

    pub fn wait(&mut self, timeout: Option<Duration>, ready: &mut Vec<ConnectionId>) {
        // epoll counts in milliseconds; round up so that timers never run early.
        let timeout = match timeout {
            _ if !self.failed.is_empty() => 0,
            Some(timeout) => {
                i32::try_from(timeout.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX)
            }
            None => -1,
        };
        let mut events = [sys::EpollEvent { events: 0, data: 0 }; 64];
        // SAFETY: `events` is valid for writing `events.len()` entries.
        let count = unsafe {
            sys::epoll_wait(
                self.epoll.as_raw_fd(),
                events.as_mut_ptr(),
                events.len() as i32,
                timeout,
            )
        };
        if count < 0 {
            let error = io::Error::last_os_error();
            // A signal interrupted the wait: the caller simply waits again.
            assert_eq!(error.raw_os_error(), Some(sys::EINTR), "epoll_wait failed: {error}");
        }
        for event in &events[..count.max(0) as usize] {
            let (flags, id) = (event.events, event.data);
            if id == WAKE {
                // Reset the counter so that the eventfd stops being readable.
                let _ = (&*self.wake).read(&mut [0; 8]);
                continue;
            }
            let Some(state) = self.connections.remove(&id) else { continue };
            let state = match state {
                State::Connecting(stream, rest)
                    if flags & (sys::EPOLLOUT | sys::EPOLLERR | sys::EPOLLHUP) != 0 =>
                {
                    match stream.take_error() {
                        Ok(None) => {
                            let _ = stream.set_nodelay(true);
                            State::Open(stream)
                        }
                        Ok(Some(error)) | Err(error) if rest.is_empty() => State::Failed(error),
                        _ => {
                            drop(stream);
                            self.connect(id, rest)
                        }
                    }
                }
                other => other,
            };
            if !matches!(state, State::Connecting(..)) {
                ready.push(ConnectionId(id));
            }
            self.connections.insert(id, state);
        }
        while let Ok((id, addresses)) = self.resolved.try_recv() {
            // The connection may have been closed while its name was resolved.
            if !matches!(self.connections.get(&id), Some(State::Resolving)) {
                continue;
            }
            let state = match addresses {
                Ok(addresses) => self.connect(id, addresses),
                Err(error) => {
                    self.failed.push(id);
                    State::Failed(error)
                }
            };
            self.connections.insert(id, state);
        }
        ready.extend(self.failed.drain(..).map(ConnectionId));
    }

    pub fn read(&mut self, id: ConnectionId, buffer: &mut [u8]) -> io::Result<usize> {
        match self.connections.get_mut(&id.0).ok_or_else(unknown_connection)? {
            State::Open(stream) => stream.read(buffer),
            State::Failed(error) => Err(duplicate(error)),
            State::Resolving | State::Connecting(..) => Err(io::ErrorKind::WouldBlock.into()),
        }
    }

    pub fn write(&mut self, id: ConnectionId, bytes: &[u8]) -> io::Result<usize> {
        match self.connections.get_mut(&id.0).ok_or_else(unknown_connection)? {
            State::Open(stream) => stream.write(bytes),
            State::Failed(error) => Err(duplicate(error)),
            State::Resolving | State::Connecting(..) => Err(io::ErrorKind::WouldBlock.into()),
        }
    }

    pub fn close(&mut self, id: ConnectionId) {
        // Closing a socket also removes it from the epoll set.
        self.connections.remove(&id.0);
    }
}

fn register(epoll: &OwnedFd, fd: i32, events: u32, data: u64) -> io::Result<()> {
    let mut event = sys::EpollEvent { events, data };
    // SAFETY: both descriptors are open, and `event` is valid for the call.
    let result = unsafe { sys::epoll_ctl(epoll.as_raw_fd(), sys::EPOLL_CTL_ADD, fd, &mut event) };
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Creates a non-blocking socket and starts connecting it to `address`.
fn start_connect(address: &SocketAddr) -> io::Result<TcpStream> {
    let domain = if address.is_ipv4() { sys::AF_INET } else { sys::AF_INET6 };
    let kind = sys::SOCK_STREAM | sys::SOCK_NONBLOCK | sys::SOCK_CLOEXEC;
    // SAFETY: the call only takes flags and returns a new descriptor or -1.
    let socket = owned(unsafe { sys::socket(domain, kind, 0) })?;
    let result = match address {
        SocketAddr::V4(v4) => {
            let raw = sys::SockaddrIn {
                family: sys::AF_INET as u16,
                port: v4.port().to_be_bytes(),
                address: v4.ip().octets(),
                zero: [0; 8],
            };
            // SAFETY: `raw` is a valid sockaddr_in of the length passed.
            unsafe {
                sys::connect(socket.as_raw_fd(), (&raw const raw).cast(), size_of_val(&raw) as u32)
            }
        }
        SocketAddr::V6(v6) => {
            let raw = sys::SockaddrIn6 {
                family: sys::AF_INET6 as u16,
                port: v6.port().to_be_bytes(),
                flow_info: v6.flowinfo(),
                address: v6.ip().octets(),
                scope_id: v6.scope_id(),
            };
            // SAFETY: `raw` is a valid sockaddr_in6 of the length passed.
            unsafe {
                sys::connect(socket.as_raw_fd(), (&raw const raw).cast(), size_of_val(&raw) as u32)
            }
        }
    };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(sys::EINPROGRESS) {
            return Err(error);
        }
    }
    Ok(TcpStream::from(socket))
}
