//! TLS through the system's OpenSSL (Linux).
//!
//! OpenSSL never sees the socket: a [`Session`] is given the bytes that
//! arrived and hands back the bytes to send, through two in-memory BIOs. That
//! keeps it independent of how the connection is carried.

use std::ffi::{CStr, CString, c_char, c_int};
use std::io;
use std::net::IpAddr;
use std::ptr::{self, NonNull};

use crate::Progress;

mod sys {
    use std::ffi::{c_char, c_int, c_long, c_ulong, c_void};

    pub enum Method {}
    pub enum Context {}
    pub enum Ssl {}
    pub enum Bio {}
    pub enum BioMethod {}

    pub const SSL_VERIFY_NONE: c_int = 0;
    pub const SSL_VERIFY_PEER: c_int = 1;
    pub const SSL_ERROR_WANT_READ: c_int = 2;
    pub const SSL_ERROR_WANT_WRITE: c_int = 3;
    pub const SSL_ERROR_ZERO_RETURN: c_int = 6;
    pub const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_int = 55;
    pub const TLSEXT_NAMETYPE_HOST_NAME: c_long = 0;
    pub const X509_V_OK: c_long = 0;

    unsafe extern "C" {
        pub fn TLS_client_method() -> *const Method;
        pub fn SSL_CTX_new(method: *const Method) -> *mut Context;
        pub fn SSL_CTX_free(context: *mut Context);
        pub fn SSL_CTX_set_default_verify_paths(context: *mut Context) -> c_int;

        pub fn SSL_new(context: *mut Context) -> *mut Ssl;
        pub fn SSL_free(ssl: *mut Ssl);
        pub fn SSL_set_verify(ssl: *mut Ssl, mode: c_int, callback: *const c_void);
        pub fn SSL_set1_host(ssl: *mut Ssl, name: *const c_char) -> c_int;
        pub fn SSL_ctrl(ssl: *mut Ssl, command: c_int, larg: c_long, parg: *mut c_void) -> c_long;
        pub fn SSL_set_bio(ssl: *mut Ssl, read: *mut Bio, write: *mut Bio);
        pub fn SSL_set_connect_state(ssl: *mut Ssl);
        pub fn SSL_read(ssl: *mut Ssl, buffer: *mut c_void, length: c_int) -> c_int;
        pub fn SSL_write(ssl: *mut Ssl, buffer: *const c_void, length: c_int) -> c_int;
        pub fn SSL_get_error(ssl: *const Ssl, result: c_int) -> c_int;
        pub fn SSL_is_init_finished(ssl: *const Ssl) -> c_int;
        pub fn SSL_get_verify_result(ssl: *const Ssl) -> c_long;

        pub fn BIO_s_mem() -> *const BioMethod;
        pub fn BIO_new(method: *const BioMethod) -> *mut Bio;
        pub fn BIO_free(bio: *mut Bio) -> c_int;
        pub fn BIO_read(bio: *mut Bio, buffer: *mut c_void, length: c_int) -> c_int;
        pub fn BIO_write(bio: *mut Bio, buffer: *const c_void, length: c_int) -> c_int;

        pub fn X509_verify_cert_error_string(code: c_long) -> *const c_char;
        pub fn ERR_get_error() -> c_ulong;
        pub fn ERR_clear_error();
        pub fn ERR_error_string_n(code: c_ulong, buffer: *mut c_char, length: usize);
    }
}

/// The most recent error OpenSSL recorded on this thread.
fn last_error(what: &str) -> io::Error {
    let mut text = [0 as c_char; 256];
    // SAFETY: `text` is valid for writing its length, and OpenSSL terminates it.
    let reason = unsafe {
        sys::ERR_error_string_n(sys::ERR_get_error(), text.as_mut_ptr(), text.len());
        CStr::from_ptr(text.as_ptr()).to_string_lossy().into_owned()
    };
    io::Error::other(format!("{what}: {reason}"))
}

/// What sessions share: the settings and the certificates the system trusts.
pub(crate) struct Context(NonNull<sys::Context>);

// SAFETY: an SSL_CTX is not tied to the thread that created it. It moves with
// the reactor that owns it, and is only used by the thread that has the reactor.
unsafe impl Send for Context {}

impl Context {
    pub fn new() -> io::Result<Context> {
        // SAFETY: the method is a static object; SSL_CTX_new returns a new
        // object or null.
        let context = NonNull::new(unsafe { sys::SSL_CTX_new(sys::TLS_client_method()) })
            .ok_or_else(|| last_error("cannot set up TLS"))?;
        let context = Context(context);
        // SAFETY: the context is valid. Without trusted certificates, every
        // verification fails later, which is the right outcome.
        unsafe { sys::SSL_CTX_set_default_verify_paths(context.0.as_ptr()) };
        Ok(context)
    }

    /// A session with the server called `host`. With `verify`, the server
    /// must present a certificate for that name which the system trusts.
    pub fn session(&self, host: &str, verify: bool) -> io::Result<Session> {
        let name = CString::new(host)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid host name"))?;
        // SAFETY: the context is valid; SSL_new returns a new object or null.
        let ssl = NonNull::new(unsafe { sys::SSL_new(self.0.as_ptr()) })
            .ok_or_else(|| last_error("cannot start TLS"))?;
        // SAFETY: BIO_s_mem is a static object; BIO_new returns a new object or null.
        let (incoming, outgoing) =
            unsafe { (sys::BIO_new(sys::BIO_s_mem()), sys::BIO_new(sys::BIO_s_mem())) };
        if incoming.is_null() || outgoing.is_null() {
            // SAFETY: each pointer is null or a BIO that nothing else owns.
            unsafe {
                sys::BIO_free(incoming);
                sys::BIO_free(outgoing);
                sys::SSL_free(ssl.as_ptr());
            }
            return Err(last_error("cannot start TLS"));
        }
        // SAFETY: `ssl` and both BIOs are valid. SSL_set_bio passes ownership
        // of the BIOs to `ssl`, which frees them with itself; `name` outlives
        // the calls, which copy it.
        unsafe {
            sys::SSL_set_bio(ssl.as_ptr(), incoming, outgoing);
            sys::SSL_set_connect_state(ssl.as_ptr());
            let mode = if verify { sys::SSL_VERIFY_PEER } else { sys::SSL_VERIFY_NONE };
            sys::SSL_set_verify(ssl.as_ptr(), mode, ptr::null());
        }
        let session = Session { ssl, incoming, outgoing };
        // SAFETY: as above.
        let named = unsafe {
            // The certificate must be for this name or address.
            let checked = sys::SSL_set1_host(ssl.as_ptr(), name.as_ptr()) == 1;
            // RFC 6066 §3: the server name indication carries host names only.
            let indicated = host.parse::<IpAddr>().is_ok()
                || sys::SSL_ctrl(
                    ssl.as_ptr(),
                    sys::SSL_CTRL_SET_TLSEXT_HOSTNAME,
                    sys::TLSEXT_NAMETYPE_HOST_NAME,
                    name.as_ptr().cast_mut().cast(),
                ) == 1;
            checked && indicated
        };
        if named { Ok(session) } else { Err(last_error("cannot start TLS")) }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the context is valid and not used after this. Sessions made
        // from it hold their own reference.
        unsafe { sys::SSL_CTX_free(self.0.as_ptr()) };
    }
}

/// One TLS session, as a client.
pub(crate) struct Session {
    ssl: NonNull<sys::Ssl>,
    /// What arrived from the server. Owned by `ssl`.
    incoming: *mut sys::Bio,
    /// What is to be sent to the server. Owned by `ssl`.
    outgoing: *mut sys::Bio,
}

// SAFETY: as for `Context`.
unsafe impl Send for Session {}

impl Session {
    /// Whether the handshake is complete.
    pub fn established(&self) -> bool {
        // SAFETY: `ssl` is valid.
        unsafe { sys::SSL_is_init_finished(self.ssl.as_ptr()) == 1 }
    }

    /// Hands over bytes that arrived from the server.
    pub fn feed(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let length = c_int::try_from(bytes.len()).unwrap_or(c_int::MAX);
            // SAFETY: `incoming` lives as long as `ssl`, and `bytes` is valid
            // for reading `length` bytes. A memory BIO takes all of them.
            let taken = unsafe { sys::BIO_write(self.incoming, bytes.as_ptr().cast(), length) };
            if taken <= 0 {
                return; // Out of memory. The session fails on its next use.
            }
            bytes = &bytes[taken as usize..];
        }
    }

    /// Moves the bytes that are to be sent to the server to the end of `out`.
    pub fn take(&mut self, out: &mut Vec<u8>) {
        let mut buffer = [0; 16 * 1024];
        loop {
            // SAFETY: `outgoing` lives as long as `ssl`, and `buffer` is valid
            // for writing its length.
            let count = unsafe {
                sys::BIO_read(self.outgoing, buffer.as_mut_ptr().cast(), buffer.len() as c_int)
            };
            if count <= 0 {
                return;
            }
            out.extend_from_slice(&buffer[..count as usize]);
        }
    }

    /// Reads decrypted bytes.
    pub fn read(&mut self, buffer: &mut [u8]) -> io::Result<Progress> {
        let length = c_int::try_from(buffer.len()).unwrap_or(c_int::MAX);
        // SAFETY: `ssl` is valid, and `buffer` is valid for writing `length` bytes.
        let result = unsafe {
            sys::ERR_clear_error();
            sys::SSL_read(self.ssl.as_ptr(), buffer.as_mut_ptr().cast(), length)
        };
        self.progress(result)
    }

    /// Encrypts bytes for the server. Performs the handshake first.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<Progress> {
        let length = c_int::try_from(bytes.len()).unwrap_or(c_int::MAX);
        // SAFETY: `ssl` is valid, and `bytes` is valid for reading `length` bytes.
        let result = unsafe {
            sys::ERR_clear_error();
            sys::SSL_write(self.ssl.as_ptr(), bytes.as_ptr().cast(), length)
        };
        self.progress(result)
    }

    fn progress(&self, result: c_int) -> io::Result<Progress> {
        if result > 0 {
            return Ok(Progress::Done(result as usize));
        }
        // SAFETY: `ssl` is valid, and `result` is what its last call returned.
        match unsafe { sys::SSL_get_error(self.ssl.as_ptr(), result) } {
            // Memory BIOs never refuse a write, so both mean "feed me".
            sys::SSL_ERROR_WANT_READ | sys::SSL_ERROR_WANT_WRITE => Ok(Progress::Starved),
            sys::SSL_ERROR_ZERO_RETURN => Ok(Progress::Closed),
            _ => {
                // SAFETY: `ssl` is valid; the string returned is static.
                let verified = unsafe { sys::SSL_get_verify_result(self.ssl.as_ptr()) };
                if verified == sys::X509_V_OK {
                    return Err(last_error("TLS failed"));
                }
                let reason = unsafe {
                    CStr::from_ptr(sys::X509_verify_cert_error_string(verified)).to_string_lossy()
                };
                Err(io::Error::other(format!(
                    "the server's certificate was not accepted: {reason}"
                )))
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: `ssl` is valid and not used after this; it frees its BIOs.
        unsafe { sys::SSL_free(self.ssl.as_ptr()) };
    }
}
