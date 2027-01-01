//! The kasumi browser engine.
//!
//! This crate is protocol-agnostic: it knows nothing about WebDriver BiDi, JSON
//! or sockets. Protocol adapters (`kasumi-bidi`, later a JNI / C ABI layer) drive
//! it only through [`Engine`] and observe it only through [`Event`].
//!
//! All engine state lives on one dedicated thread, which runs an event loop
//! and never waits for the network. [`Engine`] is a cheap, cloneable, `Send`
//! handle that talks to that thread over a channel.

mod a11y;
mod css;
mod dom;
mod html;
mod inflate;
mod js;
mod layout;
mod net;
pub use net::http::ProxyConfig;
mod frames;
mod history;
mod loader;
mod navigation;
mod paint;
mod runtime;
mod snapshot;
mod style;
mod user_agent;
mod workers;
pub use user_agent::user_agent;

use std::sync::{Arc, mpsc};
use std::time::SystemTime;

use kasumi_tls::Waker;

pub use a11y::{AxNode, AxProperty};
pub use js::Alignment;
pub(crate) use kasumi_js::{Context as JsContext, Global as JsGlobal, Returned as JsReturned};
pub use kasumi_js::{Exception as JsException, Value as JsValue};
pub use snapshot::Snapshot;

/// Opaque identifier of a top-level browsing context (a "tab").
pub type ContextId = String;

/// The size of the viewport every context lays out in, in CSS pixels.
pub const VIEWPORT: (usize, usize) = (1280, 1024);

/// How a node is scrolled into view.
#[derive(Clone, Copy, Debug)]
pub struct ScrollIntoView {
    /// Where the box ends up in the viewport, down and across the page.
    pub block: Alignment,
    pub inline: Alignment,
    /// Nothing moves if all of the box is in the viewport already.
    pub only_if_necessary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextInfo {
    pub id: ContextId,
    pub url: String,
    /// Identifies the context's current document and the globals of its
    /// scripts. A navigation replaces both, and the number with them. `None`:
    /// the context of an iframe whose document has not been needed yet, and
    /// so has not been loaded.
    pub realm: Option<u64>,
    /// The context whose document holds the iframe this context is for.
    /// `None` for a top-level context.
    pub parent: Option<ContextId>,
}

/// The outcome of [`Engine::call_helper`].
#[derive(Debug, Clone, PartialEq)]
pub struct HelperCall {
    /// The realm the helper ran in: [`ContextInfo::realm`] at that time.
    pub realm: u64,
    /// What the helper returned, or the exception it let through.
    pub outcome: std::result::Result<JsValue, JsException>,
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

/// A cookie.
#[derive(Debug, Clone, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// The host the cookie belongs to, or with `host_only` false, the domain
    /// whose hosts it all belongs to. Lowercase, without a leading dot.
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// Seconds since the epoch. `None`: until the engine ends.
    pub expires: Option<i64>,
}

/// The `SameSite` attribute of a cookie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
    /// No attribute: treated like `Lax`.
    Unspecified,
}

/// A change of a context's history that is not a navigation.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryInfo {
    pub context: ContextId,
    pub url: String,
    pub at: SystemTime,
}

/// Something the user does with the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerAction {
    /// Moves the pointer to a point of the viewport, in CSS pixels from its
    /// top left. The point need not be inside the viewport: what is in the
    /// document there is reached without scrolling to it.
    Move { x: f64, y: f64 },
    /// Moves the pointer by this much from where it is.
    MoveBy { x: f64, y: f64 },
    /// Presses a button (0: primary, 1: middle, 2: secondary).
    Down { button: u8 },
    /// Releases a button.
    Up { button: u8 },
    /// Turns the wheel by this many pixels over a point of the viewport. The
    /// pointer stays where it is.
    Wheel { x: f64, y: f64, delta_x: f64, delta_y: f64 },
}

/// Something the user does with the keyboard. `key` and `code` are the values
/// of the DOM's `KeyboardEvent`: `"a"` and `"KeyA"`, `"Enter"` and `"Enter"`.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyAction {
    Down { key: String, code: String },
    Up { key: String, code: String },
}

/// How far a navigation must have come before its caller is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NavigationWait {
    /// The navigation has started.
    Started,
    /// The document has been parsed (`DOMContentLoaded`).
    Interactive,
    /// The document and its resources have loaded (`load`).
    Complete,
}

/// Something that happened inside the engine, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    ContextCreated(ContextInfo),
    ContextDestroyed(ContextInfo),
    NavigationStarted(NavigationInfo),
    /// The context shows the document of the navigation from now on.
    NavigationCommitted(NavigationInfo),
    /// The context moved within its document: to a fragment, or to another
    /// entry of the history that belongs to the same document.
    FragmentNavigated(NavigationInfo),
    /// A script changed the history without navigating (`history.pushState`).
    HistoryUpdated(HistoryInfo),
    NavigationFailed(NavigationInfo),
    /// The navigation was given up before `load`, for another one.
    NavigationAborted(NavigationInfo),
    DomContentLoaded(NavigationInfo),
    Load(NavigationInfo),
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineError {
    NoSuchContext(ContextId),
    /// The string given to `navigate` is not a URL. Carries a human-readable reason.
    InvalidUrl(String),
    /// The document could not be fetched. Carries a human-readable reason.
    NavigationFailed(String),
    /// The navigation was given up: another one started, or the context closed.
    NavigationAborted,
    /// The history of the context does not reach that far.
    NoSuchHistoryEntry(i64),
    /// The cookie is not one that can be stored. Carries the reason.
    CookieRefused(String),
    /// The context's current document has no node with that number.
    NoSuchNode(u64),
    /// A point outside the document, or an element that is not laid out.
    OutOfBounds,
    /// The part of the page a screenshot was asked of is empty.
    NothingToCapture,
    /// The engine thread is gone.
    /// The document a script command was waiting in has been replaced by a navigation.
    DocumentUnloaded,
    Stopped,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::NoSuchContext(id) => write!(f, "no such browsing context: {id}"),
            EngineError::InvalidUrl(reason) => write!(f, "invalid URL: {reason}"),
            EngineError::NavigationFailed(reason) => write!(f, "navigation failed: {reason}"),
            EngineError::NavigationAborted => f.write_str("navigation aborted"),
            EngineError::NoSuchHistoryEntry(delta) => {
                write!(f, "the history has no entry {delta} steps from the current one")
            }
            EngineError::CookieRefused(reason) => write!(f, "the cookie was refused: {reason}"),
            EngineError::NoSuchNode(node) => write!(f, "no such node: {node}"),
            EngineError::OutOfBounds => f.write_str("the target is outside the document"),
            EngineError::DocumentUnloaded => {
                f.write_str("the document was unloaded before the script finished")
            }
            EngineError::NothingToCapture => f.write_str("the area to capture is empty"),
            EngineError::Stopped => f.write_str("engine has stopped"),
        }
    }
}

impl std::error::Error for EngineError {}

pub type Result<T> = std::result::Result<T, EngineError>;

/// The part of a page to take a screenshot of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Clip {
    /// A rectangle, in CSS pixels from the top left of the page.
    Area { x: f64, y: f64, width: f64, height: f64 },
    /// The box of the node with this number.
    Node(u64),
}

/// Handle to a running engine.
#[derive(Clone)]
pub struct Engine {
    link: Arc<Link>,
}

/// The way to the engine thread. The thread ends when the last handle is dropped.
struct Link {
    tx: mpsc::Sender<runtime::Request>,
    waker: Waker,
}

impl Drop for Link {
    fn drop(&mut self) {
        // Disconnect first, so that the thread finds the channel closed when it wakes.
        drop(std::mem::replace(&mut self.tx, mpsc::channel().0));
        self.waker.wake();
    }
}

/// Plain text shared by the input actions of one client, independent of the OS.
#[derive(Clone, Default)]
pub struct Clipboard(Arc<str>);

impl Engine {
    /// Starts the engine thread.
    pub fn start() -> Engine {
        let (tx, waker) = runtime::spawn();
        Engine { link: Arc::new(Link { tx, waker }) }
    }

    /// Calls `listener` with every [`Event`] from now on, on the engine thread,
    /// until it returns `false`. It must not block.
    pub fn subscribe(&self, listener: impl FnMut(&Event) -> bool + Send + 'static) {
        let _ = self.send(runtime::Request::Subscribe(Box::new(listener)));
    }

    /// Whether `https:` pages and resources load even when the server's
    /// certificate cannot be trusted. Off at the start. Applies to the
    /// connections opened from now on.
    pub fn accept_insecure_certificates(&self, accept: bool) {
        let _ = self.send(runtime::Request::AcceptInsecureCertificates(accept));
    }

    /// Routes subsequent HTTP and HTTPS requests through the selected proxies.
    pub fn set_proxy(&self, proxy: ProxyConfig) {
        let _ = self.send(runtime::Request::SetProxy(proxy));
    }

    pub fn create_context(&self) -> Result<ContextInfo> {
        self.call(runtime::Request::CreateContext)
    }

    pub fn close_context(&self, id: &str) -> Result<()> {
        self.call(|reply| runtime::Request::CloseContext(id.to_owned(), reply))?
    }

    /// Every context: each top-level one, followed by the contexts of the
    /// iframes below it, parents before children.
    pub fn contexts(&self) -> Result<Vec<ContextInfo>> {
        self.call(runtime::Request::Contexts)
    }

    /// One context.
    pub fn context(&self, id: &str) -> Result<ContextInfo> {
        let by = runtime::Lookup::Id(id.to_owned());
        self.call(|reply| runtime::Request::Context(by, reply))?
    }

    /// The context whose current document has this realm number.
    pub fn context_of_realm(&self, realm: u64) -> Result<ContextInfo> {
        self.call(|reply| runtime::Request::Context(runtime::Lookup::Realm(realm), reply))?
    }

    /// Starts navigating the context to `url` and returns at once. `done` is
    /// called on the engine thread when the navigation has come as far as
    /// `wait` asks for, or has failed. It must not block.
    pub fn navigate(
        &self,
        id: &str,
        url: &str,
        wait: NavigationWait,
        done: impl FnOnce(Result<NavigationInfo>) + Send + 'static,
    ) {
        let request =
            runtime::Request::Navigate(id.to_owned(), url.to_owned(), wait, Box::new(done));
        if let Err(runtime::Request::Navigate(.., done)) = self.send(request) {
            done(Err(EngineError::Stopped));
        }
    }

    /// Reloads the context's document. `done` is called as for [`navigate`].
    ///
    /// [`navigate`]: Engine::navigate
    pub fn reload(
        &self,
        id: &str,
        wait: NavigationWait,
        done: impl FnOnce(Result<NavigationInfo>) + Send + 'static,
    ) {
        let request = runtime::Request::Reload(id.to_owned(), wait, Box::new(done));
        if let Err(runtime::Request::Reload(.., done)) = self.send(request) {
            done(Err(EngineError::Stopped));
        }
    }

    /// Moves the context `delta` entries through its history (negative:
    /// back) and returns at once; the events tell how the move goes.
    pub fn traverse_history(&self, id: &str, delta: i64) -> Result<()> {
        self.call(|reply| runtime::Request::Traverse(id.to_owned(), delta, reply))?
    }

    /// Every cookie the engine holds, oldest first.
    pub fn cookies(&self) -> Result<Vec<Cookie>> {
        self.call(runtime::Request::Cookies)
    }

    /// Stores a cookie, in place of the one with its name, domain and path.
    pub fn set_cookie(&self, cookie: Cookie) -> Result<()> {
        self.call(|reply| runtime::Request::SetCookie(Box::new(cookie), reply))?
    }

    /// Deletes the cookies `matching` says yes to. It runs on the engine
    /// thread and must not block.
    pub fn delete_cookies(
        &self,
        matching: impl Fn(&Cookie) -> bool + Send + 'static,
    ) -> Result<()> {
        self.call(|reply| runtime::Request::DeleteCookies(Box::new(matching), reply))
    }

    /// The accessibility tree of the context's current document.
    pub fn accessibility_tree(&self, id: &str) -> Result<AxNode> {
        self.call(|reply| runtime::Request::AccessibilityTree(id.to_owned(), reply))?
    }

    /// The snapshot of the context's current document for an agent: its
    /// accessibility tree, pruned, with a ref on what can be acted on.
    pub fn snapshot(&self, id: &str) -> Result<Snapshot> {
        self.call(|reply| runtime::Request::Snapshot(id.to_owned(), reply))?
    }

    /// Performs mouse input in the context, in order: the element under the
    /// pointer receives the events of each press and release, and a click does
    /// what clicks do (focus, checkboxes, links). Stops at the first action
    /// that fails.
    pub fn pointer(&self, id: &str, actions: &[PointerAction]) -> Result<()> {
        self.call(|reply| runtime::Request::Pointer(id.to_owned(), actions.to_vec(), reply))?
    }

    /// Performs keyboard input in the context, in order: the focused element
    /// receives the events of each key, and keys do what they do (type into
    /// text fields, move the focus, click buttons, submit forms).
    pub fn keyboard(&self, id: &str, actions: &[KeyAction]) -> Result<()> {
        self.keyboard_with_clipboard(id, actions, &mut Clipboard::default())
    }

    /// Delivers keys with the client's private clipboard.
    pub fn keyboard_with_clipboard(
        &self,
        id: &str,
        actions: &[KeyAction],
        clipboard: &mut Clipboard,
    ) -> Result<()> {
        *clipboard = self.call(|reply| {
            runtime::Request::Keyboard(id.to_owned(), actions.to_vec(), clipboard.clone(), reply)
        })??;
        Ok(())
    }

    /// Releases the keys and mouse buttons that are down in the context.
    pub fn release_input(&self, id: &str) -> Result<()> {
        self.call(|reply| runtime::Request::ReleaseInput(id.to_owned(), reply))?
    }

    /// The point of the viewport at the middle of a node (given by the number
    /// scripts know it by): of its box, or of the first piece of an inline
    /// element.
    pub fn center(&self, id: &str, node: u64) -> Result<(f64, f64)> {
        self.call(|reply| runtime::Request::Center(id.to_owned(), node, reply))?
    }

    /// Scrolls the document so that a node (given by the number scripts know
    /// it by) is in the viewport.
    pub fn scroll_into_view(&self, id: &str, node: u64, how: ScrollIntoView) -> Result<()> {
        self.call(|reply| runtime::Request::ScrollIntoView(id.to_owned(), node, how, reply))?
    }

    /// A PNG of the context's viewport, where the document is scrolled to, or
    /// of the whole document (`document`), cut down to `clip` if one is
    /// given: a rectangle of that picture, or the box of a node.
    pub fn screenshot(&self, id: &str, document: bool, clip: Option<Clip>) -> Result<Vec<u8>> {
        self.call(|reply| runtime::Request::Screenshot(id.to_owned(), document, clip, reply))?
    }

    /// Runs a function of the embedder's inside the context's realm, where it
    /// can work with what cannot leave it: objects, nodes, what a script threw.
    /// This is how a protocol adapter turns script values into its own format
    /// without the engine knowing that format.
    ///
    /// `helper` is a script whose completion value is the function. It is
    /// evaluated once per realm, so the function can keep state there. It is
    /// called with the realm's number (as a string), `argument` and an empty
    /// string. With `script`, that classic script is evaluated first, and the
    /// function gets two more arguments: the script's completion value, or
    /// what it threw, and whether it threw.
    pub fn call_helper(
        &self,
        id: &str,
        helper: &'static str,
        argument: &str,
        script: Option<&str>,
    ) -> Result<HelperCall> {
        self.call(|reply| runtime::Request::CallHelper {
            context: id.to_owned(),
            helper,
            argument: argument.to_owned(),
            script: script.map(str::to_owned),
            later: false,
            reply: Box::new(move |outcome| {
                let _ = reply.send(outcome);
            }),
        })?
    }

    /// Like [`Engine::call_helper`], for a helper whose answer may depend on
    /// something that has not happened yet, such as a promise of the page.
    /// Returns at once; `done` is called on the engine thread, and must not
    /// block.
    ///
    /// In place of the empty string, the helper gets a token. It either
    /// answers by returning, as always, or returns `undefined` after calling
    /// `__kasumi.later(token, promise)`: its answer is then what the promise
    /// is fulfilled with. If the document is replaced or the context closed
    /// first, the outcome is an error.
    pub fn call_helper_later(
        &self,
        id: &str,
        helper: &'static str,
        argument: &str,
        script: Option<&str>,
        done: impl FnOnce(Result<HelperCall>) + Send + 'static,
    ) {
        let request = runtime::Request::CallHelper {
            context: id.to_owned(),
            helper,
            argument: argument.to_owned(),
            script: script.map(str::to_owned),
            later: true,
            reply: Box::new(done),
        };
        if let Err(runtime::Request::CallHelper { reply, .. }) = self.send(request) {
            reply(Err(EngineError::Stopped));
        }
    }

    /// Hands a request to the engine thread, or gives it back if the thread is gone.
    fn send(&self, request: runtime::Request) -> std::result::Result<(), runtime::Request> {
        self.link.tx.send(request).map_err(|unsent| unsent.0)?;
        self.link.waker.wake();
        Ok(())
    }

    /// Sends a request and waits for its answer.
    fn call<T>(&self, request: impl FnOnce(mpsc::Sender<T>) -> runtime::Request) -> Result<T> {
        let (reply, response) = mpsc::channel();
        self.send(request(reply)).map_err(|_| EngineError::Stopped)?;
        response.recv().map_err(|_| EngineError::Stopped)
    }
}
