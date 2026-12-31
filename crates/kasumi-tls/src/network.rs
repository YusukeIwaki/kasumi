//! Connections on macOS and iOS: Network.framework.
//!
//! The operating system owns the connection, TLS included, and reports on a
//! dispatch queue. Those reports become notices to the reactor's thread, the
//! same shape as `threads.rs`.
//!
//! Network.framework takes its callbacks as blocks. They are built by hand
//! here (the block ABI is stable and documented by Clang), each capturing only
//! the number of its connection: a callback looks the connection up in
//! [`REGISTRY`] and does nothing if it has been closed, so no callback ever
//! holds a pointer whose lifetime it cannot know.

use std::collections::{HashMap, VecDeque};
use std::ffi::{CString, c_char, c_int, c_long, c_ulong, c_void};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryIter};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use crate::{ConnectionId, Security, duplicate, unknown_connection};

/// TLS happens inside the connection: the layer above must not add its own.
pub(crate) const SECURES: bool = true;

/// An object of Network.framework, Security.framework or libdispatch.
type Object = *mut c_void;

// nw_connection_state_t
const STATE_WAITING: c_int = 1;
const STATE_READY: c_int = 3;
const STATE_FAILED: c_int = 4;

// nw_error_domain_t
const DOMAIN_POSIX: c_int = 1;
const DOMAIN_DNS: c_int = 2;
const DOMAIN_TLS: c_int = 3;

// SecureTransport.h: the peer closed the connection, with or without a TLS goodbye.
const ERR_SSL_CLOSED_GRACEFUL: c_int = -9805;
const ERR_SSL_CLOSED_NO_NOTIFY: c_int = -9816;

// CFString.h
const UTF8: u32 = 0x0800_0100;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    static _nw_parameters_configure_protocol_default_configuration: Object;
    static _nw_parameters_configure_protocol_disable: Object;
    static _nw_content_context_default_message: Object;

    fn nw_endpoint_create_host(hostname: *const c_char, port: *const c_char) -> Object;
    fn nw_parameters_create_secure_tcp(configure_tls: Object, configure_tcp: Object) -> Object;
    fn nw_connection_create(endpoint: Object, parameters: Object) -> Object;
    fn nw_connection_set_queue(connection: Object, queue: Object);
    fn nw_connection_set_state_changed_handler(connection: Object, handler: *const Block);
    fn nw_connection_start(connection: Object);
    fn nw_connection_cancel(connection: Object);
    fn nw_connection_receive(
        connection: Object,
        minimum: u32,
        maximum: u32,
        completion: *const Block,
    );
    fn nw_connection_send(
        connection: Object,
        content: Object,
        context: Object,
        is_complete: bool,
        completion: *const Block,
    );
    fn nw_error_get_error_domain(error: Object) -> c_int;
    fn nw_error_get_error_code(error: Object) -> c_int;
    fn nw_tls_copy_sec_protocol_options(options: Object) -> Object;
    fn nw_release(object: Object);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn sec_protocol_options_set_verify_block(options: Object, verify: *const Block, queue: Object);
    fn sec_trust_copy_ref(trust: Object) -> Object;
    fn sec_release(object: Object);
    fn SecTrustEvaluateWithError(trust: Object, error: *mut Object) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Object);
    fn CFErrorCopyDescription(error: Object) -> Object;
    fn CFStringGetCString(string: Object, buffer: *mut c_char, size: c_long, encoding: u32)
    -> bool;
}

// sys/event.h
const EVFILT_TIMER: i16 = -7;
const EVFILT_USER: i16 = -10;
const EV_ADD: u16 = 0x1;
const EV_DELETE: u16 = 0x2;
const EV_ONESHOT: u16 = 0x10;
const EV_CLEAR: u16 = 0x20;
const NOTE_TRIGGER: u32 = 0x0100_0000;
const NOTE_USECONDS: u32 = 0x2;
/// Keeps the system from delaying the timer to save power.
const NOTE_CRITICAL: u32 = 0x20;

/// `struct kevent`
#[repr(C)]
struct Kevent {
    ident: usize,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: isize,
    udata: *mut c_void,
}

impl Kevent {
    fn new(ident: usize, filter: i16, flags: u16, fflags: u32, data: isize) -> Kevent {
        Kevent { ident, filter, flags, fflags, data, udata: ptr::null_mut() }
    }
}

/// `struct timespec`
#[repr(C)]
struct Timespec {
    seconds: c_long,
    nanoseconds: c_long,
}

// libdispatch, the blocks runtime and kqueue are part of libSystem.
unsafe extern "C" {
    static _NSConcreteStackBlock: [*const c_void; 32];

    fn kqueue() -> c_int;
    fn kevent(
        queue: c_int,
        changes: *const Kevent,
        change_count: c_int,
        events: *mut Kevent,
        event_count: c_int,
        timeout: *const Timespec,
    ) -> c_int;

    fn dispatch_queue_create(label: *const c_char, attributes: Object) -> Object;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> Object;
    fn dispatch_release(object: Object);
    fn dispatch_data_create(
        buffer: *const c_void,
        size: usize,
        queue: Object,
        destructor: Object,
    ) -> Object;
    fn dispatch_data_create_map(
        data: Object,
        buffer: *mut *const c_void,
        size: *mut usize,
    ) -> Object;
}

/// A block that captures the number of a connection
/// (Clang's "Block Implementation Specification").
///
/// It has no copy or dispose helpers: what it captures is a plain number, so
/// the copy the callee makes with `Block_copy` is complete.
#[repr(C)]
struct Block {
    isa: *const c_void,
    flags: c_int,
    reserved: c_int,
    /// `extern "C" fn(*const Block, ...)`, the parameters depending on the block.
    invoke: *const c_void,
    descriptor: *const Descriptor,
    connection: u64,
}

#[repr(C)]
struct Descriptor {
    reserved: c_ulong,
    size: c_ulong,
}

static DESCRIPTOR: Descriptor = Descriptor { reserved: 0, size: size_of::<Block>() as c_ulong };

impl Block {
    /// A block on the stack. Every function it is passed to copies it if it
    /// keeps it, so it only has to live for the duration of that call.
    fn new(invoke: *const c_void, connection: u64) -> Block {
        Block {
            isa: (&raw const _NSConcreteStackBlock).cast(),
            flags: 0,
            reserved: 0,
            invoke,
            descriptor: &DESCRIPTOR,
            connection,
        }
    }
}

/// `None`: a plain wake-up. `Some`: that connection has news.
type Notice = Option<u64>;

/// Where the reactor's thread sleeps: a kqueue with one user event, which
/// wakes it, and a timer for the timeout. The timer is a critical one:
/// otherwise macOS delays the timers of background processes by tens of
/// milliseconds, and a page's 10 ms interval runs at a third of its speed.
struct Sleep(OwnedFd);

/// The identifiers of the two events of the kqueue.
const WAKE: usize = 0;
const TIMEOUT: usize = 1;

impl Sleep {
    fn new() -> io::Result<Sleep> {
        let queue = unsafe { kqueue() };
        if queue < 0 {
            return Err(io::Error::last_os_error());
        }
        let sleep = Sleep(unsafe { OwnedFd::from_raw_fd(queue) });
        // EV_CLEAR: the event is over once it has been reported.
        sleep.change(&Kevent::new(WAKE, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0))?;
        Ok(sleep)
    }

    fn change(&self, change: &Kevent) -> io::Result<()> {
        let zero = Timespec { seconds: 0, nanoseconds: 0 };
        match unsafe { kevent(self.0.as_raw_fd(), change, 1, ptr::null_mut(), 0, &zero) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    fn wake(&self) {
        let _ = self.change(&Kevent::new(WAKE, EVFILT_USER, 0, NOTE_TRIGGER, 0));
    }

    /// Sleeps until woken or until `timeout` has passed.
    fn wait(&self, timeout: Option<Duration>) {
        if let Some(timeout) = timeout {
            let microseconds = timeout.as_micros().clamp(1, isize::MAX as u128) as isize;
            let timer = Kevent::new(
                TIMEOUT,
                EVFILT_TIMER,
                EV_ADD | EV_ONESHOT,
                NOTE_USECONDS | NOTE_CRITICAL,
                microseconds,
            );
            if self.change(&timer).is_err() {
                // Without a timer the sleep could be endless: do not sleep.
                return;
            }
        }
        let mut event = Kevent::new(0, 0, 0, 0, 0);
        // An interrupted wait returns early, which callers allow for.
        unsafe { kevent(self.0.as_raw_fd(), ptr::null(), 0, &mut event, 1, ptr::null()) };
        if timeout.is_some() && event.filter != EVFILT_TIMER {
            // Woken first: the timer must not go off during a later sleep.
            let _ = self.change(&Kevent::new(TIMEOUT, EVFILT_TIMER, EV_DELETE, 0, 0));
        }
    }
}

/// Delivers notices to the reactor's thread and wakes it.
#[derive(Clone)]
struct Notifier {
    notices: Sender<Notice>,
    sleep: Arc<Sleep>,
}

impl Notifier {
    fn send(&self, notice: Notice) {
        let _ = self.notices.send(notice);
        self.sleep.wake();
    }
}

#[derive(Clone)]
pub(crate) struct Waker(Notifier);

impl Waker {
    pub fn wake(&self) {
        self.0.send(None);
    }
}

/// What the callbacks and the reactor's thread share about one connection.
struct Shared {
    state: Mutex<State>,
    notify: Notifier,
}

struct State {
    /// The `nw_connection_t`. Only used while holding the lock and `closed` is false.
    connection: Object,
    /// Connected, and through the TLS handshake if there is one.
    ready: bool,
    /// Bytes read and not yet taken.
    received: VecDeque<u8>,
    /// The peer closed the connection.
    ended: bool,
    failure: Option<io::Error>,
    /// The reactor closed the connection and released it.
    closed: bool,
}

// The connection object may be used from any thread; the lock orders its use.
unsafe impl Send for State {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock only means another thread panicked; the data is still usable.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Every open connection of the process, by number. Callbacks find their
/// connection here.
static REGISTRY: OnceLock<Mutex<HashMap<u64, Arc<Shared>>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn registry() -> MutexGuard<'static, HashMap<u64, Arc<Shared>>> {
    lock(REGISTRY.get_or_init(Mutex::default))
}

fn find(connection: u64) -> Option<Arc<Shared>> {
    registry().get(&connection).cloned()
}

pub(crate) struct Reactor {
    notices: Receiver<Notice>,
    notify: Notifier,
    connections: HashMap<u64, Arc<Shared>>,
    /// The serial queue the callbacks of this reactor's connections run on.
    queue: Object,
}

// The queue may be used from any thread.
unsafe impl Send for Reactor {}

impl Reactor {
    pub fn new() -> io::Result<Reactor> {
        let (sender, notices) = mpsc::channel();
        let notify = Notifier { notices: sender, sleep: Arc::new(Sleep::new()?) };
        // A null attribute makes the queue serial: the callbacks of a
        // connection never overlap.
        let queue =
            unsafe { dispatch_queue_create(c"kasumi.connections".as_ptr(), ptr::null_mut()) };
        if queue.is_null() {
            return Err(io::Error::other("dispatch_queue_create failed"));
        }
        Ok(Reactor { notices, notify, connections: HashMap::new(), queue })
    }

    pub fn waker(&self) -> Waker {
        Waker(self.notify.clone())
    }

    pub fn open(&mut self, host: &str, port: u16, security: Security) -> ConnectionId {
        self.open_with_proxy(host, port, security, None)
    }

    pub fn open_with_proxy(
        &mut self,
        host: &str,
        port: u16,
        security: Security,
        proxy: Option<(&str, u16)>,
    ) -> ConnectionId {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                connection: ptr::null_mut(),
                ready: false,
                received: VecDeque::new(),
                ended: false,
                failure: None,
                closed: false,
            }),
            notify: self.notify.clone(),
        });
        self.connections.insert(id, Arc::clone(&shared));
        registry().insert(id, Arc::clone(&shared));

        let mut state = lock(&shared.state);
        match unsafe { connect(host, port, security, proxy, id, self.queue) } {
            Ok(connection) => state.connection = connection,
            Err(error) => {
                state.failure = Some(error);
                self.notify.send(Some(id));
            }
        }
        ConnectionId(id)
    }

    pub fn wait(&mut self, timeout: Option<Duration>, ready: &mut Vec<ConnectionId>) {
        // A notice that is already there makes the wake-up that came with it
        // stale; that only ends a later sleep early.
        if !self.take_notices(ready) {
            self.notify.sleep.wait(timeout);
            self.take_notices(ready);
        }
    }

    /// Moves the connections with news to `ready`. Returns whether there
    /// were any notices, plain wake-ups included.
    fn take_notices(&mut self, ready: &mut Vec<ConnectionId>) -> bool {
        let notices: TryIter<'_, Notice> = self.notices.try_iter();
        let mut any = false;
        for notice in notices {
            any = true;
            if let Some(id) = notice.filter(|id| self.connections.contains_key(id))
                && !ready.contains(&ConnectionId(id))
            {
                ready.push(ConnectionId(id));
            }
        }
        any
    }

    pub fn read(&mut self, id: ConnectionId, buffer: &mut [u8]) -> io::Result<usize> {
        let shared = self.connections.get(&id.0).ok_or_else(unknown_connection)?;
        let mut state = lock(&shared.state);
        if state.received.is_empty() {
            return match &state.failure {
                Some(error) => Err(duplicate(error)),
                None if state.ended => Ok(0),
                None => Err(io::ErrorKind::WouldBlock.into()),
            };
        }
        state.received.read(buffer)
    }

    /// Hands all of `bytes` to the operating system, which queues what the
    /// peer is not taking yet. A failure to send is reported by a later call.
    pub fn write(&mut self, id: ConnectionId, bytes: &[u8]) -> io::Result<usize> {
        let shared = self.connections.get(&id.0).ok_or_else(unknown_connection)?;
        let state = lock(&shared.state);
        if let Some(error) = &state.failure {
            return Err(duplicate(error));
        }
        if !state.ready {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let completion = Block::new(sent as *const c_void, id.0);
        unsafe {
            // A null destructor makes dispatch copy the bytes.
            let content = dispatch_data_create(
                bytes.as_ptr().cast(),
                bytes.len(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            nw_connection_send(
                state.connection,
                content,
                _nw_content_context_default_message,
                true,
                &completion,
            );
            dispatch_release(content);
        }
        Ok(bytes.len())
    }

    pub fn close(&mut self, id: ConnectionId) {
        registry().remove(&id.0);
        if let Some(shared) = self.connections.remove(&id.0) {
            let mut state = lock(&shared.state);
            state.closed = true;
            if !state.connection.is_null() {
                unsafe {
                    nw_connection_cancel(state.connection);
                    nw_release(state.connection);
                }
                state.connection = ptr::null_mut();
            }
        }
    }
}

impl Drop for Reactor {
    fn drop(&mut self) {
        let open: Vec<u64> = self.connections.keys().copied().collect();
        for id in open {
            self.close(ConnectionId(id));
        }
        unsafe { dispatch_release(self.queue) };
    }
}

/// Use a private context so the proxy only affects this connection. Resolve
/// the proxy APIs at runtime to keep direct connections working on systems
/// before macOS 14 / iOS 17. Never fall back to a direct connection on error.
unsafe fn configure_proxy(parameters: Object, name: &str, port: u16) -> io::Result<()> {
    unsafe extern "C" {
        fn dlsym(handle: Object, symbol: *const c_char) -> Object;
    }
    macro_rules! function {
        ($symbol:literal, $signature:ty) => {{
            let address = dlsym(-2isize as Object, $symbol.as_ptr()); // Darwin RTLD_DEFAULT
            if address.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "HTTP CONNECT is unavailable",
                ));
            }
            std::mem::transmute::<Object, $signature>(address)
        }};
    }
    let name = CString::new(name).map_err(|_| io::Error::other("invalid proxy host"))?;
    let port = CString::new(port.to_string()).unwrap();
    unsafe {
        let create = function!(
            c"nw_proxy_config_create_http_connect",
            unsafe extern "C" fn(Object, Object) -> Object
        );
        let failover =
            function!(c"nw_proxy_config_set_failover_allowed", unsafe extern "C" fn(Object, bool));
        let context =
            function!(c"nw_privacy_context_create", unsafe extern "C" fn(*const c_char) -> Object);
        let add = function!(c"nw_privacy_context_add_proxy", unsafe extern "C" fn(Object, Object));
        let apply =
            function!(c"nw_parameters_set_privacy_context", unsafe extern "C" fn(Object, Object));

        let endpoint = nw_endpoint_create_host(name.as_ptr(), port.as_ptr());
        if endpoint.is_null() {
            return Err(io::Error::other("invalid proxy endpoint"));
        }
        // Null TLS options: plain HTTP to the proxy, TLS to the destination.
        let proxy = create(endpoint, ptr::null_mut());
        nw_release(endpoint);
        if proxy.is_null() {
            return Err(io::Error::other("could not create HTTP proxy"));
        }
        let privacy = context(c"kasumi".as_ptr());
        if privacy.is_null() {
            nw_release(proxy);
            return Err(io::Error::other("could not create privacy context"));
        }
        failover(proxy, false);
        add(privacy, proxy);
        apply(parameters, privacy);
        nw_release(privacy);
        nw_release(proxy);
    }
    Ok(())
}

/// Creates and starts the connection numbered `id`.
unsafe fn connect(
    host: &str,
    port: u16,
    security: Security,
    proxy: Option<(&str, u16)>,
    id: u64,
    queue: Object,
) -> io::Result<Object> {
    let invalid = |_| io::Error::new(io::ErrorKind::InvalidInput, "the host name contains a NUL");
    let host = CString::new(host).map_err(invalid)?;
    let port = CString::new(port.to_string()).map_err(invalid)?;
    unsafe {
        let endpoint = nw_endpoint_create_host(host.as_ptr(), port.as_ptr());
        let tcp = _nw_parameters_configure_protocol_default_configuration;
        let parameters = match security {
            Security::Plain => {
                nw_parameters_create_secure_tcp(_nw_parameters_configure_protocol_disable, tcp)
            }
            Security::Tls { verify } => {
                let configure = match verify {
                    true => configure_verified_tls as *const c_void,
                    false => configure_unverified_tls as *const c_void,
                };
                // Called before nw_parameters_create_secure_tcp returns.
                let configure = Block::new(configure, id);
                nw_parameters_create_secure_tcp((&raw const configure).cast_mut().cast(), tcp)
            }
        };
        if endpoint.is_null() || parameters.is_null() {
            return Err(io::Error::other("Network.framework could not set up the connection"));
        }
        if let Some((name, port)) = proxy
            && let Err(error) = configure_proxy(parameters, name, port)
        {
            nw_release(endpoint);
            nw_release(parameters);
            return Err(error);
        }
        let connection = nw_connection_create(endpoint, parameters);
        nw_release(endpoint);
        nw_release(parameters);
        if connection.is_null() {
            return Err(io::Error::other("nw_connection_create failed"));
        }
        nw_connection_set_queue(connection, queue);
        let handler = Block::new(state_changed as *const c_void, id);
        nw_connection_set_state_changed_handler(connection, &handler);
        nw_connection_start(connection);
        Ok(connection)
    }
}

/// Asks for the next bytes of the connection. One request is outstanding at a
/// time; `received` asks again.
unsafe fn receive(connection: Object, id: u64) {
    let completion = Block::new(received as *const c_void, id);
    unsafe { nw_connection_receive(connection, 1, 64 * 1024, &completion) };
}

fn describe(error: Object) -> io::Error {
    let (domain, code) =
        unsafe { (nw_error_get_error_domain(error), nw_error_get_error_code(error)) };
    match domain {
        DOMAIN_POSIX => io::Error::from_raw_os_error(code),
        DOMAIN_DNS => {
            io::Error::other(format!("the host name could not be resolved (DNS error {code})"))
        }
        DOMAIN_TLS => io::Error::other(format!("TLS failed (error {code})")),
        _ => io::Error::other(format!("the connection failed (domain {domain}, error {code})")),
    }
}

/// Whether `error` only says that the peer closed a TLS connection. Servers
/// commonly do so without a TLS goodbye; that is the end of the data.
fn is_tls_close(error: Object) -> bool {
    let (domain, code) =
        unsafe { (nw_error_get_error_domain(error), nw_error_get_error_code(error)) };
    domain == DOMAIN_TLS && matches!(code, ERR_SSL_CLOSED_GRACEFUL | ERR_SSL_CLOSED_NO_NOTIFY)
}

/// `nw_connection_state_changed_handler_t`
unsafe extern "C" fn state_changed(block: *const Block, state: c_int, error: Object) {
    let id = unsafe { (*block).connection };
    let Some(shared) = find(id) else { return };
    let mut connection = lock(&shared.state);
    if connection.closed {
        return;
    }
    match state {
        STATE_READY => {
            connection.ready = true;
            unsafe { receive(connection.connection, id) };
        }
        // "Waiting" means the attempt failed and would be repeated when the
        // network changes: a refused connection ends up here. Nobody waits
        // for that; it is a failure.
        STATE_WAITING | STATE_FAILED => {
            // A rejected certificate has already left a better description.
            if connection.failure.is_none() {
                connection.failure = Some(match error.is_null() {
                    true => io::Error::other("the connection failed"),
                    false => describe(error),
                });
            }
            if state == STATE_WAITING {
                unsafe { nw_connection_cancel(connection.connection) };
            }
        }
        _ => return,
    }
    drop(connection);
    shared.notify.send(Some(id));
}

/// `nw_connection_receive_completion_t`
unsafe extern "C" fn received(
    block: *const Block,
    content: Object,
    _context: Object,
    is_complete: bool,
    error: Object,
) {
    let id = unsafe { (*block).connection };
    let Some(shared) = find(id) else { return };
    let mut connection = lock(&shared.state);
    if connection.closed {
        return;
    }
    if !content.is_null() {
        let (mut bytes, mut size) = (ptr::null(), 0);
        unsafe {
            // One contiguous copy of the data, which may be in several pieces.
            let map = dispatch_data_create_map(content, &mut bytes, &mut size);
            if !bytes.is_null() {
                connection.received.extend(std::slice::from_raw_parts(bytes.cast::<u8>(), size));
            }
            dispatch_release(map);
        }
    }
    if !error.is_null() && !is_tls_close(error) {
        if connection.failure.is_none() {
            connection.failure = Some(describe(error));
        }
    } else if is_complete || !error.is_null() {
        connection.ended = true;
    } else {
        unsafe { receive(connection.connection, id) };
    }
    drop(connection);
    shared.notify.send(Some(id));
}

/// `nw_connection_send_completion_t`
unsafe extern "C" fn sent(block: *const Block, error: Object) {
    if error.is_null() {
        return;
    }
    let id = unsafe { (*block).connection };
    let Some(shared) = find(id) else { return };
    let mut connection = lock(&shared.state);
    if connection.failure.is_none() {
        connection.failure = Some(describe(error));
    }
    drop(connection);
    shared.notify.send(Some(id));
}

/// `nw_parameters_configure_protocol_block_t` for TLS that checks the
/// server's certificate.
unsafe extern "C" fn configure_verified_tls(block: *const Block, options: Object) {
    unsafe { set_verify_block(options, verify_trust as *const c_void, (*block).connection) };
}

/// The same for TLS that accepts any certificate.
unsafe extern "C" fn configure_unverified_tls(block: *const Block, options: Object) {
    unsafe { set_verify_block(options, accept_any as *const c_void, (*block).connection) };
}

unsafe fn set_verify_block(options: Object, verify: *const c_void, id: u64) {
    let verify = Block::new(verify, id);
    unsafe {
        let security = nw_tls_copy_sec_protocol_options(options);
        // Evaluating trust may take a while, and must not hold up the
        // connections' queue.
        sec_protocol_options_set_verify_block(security, &verify, dispatch_get_global_queue(0, 0));
        sec_release(security);
    }
}

/// Calls a `sec_protocol_verify_complete_t`: a block taking a `bool`.
unsafe fn complete(completion: Object, accepted: bool) {
    unsafe {
        let invoke: unsafe extern "C" fn(Object, bool) =
            std::mem::transmute((*completion.cast::<Block>()).invoke);
        invoke(completion, accepted);
    }
}

/// `sec_protocol_verify_t`: any certificate will do.
unsafe extern "C" fn accept_any(
    _block: *const Block,
    _metadata: Object,
    _trust: Object,
    completion: Object,
) {
    unsafe { complete(completion, true) };
}

/// `sec_protocol_verify_t`: the certificate must be one the operating system
/// trusts for this host. The trust object comes with that policy; evaluating
/// it here, instead of leaving it to the default, keeps the reason for a
/// rejection.
unsafe extern "C" fn verify_trust(
    block: *const Block,
    _metadata: Object,
    trust: Object,
    completion: Object,
) {
    let id = unsafe { (*block).connection };
    let mut error = ptr::null_mut();
    let accepted = unsafe {
        let trust = sec_trust_copy_ref(trust);
        let accepted = SecTrustEvaluateWithError(trust, &mut error);
        CFRelease(trust);
        accepted
    };
    if !accepted {
        let reason = unsafe { error_description(error) };
        if let Some(shared) = find(id) {
            lock(&shared.state).failure = Some(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the server's certificate was not accepted: {reason}"),
            ));
        }
    }
    if !error.is_null() {
        unsafe { CFRelease(error) };
    }
    unsafe { complete(completion, accepted) };
}

/// The description of a `CFErrorRef`, which may be null.
unsafe fn error_description(error: Object) -> String {
    if error.is_null() {
        return "no reason given".into();
    }
    let mut buffer = [0u8; 512];
    unsafe {
        let description = CFErrorCopyDescription(error);
        let converted = CFStringGetCString(
            description,
            buffer.as_mut_ptr().cast(),
            buffer.len() as c_long,
            UTF8,
        );
        CFRelease(description);
        if !converted {
            return "no reason given".into();
        }
    }
    let length = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..length]).into_owned()
}
