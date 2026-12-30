//! Platforms whose TLS is not hooked up yet: no session can be started.

use std::io;

use crate::Progress;

pub(crate) struct Context;

impl Context {
    pub fn new() -> io::Result<Context> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "TLS is not available on this platform yet"))
    }

    pub fn session(&self, _host: &str, _verify: bool) -> io::Result<Session> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Never exists.
pub(crate) enum Session {}

impl Session {
    pub fn established(&self) -> bool {
        match *self {}
    }

    pub fn feed(&mut self, _bytes: &[u8]) {
        match *self {}
    }

    pub fn take(&mut self, _out: &mut Vec<u8>) {
        match *self {}
    }

    pub fn read(&mut self, _buffer: &mut [u8]) -> io::Result<Progress> {
        match *self {}
    }

    pub fn write(&mut self, _bytes: &[u8]) -> io::Result<Progress> {
        match *self {}
    }
}
