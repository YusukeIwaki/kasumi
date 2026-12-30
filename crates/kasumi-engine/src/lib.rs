//! The kasumi browser engine.
//!
//! This crate is protocol-agnostic: it knows nothing about WebDriver BiDi, JSON
//! or sockets. Protocol adapters (`kasumi-bidi`, later a JNI / C ABI layer) drive
//! it only through [`Engine`] and observe it only through [`Event`].
//!
//! All engine state lives on one dedicated thread. [`Engine`] is a cheap,
//! cloneable, `Send` handle that talks to that thread over a channel.

mod a11y;
mod css;
mod dom;
mod html;
mod inflate;
mod js;
mod layout;
mod net;
mod paint;
mod runtime;
mod style;

use std::sync::mpsc;
use std::time::SystemTime;

pub use a11y::{AxNode, AxProperty};
pub use kasumi_js::{Exception as JsException, Value as JsValue};

/// Opaque identifier of a top-level browsing context (a "tab").
pub type ContextId = String;

/// The size of the viewport every context lays out in, in CSS pixels.
pub const VIEWPORT: (usize, usize) = (1280, 1024);

#[derive(Debug, Clone, PartialEq)]
pub struct ContextInfo {
    pub id: ContextId,
    pub url: String,
}

/// One navigation of a browsing context, at one point of its progress.
#[derive(Debug, Clone, PartialEq)]
pub struct NavigationInfo {
    pub context: ContextId,
    /// Opaque identifier of the navigation; the same for all of its events.
    pub navigation: String,
    pub url: String,
    pub at: SystemTime,
}

/// Something that happened inside the engine, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    ContextCreated(ContextInfo),
    ContextDestroyed(ContextInfo),
    NavigationStarted(NavigationInfo),
    NavigationFailed(NavigationInfo),
    DomContentLoaded(NavigationInfo),
    Load(NavigationInfo),
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineError {
    NoSuchContext(ContextId),
    /// The document could not be fetched. Carries a human-readable reason.
    NavigationFailed(String),
    /// The engine thread is gone.
    Stopped,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::NoSuchContext(id) => write!(f, "no such browsing context: {id}"),
            EngineError::NavigationFailed(reason) => write!(f, "navigation failed: {reason}"),
            EngineError::Stopped => f.write_str("engine has stopped"),
        }
    }
}

impl std::error::Error for EngineError {}

pub type Result<T> = std::result::Result<T, EngineError>;

/// Handle to a running engine.
#[derive(Clone)]
pub struct Engine {
    tx: mpsc::Sender<runtime::Request>,
}

impl Engine {
    /// Starts the engine thread.
    pub fn start() -> Engine {
        Engine { tx: runtime::spawn() }
    }

    /// Returns a stream of every [`Event`] from now on.
    pub fn subscribe(&self) -> mpsc::Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        let _ = self.tx.send(runtime::Request::Subscribe(tx));
        rx
    }

    pub fn create_context(&self) -> Result<ContextInfo> {
        self.call(runtime::Request::CreateContext)
    }

    pub fn close_context(&self, id: &str) -> Result<()> {
        self.call(|reply| runtime::Request::CloseContext(id.to_owned(), reply))?
    }

    pub fn contexts(&self) -> Result<Vec<ContextInfo>> {
        self.call(runtime::Request::Contexts)
    }

    /// Navigates the context to `url` and returns once the document has loaded.
    pub fn navigate(&self, id: &str, url: &str) -> Result<NavigationInfo> {
        self.call(|reply| runtime::Request::Navigate(id.to_owned(), url.to_owned(), reply))?
    }

    /// The accessibility tree of the context's current document.
    pub fn accessibility_tree(&self, id: &str) -> Result<AxNode> {
        self.call(|reply| runtime::Request::AccessibilityTree(id.to_owned(), reply))?
    }

    /// A PNG of the context's viewport.
    pub fn screenshot(&self, id: &str) -> Result<Vec<u8>> {
        self.call(|reply| runtime::Request::Screenshot(id.to_owned(), reply))?
    }

    /// Evaluates a classic script in the context's realm. A thrown exception is
    /// the inner `Err`.
    pub fn evaluate(
        &self,
        id: &str,
        source: &str,
    ) -> Result<std::result::Result<JsValue, JsException>> {
        self.call(|reply| runtime::Request::Evaluate(id.to_owned(), source.to_owned(), reply))?
    }

    fn call<T>(&self, request: impl FnOnce(mpsc::Sender<T>) -> runtime::Request) -> Result<T> {
        let (reply, response) = mpsc::channel();
        self.tx.send(request(reply)).map_err(|_| EngineError::Stopped)?;
        response.recv().map_err(|_| EngineError::Stopped)
    }
}
