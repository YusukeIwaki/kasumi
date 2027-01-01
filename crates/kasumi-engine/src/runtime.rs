//! The engine thread: owns every browsing context and runs the event loop.
//!
//! Nothing here waits for the network. A request is started, and the loop
//! comes back to whatever it was for when the response has arrived, so one
//! slow server never holds up another context.

use std::cell::RefCell;

use crate::{JsContext, JsGlobal, JsReturned};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use kasumi_tls::{Reactor, Waker};

use crate::dom::{Document, NodeData, NodeId};
use crate::js::storage::WebStorage;
use crate::js::{self, HistoryView, Move, Stylesheet, Window};
use crate::net::cookie::{self, Jar};
use crate::net::encoding;
use crate::net::fetch::{Allowance, Exposure, Fetch, Mode, Redirect};
use crate::net::http::{Client, Part, RequestId, Response};
use crate::net::site;
use crate::net::url::{self, Url, UrlError};
use crate::style::AuthorStyles;
use crate::{
    AxNode, ContextId, ContextInfo, Cookie, EngineError, Event, HelperCall, HistoryInfo, JsValue,
    KeyAction, NavigationInfo, NavigationWait, PointerAction, Result, Snapshot, a11y, html, layout,
    paint, snapshot,
};

/// Receives every event. Returns `false` once it is no longer interested.
pub(crate) type Listener = Box<dyn FnMut(&Event) -> bool + Send>;

pub(crate) type NavigationReply = Box<dyn FnOnce(Result<NavigationInfo>) + Send>;

pub(crate) enum Request {
    Subscribe(Listener),
    AcceptInsecureCertificates(bool),
    SetProxy(crate::ProxyConfig),
    CreateContext(Sender<ContextInfo>),
    CloseContext(ContextId, Sender<Result<()>>),
    Contexts(Sender<Vec<ContextInfo>>),
    Context(Lookup, Sender<Result<ContextInfo>>),
    Navigate(ContextId, String, NavigationWait, NavigationReply),
    Reload(ContextId, NavigationWait, NavigationReply),
    Traverse(ContextId, i64, Sender<Result<()>>),
    Cookies(Sender<Vec<Cookie>>),
    SetCookie(Box<Cookie>, Sender<Result<()>>),
    DeleteCookies(Box<dyn Fn(&Cookie) -> bool + Send>, Sender<()>),
    AccessibilityTree(ContextId, Sender<Result<AxNode>>),
    Snapshot(ContextId, Sender<Result<Snapshot>>),
    Screenshot(ContextId, bool, Option<crate::Clip>, Sender<Result<Vec<u8>>>),
    Pointer(ContextId, Vec<PointerAction>, Sender<Result<()>>),
    Keyboard(ContextId, Vec<KeyAction>, crate::Clipboard, Sender<Result<crate::Clipboard>>),
    ReleaseInput(ContextId, Sender<Result<()>>),
    Center(ContextId, u64, Sender<Result<(f64, f64)>>),
    ScrollIntoView(ContextId, u64, crate::ScrollIntoView, Sender<Result<()>>),
    CallHelper {
        context: ContextId,
        helper: &'static str,
        argument: String,
        script: Option<String>,
        /// Whether the helper may answer later (`Engine::call_helper_later`).
        later: bool,
        reply: HelperReply,
    },
}

type HelperReply = Box<dyn FnOnce(Result<HelperCall>) + Send>;

/// What goes with the request for a document when a link or a form of
/// another document leads there.
struct Sent {
    /// The origin of that document, serialized.
    origin: String,
    /// Its URL.
    referrer: Url,
    /// The form's data, if it is posted.
    post: Option<js::Post>,
    /// The user set the navigation off.
    user: bool,
}

/// What a request is for, as servers are told (`Sec-Fetch-Dest`).
#[derive(Clone, Copy, PartialEq)]
enum Dest {
    Document,
    Iframe,
    Script,
    Style,
    Worker,
    /// A request of a script.
    Empty,
}

/// How far a URL is from the document that asks for it (`Sec-Fetch-Site`).
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Distance {
    SameOrigin,
    SameSite,
    CrossSite,
}

/// On whose behalf a request is made. This decides which cookies go with
/// it and what the `Sec-Fetch-*` headers say (Fetch Metadata Request Headers).
#[derive(Clone)]
struct Asker {
    /// The document that makes the request. `None`: the user does.
    document: Option<Url>,
    /// The site of the top-level document that the response is for. `None`:
    /// the response is to be the top-level document itself.
    top: Option<String>,
    dest: Dest,
    /// `Sec-Fetch-Mode`.
    mode: &'static str,
    /// Whether cookies go with the request and are taken from the response.
    credentials: bool,
    /// The user set a navigation off.
    user: bool,
    /// The farthest the request has been from the document: redirects count.
    farthest: Distance,
}

impl Asker {
    /// A navigation of a context to a document. `top`: the site of the
    /// top-level document, when the context is an iframe's.
    fn navigation(document: Option<Url>, top: Option<String>, user: bool) -> Asker {
        let dest = if top.is_some() { Dest::Iframe } else { Dest::Document };
        let farthest = Distance::SameOrigin;
        Asker { document, top, dest, mode: "navigate", credentials: true, user, farthest }
    }

    /// A request for something the page's document needs.
    fn resource(window: &Window, dest: Dest, mode: &'static str) -> Asker {
        Asker {
            document: window.url.clone(),
            top: Some(window.top_site()),
            dest,
            mode,
            credentials: true,
            user: false,
            farthest: Distance::SameOrigin,
        }
    }

    /// How a request to `url` relates to the top-level document, as the
    /// `SameSite` attribute of cookies sees it.
    fn cookie_context(&self, method: &str, url: &Url) -> cookie::Context {
        let same = |document: &Url| site::of(document) == site::of(url);
        match (&self.top, &self.document) {
            (None, None) => cookie::Context::SameSite,
            (None, Some(document)) if same(document) => cookie::Context::SameSite,
            (None, Some(_)) if matches!(method, "GET" | "HEAD") => cookie::Context::LaxNavigation,
            (None, Some(_)) => cookie::Context::UnsafeNavigation,
            (Some(top), document) => {
                let within = site::of(url) == *top && document.as_ref().is_none_or(same);
                if within { cookie::Context::SameSite } else { cookie::Context::CrossSite }
            }
        }
    }

    /// Adds what the request to `url` carries on behalf of the asker: its
    /// cookies and, to where they can be trusted to arrive, `Sec-Fetch-*`.
    fn sign(
        &mut self,
        jar: &RefCell<Jar>,
        method: &str,
        url: &Url,
        headers: &mut Vec<(String, String)>,
    ) {
        if let Some(document) = &self.document {
            let distance = if document.origin() == url.origin() {
                Distance::SameOrigin
            } else if site::of(document) == site::of(url) {
                Distance::SameSite
            } else {
                Distance::CrossSite
            };
            if distance > self.farthest {
                self.farthest = distance;
            }
        }
        let mut add = |name: &str, value: &str| headers.push((name.to_owned(), value.to_owned()));
        if site::is_trustworthy(url) {
            add(
                "Sec-Fetch-Site",
                match (&self.document, self.farthest) {
                    (None, _) => "none",
                    (_, Distance::SameOrigin) => "same-origin",
                    (_, Distance::SameSite) => "same-site",
                    (_, Distance::CrossSite) => "cross-site",
                },
            );
            add("Sec-Fetch-Mode", self.mode);
            if self.user && matches!(self.dest, Dest::Document | Dest::Iframe) {
                add("Sec-Fetch-User", "?1");
            }
            add(
                "Sec-Fetch-Dest",
                match self.dest {
                    Dest::Document => "document",
                    Dest::Iframe => "iframe",
                    Dest::Script => "script",
                    Dest::Style => "style",
                    Dest::Worker => "worker",
                    Dest::Empty => "empty",
                },
            );
        }
        if self.credentials {
            let context = self.cookie_context(method, url);
            if let Some(cookies) = jar.borrow_mut().header(url, context, cookie::now()) {
                add("Cookie", &cookies);
            }
        }
    }

    /// Takes in the cookies a response from `url` sets.
    fn receive(&self, jar: &RefCell<Jar>, method: &str, url: &Url, response: &Response) {
        if !self.credentials {
            return;
        }
        // The response to a top-level navigation may set any cookie.
        let context = match self.top {
            None => cookie::Context::SameSite,
            Some(_) => self.cookie_context(method, url),
        };
        for (name, value) in &response.headers {
            if name == "set-cookie" {
                jar.borrow_mut().receive(url, value, true, context, cookie::now());
            }
        }
    }
}

/// Sends a request on behalf of `asker`. Every request of the engine starts
/// here.
fn dispatch(
    client: &mut Client,
    jar: &RefCell<Jar>,
    asker: &mut Asker,
    method: &str,
    url: &Url,
    mut headers: Vec<(String, String)>,
    body: &[u8],
) -> RequestId {
    asker.sign(jar, method, url, &mut headers);
    client.request(method, url, &headers, body)
}

/// The headers of a GET request for a document or one of its resources.
fn plain() -> Vec<(String, String)> {
    vec![("Accept".to_owned(), DOCUMENT_ACCEPT.to_owned())]
}

impl Sent {
    /// The request for `url`: its method, headers and body.
    fn request(&self, url: &Url) -> (&'static str, Vec<(String, String)>, &[u8]) {
        let mut headers = vec![("Accept".to_owned(), DOCUMENT_ACCEPT.to_owned())];
        if let Some(post) = &self.post {
            headers.push(("Content-Type".to_owned(), post.content_type.clone()));
            headers.push(("Origin".to_owned(), self.origin.clone()));
        }
        // The default policy, strict-origin-when-cross-origin.
        if !self.referrer.secure() || url.secure() {
            let referer = match url.origin() == self.referrer.origin() {
                true => self.referrer.without_fragment().to_owned(),
                false => format!("{}/", self.referrer.origin()),
            };
            headers.push(("Referer".to_owned(), referer));
        }
        match &self.post {
            Some(post) => ("POST", headers, &post.body),
            None => ("GET", headers, &[]),
        }
    }
}

const DOCUMENT_ACCEPT: &str = "text/html,application/xhtml+xml,*/*;q=0.8";

/// A request that is under way.
struct Load {
    context: ContextId,
    purpose: Purpose,
    /// What was asked for last: after a redirect, where it led.
    url: Url,
    /// Its method. After a redirect it may be another than at first.
    method: String,
    /// How many redirects have been followed.
    redirects: u8,
    asker: Asker,
    /// Of a response that arrives in parts: the script has its head, and
    /// whether it gets to see the body.
    headed: Option<bool>,
}

impl Load {
    fn new(context: ContextId, purpose: Purpose, url: Url, method: &str, asker: Asker) -> Load {
        Load { context, purpose, url, method: method.to_owned(), redirects: 0, asker, headed: None }
    }
}

/// Fetch §4.4 step 5: more redirects than this is an error.
const MOST_REDIRECTS: u8 = 20;

/// A helper call whose answer is still to come.
struct PendingAnswer {
    context: ContextId,
    realm: u64,
    reply: HelperReply,
}

/// How to name one context.
pub(crate) enum Lookup {
    Id(ContextId),
    Realm(u64),
}

impl Request {
    /// The context the request is for, if it is for one.
    fn context(&self) -> Option<&str> {
        match self {
            Request::Subscribe(_)
            | Request::AcceptInsecureCertificates(_)
            | Request::SetProxy(_)
            | Request::CreateContext(_)
            | Request::Contexts(_)
            | Request::Cookies(_)
            | Request::SetCookie(..)
            | Request::DeleteCookies(..)
            | Request::Context(..) => None,
            Request::CloseContext(id, _)
            | Request::Navigate(id, ..)
            | Request::Reload(id, ..)
            | Request::Traverse(id, ..)
            | Request::AccessibilityTree(id, _)
            | Request::Snapshot(id, _)
            | Request::Screenshot(id, ..)
            | Request::Pointer(id, ..)
            | Request::Keyboard(id, ..)
            | Request::ReleaseInput(id, _)
            | Request::Center(id, ..)
            | Request::ScrollIntoView(id, ..)
            | Request::CallHelper { context: id, .. } => Some(id),
        }
    }
}

struct BrowsingContext {
    info: ContextInfo,
    js: JsContext,
    /// Shared with the host function of `js`. Never borrowed while script runs.
    window: Rc<RefCell<Window>>,
    /// The navigation under way, from its start until `load`.
    navigation: Option<Navigation>,
    history: History,
    /// Where the mouse pointer is, and which of its buttons are down.
    pointer: (f64, f64),
    buttons: Vec<u8>,
    /// The keys that are down, as (key, code), in the order they went down.
    keys: Vec<(String, String)>,
    /// The iframe element, in the parent's document, that this context is for.
    element: Option<NodeId>,
    /// The document of the iframe is being loaded because a request needed
    /// it. Requests for the context wait until it has.
    waking: bool,
    /// Until when the document counts as attended: a request for it came
    /// recently, or it has just loaded. After that its timers are thinned out.
    attended_until: Instant,
    /// Set when this is not a browsing context but the realm of a worker
    /// (see [`Worker`]).
    worker: Option<Worker>,
}

/// A dedicated worker (HTML §10.2): a realm without a document, on the
/// engine thread like the realm that made it. It is kept among the browsing
/// contexts for what it shares with them (requests, timers), and is never
/// shown as one.
struct Worker {
    /// The context whose document made the worker, and the realm of that
    /// document: the worker ends with it.
    owner: ContextId,
    owner_realm: Option<u64>,
    /// What the owner knows the worker by.
    number: u32,
    /// The script has not arrived yet. Messages wait in `inbox` until it has run.
    loading: bool,
    inbox: VecDeque<String>,
}

/// The context of an iframe whose document has not been needed yet. It costs
/// nothing but this entry: no realm, no request.
struct Frame {
    id: ContextId,
    parent: ContextId,
    /// The iframe element in the parent's document.
    element: NodeId,
}

/// What an iframe shows (HTML §4.8.5 "process the iframe attributes").
enum FrameSource {
    Url(Url),
    /// The `srcdoc` attribute.
    Inline(String),
    Blank,
}

impl FrameSource {
    fn of(parent: &Window, element: NodeId) -> FrameSource {
        let Some(iframe) = parent.document.element(element) else { return FrameSource::Blank };
        if let Some(source) = iframe.attribute("srcdoc") {
            return FrameSource::Inline(source.to_owned());
        }
        let source = iframe.attribute("src").filter(|source| !source.trim().is_empty());
        match source.map(|source| url::parse_fetchable(source, parent.url.as_ref())) {
            Some(Ok(target)) => FrameSource::Url(target),
            _ => FrameSource::Blank,
        }
    }

    fn url(&self) -> String {
        match self {
            FrameSource::Url(target) => target.href.clone(),
            FrameSource::Inline(_) => "about:srcdoc".into(),
            FrameSource::Blank => "about:blank".into(),
        }
    }
}

/// The session history of a context (HTML §7.4.1): the documents it has
/// shown, and the entries scripts have added to them. A document is not kept
/// when the context leaves it; going back fetches it again.
struct History {
    entries: Vec<Entry>,
    /// The entry the context shows.
    index: usize,
}

struct Entry {
    position: js::Position,
    /// `None`: about:blank.
    url: Option<Url>,
    /// What `history.pushState` stored, as the prelude serialized it.
    state: Option<String>,
    /// Entries with the same number belong to one document: moving between
    /// them loads nothing.
    document: u64,
}

impl Entry {
    fn href(&self) -> String {
        self.url.as_ref().map_or("about:blank".to_owned(), |url| url.href.clone())
    }
}

impl History {
    fn current(&self) -> &Entry {
        &self.entries[self.index]
    }

    /// Adds an entry after the current one, in place of what was ahead.
    fn push(&mut self, entry: Entry) {
        self.entries.truncate(self.index + 1);
        self.entries.push(entry);
        self.index += 1;
    }

    fn view(&self) -> HistoryView {
        HistoryView {
            index: self.index,
            length: self.entries.len(),
            manual: self.current().position.manual,
            state: self.current().state.clone(),
        }
    }
}

/// What a navigation does to the history when its document arrives.
#[derive(Clone, Copy, PartialEq)]
enum Handling {
    /// A new entry after the current one.
    Push,
    /// The new document takes the place of the current entry.
    Replace,
    /// The document is fetched again for the entry at this position, which
    /// keeps its state: going back or forward, or reloading.
    Traverse(usize),
}

/// Where a navigation leads.
enum Target {
    Fetch(Url),
    /// A link or a form of the context's document leads to the URL.
    Follow(Url, Box<Sent>),
    /// A document that is at hand: `about:blank`, or an iframe's `srcdoc`.
    /// `base`: what its relative URLs are resolved against.
    Inline {
        url: String,
        base: Option<Url>,
        source: String,
    },
}

impl BrowsingContext {
    /// Replaces the document, and with it the realm.
    fn show(&mut self, window: Window, realm_id: u64) {
        self.window = Rc::new(RefCell::new(window));
        self.js = realm(&self.window);
        self.info.realm = Some(realm_id);
    }

    fn evaluate(&mut self, code: &str) {
        if let Err(exception) = self.js.evaluate(code) {
            js::report(&exception);
        }
    }

    /// Runs the code of a script element (HTML §4.12.1.1 execute the script
    /// element): while it runs, it is the document's current script.
    fn run_script(&mut self, script: NodeId, code: &str, url: &str, line: i32) {
        self.fire("setCurrentScript", &script.index().to_string());
        if let Err(exception) = self.js.evaluate_reporting(code, Some(url), line, REPORTER) {
            js::report(&exception);
        }
        self.fire("setCurrentScript", "null");
    }

    /// Regular expressions are evaluated in the realm only for documents with patterns.
    fn sync_patterns(&mut self) {
        let patterns = {
            let window = self.window.borrow();
            let document = &window.document;
            document.elements().into_iter().any(|node| {
                document
                    .element(node)
                    .is_some_and(|e| e.is_html("input") && e.attribute("pattern").is_some())
            })
        };
        if patterns {
            self.fire("syncPatterns", "");
        }
    }

    /// Calls a function of the prelude's engine interface.
    fn fire(&mut self, function: &str, arguments: &str) {
        self.evaluate(&format!("__kasumi.{function}({arguments})"));
    }
}

/// The operations of the host function that answer with the window of
/// another document (`None`: another operation). `own`: the global object of `window`.
fn frame_operation(
    window: &Rc<RefCell<Window>>,
    own: &JsGlobal,
    arguments: &[JsValue],
) -> Option<std::result::Result<JsReturned, String>> {
    let Some(JsValue::String(operation)) = arguments.first() else { return None };
    let null = || Some(Ok(JsReturned::Value(JsValue::Null)));
    match operation.as_str() {
        // HTML §7.3.1 `window.parent`, when scripts may reach it.
        "parentWindow" => match &window.try_borrow().ok()?.embedder {
            Some((global, _)) => Some(Ok(JsReturned::Global(global.clone()))),
            None => null(),
        },
        // HTML §4.8.5 `iframe.contentWindow`.
        "frameWindow" => {
            let Some(JsValue::Number(index)) = arguments.get(1) else { return null() };
            let element = NodeId::from_index(*index as usize);
            let child = {
                let mut parent = window.try_borrow_mut().ok()?;
                let document = &parent.document;
                // An iframe that is not in the document has no window.
                if !document.contains(element)
                    || !document.is_element(element, "iframe")
                    || !document.is_inclusive_ancestor(Document::ROOT, element)
                {
                    parent.frame_globals.remove(&element);
                    return null();
                }
                if let Some(global) = parent.frame_globals.get(&element) {
                    return Some(Ok(JsReturned::Global(global.clone())));
                }
                if parent.opaque_frames.contains(&element) {
                    return null();
                }
                Rc::new(RefCell::new(blank_child(&parent, own.clone(), element)))
            };
            // The iframe has no context yet (docs/engine.md, "iframe"): its
            // blank document is made here, and the event loop takes it over.
            let js = blank_realm(&child);
            let global = js.global();
            let mut parent = window.try_borrow_mut().ok()?;
            parent.frame_globals.insert(element, global.clone());
            parent.made_frames.push((element, js, child));
            parent.wake_at(Instant::now());
            Some(Ok(JsReturned::Global(global)))
        }
        _ => None,
    }
}

/// The window of the blank document an iframe shows first (HTML §7.3.1.1): it
/// is of the origin of the document the iframe is in.
fn blank_child(parent: &Window, global: JsGlobal, element: NodeId) -> Window {
    Window {
        document: parse_without_scripts(""),
        jar: parent.jar.clone(),
        storage: parent.storage.clone(),
        top_context: parent.top_context.clone(),
        top_site: Some(parent.top_site()),
        embedder: Some((global, element)),
        ..Window::default()
    }
}

/// The realm of an iframe's blank document, which is there in full at once.
fn blank_realm(window: &Rc<RefCell<Window>>) -> JsContext {
    let mut js = realm(window);
    if let Err(exception) = js.evaluate("__kasumi.setReadyState(\"complete\")") {
        js::report(&exception);
    }
    js
}

/// Whether the scripts of a document at `parent` may reach the document an
/// iframe shows at `child` (HTML §7.1.3 same origin). A blank document and a
/// `srcdoc` one are of the origin of the document that made them.
fn reachable(child: Option<&Url>, parent: Option<&Url>) -> bool {
    match (child, parent) {
        (None, _) => true,
        (Some(child), _) if child.href.starts_with("about:") => true,
        (Some(child), Some(parent)) => child.origin() == parent.origin(),
        (Some(_), None) => false,
    }
}

/// HTML §8.1.4.6: what a script throws is reported to its global object.
const REPORTER: &str = "(error) => __kasumi.uncaught(error)";

/// Creates a realm whose scripts see `window`.
fn realm(window: &Rc<RefCell<Window>>) -> JsContext {
    let mut js = JsContext::new();
    let shared = Rc::clone(window);
    let own = js.global();
    js.set_host_function(
        js::HOST_FUNCTION,
        Box::new(move |arguments| {
            if let Some(answer) = frame_operation(&shared, &own, arguments) {
                return answer;
            }
            match shared.try_borrow_mut() {
                Ok(mut window) => js::call(&mut window, arguments).map(JsReturned::Value),
                Err(_) => Err("host: the page is busy".into()),
            }
        }),
    );
    if let Err(exception) = js.evaluate_shared(js::PRELUDE) {
        js::report(&exception);
    }
    js
}

struct Navigation {
    id: String,
    url: String,
    /// Who started the navigation and how far it must come before they are
    /// told. `None` once they have been.
    waiting: Option<(NavigationWait, NavigationReply)>,
    stage: Stage,
    handling: Handling,
}

impl Navigation {
    fn info(&self, context: &str) -> NavigationInfo {
        NavigationInfo {
            context: context.to_owned(),
            navigation: self.id.clone(),
            url: self.url.clone(),
            at: SystemTime::now(),
        }
    }

    /// Tells whoever is waiting, if the navigation has come far enough for them.
    fn reached(&mut self, point: NavigationWait, info: &NavigationInfo) {
        if let Some((_, reply)) = self.waiting.take_if(|(wait, _)| *wait <= point) {
            reply(Ok(info.clone()));
        }
    }
}

enum Stage {
    /// The document has been requested. The context still shows the previous one.
    Requested(Option<Url>),
    /// The context shows the new document, which is being parsed.
    Parsing {
        parser: Box<html::Parser>,
        /// The parser is waiting for an external script to arrive.
        blocked: bool,
    },
    /// Parsing is over. Deferred scripts and `DOMContentLoaded` come next.
    Parsed,
    /// `DOMContentLoaded` has fired. `load` follows when the style sheets are in.
    Interactive,
}

/// A script that runs once parsing is over.
enum Deferred {
    /// The script element.
    Loading(NodeId),
    Ready(NodeId, String, String),
    Failed,
}

/// What a response is for.
enum Purpose {
    /// The document of a navigation. With what the document that started
    /// the navigation sends along, if one did.
    Document(Option<Box<Sent>>),
    /// The script the parser is waiting for.
    BlockingScript(NodeId),
    /// The deferred script at this position in the document's list.
    DeferredScript(usize),
    /// A script that runs when it arrives: the element, and the realm of
    /// the document it is in.
    InsertedScript(NodeId, Option<u64>),
    /// The style sheet at this URL.
    Stylesheet(String),
    /// A request of a script, which knows it by this number, asking the
    /// other origin whether the request may be made (the CORS preflight).
    Preflight(u64, Box<Fetch>),
    /// A request of a script.
    Script(u64, Box<Fetch>),
    /// The script of the worker that the context of the request is.
    WorkerScript,
}

struct Runtime {
    client: Client,
    /// The cookies. Windows share it, for `document.cookie`.
    jar: Rc<RefCell<Jar>>,
    /// What scripts keep in `localStorage` and `sessionStorage`.
    storage: Rc<RefCell<WebStorage>>,
    contexts: Vec<BrowsingContext>,
    /// The contexts of iframes that have not been loaded.
    frames: Vec<Frame>,
    /// What other origins have allowed in answer to a preflight, by the
    /// origin that asked and the URL it asked about.
    preflights: HashMap<(String, String), Allowance>,
    next_answer: u64,
    /// The helper calls that wait for an answer, by their token.
    answers: HashMap<u64, PendingAnswer>,
    /// The deferred scripts of each context's document, in document order.
    deferred: HashMap<ContextId, Vec<Deferred>>,
    /// The requests under way: which context they belong to, and what for.
    fetches: HashMap<RequestId, Load>,
    /// Requests that are answered once the context's style sheets have arrived.
    parked: Vec<Request>,
    next_context: u64,
    next_realm: u64,
    next_navigation: u64,
    subscribers: Vec<Listener>,
    /// How long a document stays attended after a request for it, or after it loaded.
    attention: Duration,
    /// What the timers of unattended documents are aligned to.
    epoch: Instant,
}

/// How long a document stays attended, unless `KASUMI_ATTENTION_MS` says otherwise.
const ATTENTION: Duration = Duration::from_secs(10);

/// How often the timers of an unattended document run, as measured for the
/// background tabs of Chromium: once a second, all documents at the same time.
const UNATTENDED_INTERVAL: Duration = Duration::from_secs(1);

/// Starts the engine thread. The waker makes it look at its requests.
pub(crate) fn spawn() -> (Sender<Request>, Waker) {
    let reactor = Reactor::new().expect("failed to create the event loop");
    let waker = reactor.waker();
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("kasumi-engine".into())
        .spawn(move || {
            let mut client = Client::new(reactor);
            if let Some(ms) =
                std::env::var("KASUMI_IDLE_CONNECTION_MS").ok().and_then(|ms| ms.parse().ok())
            {
                client.idle_timeout = Duration::from_millis(ms);
            }
            // "*.test=127.0.0.1,name=address": see `Client::resolve`.
            if let Ok(rules) = std::env::var("KASUMI_RESOLVE") {
                let rules = rules.split(',').filter_map(|rule| rule.trim().split_once('='));
                client.resolve = rules.map(|(name, to)| (name.to_owned(), to.to_owned())).collect();
            }
            let mut runtime = Runtime {
                client,
                jar: Rc::default(),
                storage: Rc::default(),
                contexts: Vec::new(),
                frames: Vec::new(),
                deferred: HashMap::new(),
                fetches: HashMap::new(),
                parked: Vec::new(),
                next_context: 0,
                next_realm: 0,
                next_navigation: 0,
                preflights: HashMap::new(),
                next_answer: 0,
                answers: HashMap::new(),
                subscribers: Vec::new(),
                attention: std::env::var("KASUMI_ATTENTION_MS")
                    .ok()
                    .and_then(|ms| ms.parse().ok())
                    .map_or(ATTENTION, Duration::from_millis),
                epoch: Instant::now(),
            };
            let mut responses = Vec::new();
            // The event loop: handle what has come in, then sleep until a
            // request, a response or the next timer. Ends when every `Engine`
            // handle has been dropped.
            loop {
                loop {
                    match rx.try_recv() {
                        Ok(request) => runtime.handle(request),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                runtime.run_timers();
                runtime.follow_links();
                runtime.adopt_frames();
                runtime.run_workers();
                runtime.start_requests();
                runtime.check_observers();
                runtime.broadcast_storage();
                runtime.deliver_answers();
                let now = Instant::now();
                let timer = runtime
                    .contexts
                    .iter()
                    .filter_map(|context| runtime.timer_due(context, now))
                    .min();
                let timeout = timer.map(|due| due.saturating_duration_since(Instant::now()));
                runtime.client.wait(timeout, &mut responses);
                for (request, part) in runtime.client.take_parts() {
                    runtime.part(request, part);
                }
                for (request, response) in responses.drain(..) {
                    runtime.receive(request, response);
                }
                runtime.follow_links();
                runtime.adopt_frames();
                runtime.run_workers();
                runtime.start_requests();
                runtime.check_observers();
                runtime.broadcast_storage();
                runtime.deliver_answers();
            }
        })
        .expect("failed to spawn the engine thread");
    (tx, waker)
}

impl Runtime {
    // A failed `send` on a reply channel means the caller went away; ignore it.
    fn handle(&mut self, request: Request) {
        if let Some(id) = request.context().map(str::to_owned) {
            self.attend(&id);
            // A navigation replaces what the iframe would have shown, so it
            // does not load that first.
            self.wake(&id, !matches!(request, Request::Navigate(..)));
            let waits = !matches!(request, Request::Navigate(..) | Request::CloseContext(..));
            if waits && self.contexts.iter().any(|context| context.info.id == id && context.waking)
            {
                return self.parked.push(request);
            }
        }
        match request {
            Request::Subscribe(subscriber) => self.subscribers.push(subscriber),
            Request::SetProxy(proxy) => self.client.proxy = proxy,
            Request::AcceptInsecureCertificates(accept) => {
                self.client.accept_insecure_certificates = accept;
            }
            Request::CreateContext(reply) => {
                let _ = reply.send(self.create_context());
            }
            Request::CloseContext(id, reply) => {
                let _ = reply.send(self.close_context(&id));
            }
            Request::Contexts(reply) => {
                let _ = reply.send(self.context_tree());
            }
            Request::Context(by, reply) => {
                let _ = reply.send(self.lookup(&by));
            }
            Request::Navigate(id, url, wait, reply) => self.navigate(&id, &url, wait, reply),
            Request::Reload(id, wait, reply) => match self.context(&id) {
                Ok(context) => {
                    let index = context.history.index;
                    self.revisit(&id, index, wait, reply);
                }
                Err(error) => reply(Err(error)),
            },
            Request::Traverse(id, delta, reply) => {
                let _ = reply.send(self.traverse(&id, delta));
            }
            Request::Cookies(reply) => {
                let _ = reply.send(self.jar.borrow_mut().all(cookie::now()));
            }
            Request::SetCookie(cookie, reply) => {
                let stored = self.jar.borrow_mut().store(*cookie, None, cookie::now());
                let _ = reply.send(stored.map_err(EngineError::CookieRefused));
            }
            Request::DeleteCookies(matching, reply) => {
                self.jar.borrow_mut().delete(&*matching);
                let _ = reply.send(());
            }
            Request::AccessibilityTree(id, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    // Whether a value matches its pattern is for the script
                    // engine to say: it is asked first, if there are patterns.
                    if let Some(context) = self.contexts.iter_mut().find(|c| c.info.id == id) {
                        context.sync_patterns();
                    }
                    let _ = reply.send(self.context(&id).map(|context| {
                        let window = context.window.borrow();
                        let styles = window.styles(&author);
                        a11y::build(&window.document, &styles, window.focus())
                    }));
                }
                Ok(None) => self.parked.push(Request::AccessibilityTree(id, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::Snapshot(id, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    let _ = reply.send(self.context(&id).map(|context| {
                        let window = context.window.borrow();
                        let styles = window.styles(&author);
                        // Only what has a box to point at gets a ref.
                        let rects = lay_out(&window, &author);
                        let mut refs = window.refs.borrow_mut();
                        snapshot::take(&window.document, &styles, &rects, window.focus(), &mut refs)
                    }));
                }
                Ok(None) => self.parked.push(Request::Snapshot(id, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::Screenshot(id, whole, clip, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    let _ = reply.send(self.context(&id).and_then(|context| {
                        let window = context.window.borrow();
                        let styles = window.styles(&author);
                        let (width, height) = crate::VIEWPORT;
                        let (mut rects, background) =
                            layout::layout(&window.document, &styles, width as f32, height as f32);
                        // The viewport is where the document is scrolled to;
                        // in a picture of the document, what is fixed in the
                        // viewport is where it is seen now.
                        let scroll = window.scroll;
                        for rect in rects.iter_mut().filter(|rect| rect.fixed == whole) {
                            let sign = if whole { 1.0 } else { -1.0 };
                            rect.x += sign * scroll.0;
                            rect.y += sign * scroll.1;
                        }
                        // The document is as wide as the viewport, and as tall as what is in it.
                        let bottom = rects.iter().map(|r| r.y + r.height).fold(0.0, f32::max);
                        let document_height =
                            if whole { bottom.max(height as f32) } else { height as f32 };
                        let (mut left, mut top) = (0.0f32, 0.0f32);
                        let (mut right, mut below) = (width as f32, document_height);
                        let area = match clip {
                            Some(crate::Clip::Area { x, y, width, height }) => {
                                Some((x as f32, y as f32, width as f32, height as f32))
                            }
                            Some(crate::Clip::Node(node)) => {
                                let element = NodeId::from_index(node as usize);
                                if !window.document.contains(element) {
                                    return Err(EngineError::NoSuchNode(node));
                                }
                                let area = layout::first_area(&rects, &window.document, element);
                                Some(area.ok_or(EngineError::NothingToCapture)?)
                            }
                            None => None,
                        };
                        if let Some((x, y, width, height)) = area {
                            (left, top) = (left.max(x), top.max(y));
                            (right, below) = (right.min(x + width), below.min(y + height));
                        }
                        let (left, top) = (left.round(), top.round());
                        let (width, height) = ((right - left).round(), (below - top).round());
                        if width < 1.0 || height < 1.0 {
                            return Err(EngineError::NothingToCapture);
                        }
                        for rect in &mut rects {
                            rect.x -= left;
                            rect.y -= top;
                        }
                        let canvas =
                            paint::paint(&rects, background, width as usize, height as usize);
                        Ok(canvas.to_png())
                    }));
                }
                Ok(None) => self.parked.push(Request::Screenshot(id, whole, clip, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::Pointer(id, actions, reply) => match self.styles(&id) {
                Ok(Some(_)) => {
                    let _ = reply.send(self.pointer(&id, &actions));
                }
                Ok(None) => self.parked.push(Request::Pointer(id, actions, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::Keyboard(id, actions, clipboard, reply) => {
                let _ = reply.send(self.context(&id).map(|context| {
                    context.window.borrow_mut().clipboard = Some(clipboard);
                    for action in actions {
                        let (function, key, code) = match action {
                            KeyAction::Down { key, code } => {
                                context.keys.push((key.clone(), code.clone()));
                                ("keyDown", key, code)
                            }
                            KeyAction::Up { key, code } => {
                                context.keys.retain(|held| held.0 != key);
                                ("keyUp", key, code)
                            }
                        };
                        context.window.borrow_mut().user_active = true;
                        context
                            .fire(function, &format!("{}, {}", js_string(&key), js_string(&code)));
                        context.window.borrow_mut().user_active = false;
                    }
                    context.window.borrow_mut().clipboard.take().unwrap_or_default()
                }));
            }
            Request::ReleaseInput(id, reply) => {
                // What went down last comes up first.
                let held = self.context(&id).map(|context| {
                    let keys: Vec<(String, String)> = context.keys.drain(..).rev().collect();
                    for (key, code) in keys {
                        context
                            .fire("keyUp", &format!("{}, {}", js_string(&key), js_string(&code)));
                    }
                    let buttons = context.buttons.iter().rev();
                    buttons.map(|button| PointerAction::Up { button: *button }).collect::<Vec<_>>()
                });
                let _ = reply.send(held.and_then(|actions| self.pointer(&id, &actions)));
            }
            Request::Center(id, node, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    let _ = reply.send(self.context(&id).and_then(|context| {
                        let window = context.window.borrow();
                        let element = NodeId::from_index(node as usize);
                        if !window.document.contains(element) {
                            return Err(EngineError::NoSuchNode(node));
                        }
                        let rects = lay_out(&window, &author);
                        let (x, y, width, height) =
                            layout::first_area(&rects, &window.document, element)
                                .ok_or(EngineError::OutOfBounds)?;
                        // In the viewport, which the document may be scrolled under.
                        let (left, top) = match layout::is_fixed(&rects, &window.document, element)
                        {
                            true => (0.0, 0.0),
                            false => window.scroll,
                        };
                        Ok((f64::from(x - left + width / 2.0), f64::from(y - top + height / 2.0)))
                    }));
                }
                Ok(None) => self.parked.push(Request::Center(id, node, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::ScrollIntoView(id, node, how, reply) => match self.styles(&id) {
                Ok(Some(_)) => {
                    let _ = reply.send(self.context(&id).and_then(|context| {
                        let mut window = context.window.borrow_mut();
                        let element = NodeId::from_index(node as usize);
                        if !window.document.contains(element) {
                            return Err(EngineError::NoSuchNode(node));
                        }
                        let (block, inline) = match how.only_if_necessary {
                            // What is in view stays where it is, and what is
                            // not comes in the way that was asked for.
                            true if window.in_view(element) => return Ok(()),
                            _ => (how.block, how.inline),
                        };
                        match window.scroll_into_view(element, block, inline) {
                            true => Ok(()),
                            false => Err(EngineError::OutOfBounds),
                        }
                    }));
                }
                Ok(None) => self.parked.push(Request::ScrollIntoView(id, node, how, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::CallHelper { context: id, helper, argument, script, later, reply } => {
                self.next_answer += 1;
                let token = self.next_answer;
                let context = match self.context(&id) {
                    Ok(context) => context,
                    Err(error) => return reply(Err(error)),
                };
                let realm = context.info.realm.unwrap_or_default();
                let arguments = [
                    JsValue::String(realm.to_string()),
                    JsValue::String(argument),
                    JsValue::String(if later { token.to_string() } else { String::new() }),
                ];
                let outcome = context.js.call_helper(helper, &arguments, script.as_deref());
                if later && outcome == Ok(JsValue::Undefined) {
                    // The helper has handed its answer to `__kasumi.later`.
                    self.answers.insert(token, PendingAnswer { context: id, realm, reply });
                } else {
                    reply(Ok(HelperCall { realm, outcome }));
                }
            }
        }
    }

    /// Requests the external scripts that have been inserted since the last look.
    fn start_scripts(&mut self) {
        let mut failed = Vec::new();
        for context in &mut self.contexts {
            let scripts = std::mem::take(&mut context.window.borrow_mut().inserted_scripts);
            for (script, source) in scripts {
                let target = {
                    let window = context.window.borrow();
                    let base = window.url.as_ref();
                    base.and_then(|base| url::parse_fetchable(&source, Some(base)).ok())
                };
                let Some(target) = target else {
                    failed.push((context.info.id.clone(), script));
                    continue;
                };
                let mut asker = Asker::resource(&context.window.borrow(), Dest::Script, "no-cors");
                let (client, jar) = (&mut self.client, &self.jar);
                let request = dispatch(client, jar, &mut asker, "GET", &target, plain(), &[]);
                let purpose = Purpose::InsertedScript(script, context.info.realm);
                let id = context.info.id.clone();
                self.fetches.insert(request, Load::new(id, purpose, target, "GET", asker));
                context.window.borrow_mut().loading_scripts += 1;
            }
        }
        // A script whose address is not a URL fails without a request.
        for (id, script) in failed {
            if let Some(context) = self.contexts.iter_mut().find(|c| c.info.id == id) {
                context.fire("scriptLoaded", &format!("{}, false", script.index()));
            }
            self.advance(&id);
        }
    }

    /// HTML §4.6.7.2: check connected links regardless of whether the parser,
    /// a fragment or a script inserted them. A preload becoming a stylesheet
    /// reuses its response but has a new load event.
    fn start_sheets(&mut self) {
        for context in &mut self.contexts {
            let links = {
                let window = &mut *context.window.borrow_mut();
                if window.links_revision == window.document.revision() {
                    continue;
                }
                window.links_revision = window.document.revision();
                let mut current = HashMap::new();
                let mut changed = Vec::new();
                for id in window.document.elements() {
                    if !window.document.is_element(id, "link") {
                        continue;
                    }
                    let Some(target) = js::sheet_of(window, id) else { continue };
                    let key =
                        (target.href, window.document.element(id).is_some_and(js::is_preload));
                    if window.sheet_links.get(&id) != Some(&key) {
                        changed.push(id);
                    }
                    current.insert(id, key);
                }
                window.awaited_sheets.retain(|(id, _)| {
                    current.contains_key(id) && window.sheet_links.get(id) == current.get(id)
                });
                window.sheet_links = current;
                changed
            };
            if links.is_empty() {
                continue;
            }
            request_stylesheets(context, &mut self.client, &mut self.fetches);
            for link in links {
                let state = {
                    let window = &mut *context.window.borrow_mut();
                    let Some(target) = js::sheet_of(window, link) else { continue };
                    match window.stylesheets.get(&target.href) {
                        Some(Stylesheet::Loading) => {
                            window.awaited_sheets.push((link, target.href));
                            continue;
                        }
                        Some(Stylesheet::Loaded(_)) => true,
                        Some(Stylesheet::Failed) => false,
                        None => continue,
                    }
                };
                context.fire("sheetLoaded", &format!("{}, {state}", link.index()));
            }
        }
    }

    /// Sends the requests that scripts have made since the last look, and
    /// drops the ones they have given up on.
    fn start_requests(&mut self) {
        let mut started = Vec::new();
        let mut aborted = Vec::new();
        for context in &self.contexts {
            let mut window = context.window.borrow_mut();
            let (origin, referrer) = match &window.url {
                Some(url) => (url.origin(), Some(url.clone())),
                None => ("null".to_owned(), None),
            };
            // What was given up before it was sent is not sent.
            let unsent: Vec<u64> = window.requests.iter().map(|request| request.id).collect();
            let given_up = std::mem::take(&mut window.aborted);
            window.requests.retain(|request| !given_up.contains(&request.id));
            window.aborted = given_up.into_iter().filter(|id| !unsent.contains(id)).collect();
            for request in window.requests.drain(..) {
                let fetch = Fetch {
                    method: request.method,
                    url: request.url,
                    headers: request.headers,
                    body: request.body,
                    mode: request.mode,
                    credentials: request.credentials,
                    origin: origin.clone(),
                    referrer: referrer.clone(),
                    redirect: request.redirect,
                    redirects: 0,
                    left_origin: false,
                    origin_hidden: false,
                };
                started.push((context.info.id.clone(), request.id, Box::new(fetch)));
            }
            aborted
                .extend(window.aborted.drain(..).map(|script| (context.info.id.clone(), script)));
        }
        self.start_scripts();
        self.start_sheets();
        for (id, script, fetch) in started {
            let Ok(context) = self.context(&id) else { continue };
            let asker = Asker::resource(&context.window.borrow(), Dest::Empty, "cors");
            self.launch(id, script, fetch, asker);
        }
        for (id, script) in aborted {
            let client = &mut self.client;
            self.fetches.retain(|request, Load { context, purpose, .. }| {
                let found = *context == id
                    && matches!(purpose, Purpose::Preflight(number, _) | Purpose::Script(number, _) if *number == script);
                if found {
                    client.cancel(*request);
                }
                !found
            });
        }
    }

    /// Starts a request of a script, or its next leg after a redirect: sends
    /// it, asks the other origin first, or refuses.
    fn launch(&mut self, id: ContextId, script: u64, fetch: Box<Fetch>, mut asker: Asker) {
        if let Some(reason) = fetch.refusal() {
            self.fail_request(&id, script, &fetch, &reason);
        } else if fetch.needs_preflight()
            && !self
                .preflights
                .get(&(fetch.origin.clone(), fetch.url.href.clone()))
                .is_some_and(|allowance| allowance.covers(&fetch))
        {
            // A preflight carries no cookies (Fetch §4.8 step 1).
            asker.mode = "cors";
            asker.credentials = false;
            let headers = fetch.preflight_headers();
            let request = dispatch(
                &mut self.client,
                &self.jar,
                &mut asker,
                "OPTIONS",
                &fetch.url,
                headers,
                &[],
            );
            let url = fetch.url.clone();
            let purpose = Purpose::Preflight(script, fetch);
            self.fetches.insert(request, Load::new(id, purpose, url, "OPTIONS", asker));
        } else {
            self.send(&id, script, fetch, asker);
        }
    }

    /// Follows the redirect that `response` is, if it is one. Returns what
    /// is left to handle: nothing when the request went on to another URL.
    fn redirected(
        &mut self,
        mut load: Load,
        response: std::result::Result<Response, String>,
    ) -> Option<(Load, std::result::Result<Response, String>)> {
        let location = response.as_ref().ok().and_then(|response| {
            let redirects = matches!(response.status, 301 | 302 | 303 | 307 | 308);
            response.header("location").filter(|_| redirects).map(str::to_owned)
        });
        let (Some(location), Ok(redirect)) = (location, &response) else {
            return Some((load, response));
        };
        let id = load.context.clone();
        match load.purpose {
            // Fetch §4.8 step 7: a preflight must be answered itself.
            Purpose::Preflight(..) => {
                Some((load, Err("the preflight was answered with a redirect".into())))
            }
            Purpose::Script(script, mut fetch) => {
                match fetch.redirect {
                    Redirect::Error => {
                        self.fail_request(&id, script, &fetch, "the response is a redirect");
                    }
                    // The script gets a response that says nothing but that
                    // there was a redirect.
                    Redirect::Manual => {
                        if let Ok(context) = self.context(&id) {
                            let arguments = format!(
                                "{script}, \"opaqueredirect\", 0, \"\", {}, \"\", false",
                                js_string(fetch.url.without_fragment())
                            );
                            context.fire("fetched", &arguments);
                        }
                    }
                    Redirect::Follow => match fetch.follow(redirect, &location) {
                        Ok(()) => self.launch(id, script, fetch, load.asker),
                        Err(reason) => self.fail_request(&id, script, &fetch, &reason),
                    },
                }
                None
            }
            _ => {
                let mut next = match url::parse_fetchable(&location, Some(&load.url)) {
                    Ok(next) => next,
                    Err(error) => return Some((load, Err(error.reason()))),
                };
                if load.redirects >= MOST_REDIRECTS {
                    let reason = format!("too many redirects: {}", load.url.href);
                    return Some((load, Err(reason)));
                }
                next.inherit_fragment(&load.url);
                // A navigation is to where the redirects lead.
                if matches!(load.purpose, Purpose::Document(_))
                    && let Ok(context) = self.context(&id)
                    && let Some(navigation) = &mut context.navigation
                {
                    navigation.url = next.href.clone();
                    navigation.stage = Stage::Requested(Some(next.clone()));
                }
                let (client, jar, asker) = (&mut self.client, &self.jar, &mut load.asker);
                let request = match &mut load.purpose {
                    Purpose::Document(Some(sent)) => {
                        // Only 307 and 308 send the form again; the others
                        // go on with a GET (Fetch §4.4 step 12).
                        if !matches!(redirect.status, 307 | 308) {
                            sent.post = None;
                        }
                        let (method, headers, body) = sent.request(&next);
                        load.method = method.to_owned();
                        dispatch(client, jar, asker, method, &next, headers, body)
                    }
                    _ => dispatch(client, jar, asker, "GET", &next, plain(), &[]),
                };
                load.url = next;
                load.redirects += 1;
                self.fetches.insert(request, load);
                None
            }
        }
    }

    /// Sends a request of a script that may be sent.
    fn send(&mut self, id: &str, script: u64, fetch: Box<Fetch>, mut asker: Asker) {
        let body = fetch.body.as_deref().unwrap_or_default();
        asker.mode = match fetch.mode {
            Mode::Cors => "cors",
            Mode::NoCors => "no-cors",
            Mode::SameOrigin => "same-origin",
        };
        asker.credentials = fetch.includes_credentials();
        let (method, mut headers) = (fetch.method.clone(), fetch.request_headers());
        // The response is passed on to the script as it arrives.
        asker.sign(&self.jar, &method, &fetch.url, &mut headers);
        let request = self.client.stream(&method, &fetch.url, &headers, body);
        let url = fetch.url.clone();
        let purpose = Purpose::Script(script, fetch);
        self.fetches.insert(request, Load::new(id.to_owned(), purpose, url, &method, asker));
    }

    /// Tells a script that its request failed. Like a browser, it does not
    /// tell the script why: that goes to the log.
    fn fail_request(&mut self, id: &str, script: u64, fetch: &Fetch, reason: &str) {
        let Ok(context) = self.context(id) else { return };
        // A failure of the network names the request already.
        let failure = match reason.starts_with("the request for") {
            true => reason.to_owned(),
            false => format!("the request for {} failed: {reason}", fetch.url.href),
        };
        warn(&format!("{}: {failure}", context.info.url));
        let arguments = format!("{script}, \"error\", 0, \"\", \"\", \"\", false");
        context.fire("fetched", &arguments);
    }

    /// Passes on the answers that helpers promised and that have arrived.
    fn deliver_answers(&mut self) {
        if self.answers.is_empty() {
            return;
        }
        let arrived: Vec<_> = self
            .contexts
            .iter()
            .flat_map(|context| std::mem::take(&mut context.window.borrow_mut().answers))
            .collect();
        for (token, outcome) in arrived {
            if let Some(PendingAnswer { realm, reply, .. }) = self.answers.remove(&token) {
                let outcome =
                    outcome.map(JsValue::String).map_err(|text| crate::JsException { text });
                reply(Ok(HelperCall { realm, outcome }));
            }
        }
    }

    /// Fails the helper calls that wait for an answer from the document of
    /// the context: it is gone.
    fn abandon_answers(&mut self, id: &str, error: impl Fn() -> EngineError) {
        let gone: Vec<u64> = self
            .answers
            .iter()
            .filter(|(_, pending)| pending.context == id)
            .map(|(token, _)| *token)
            .collect();
        for token in gone {
            if let Some(pending) = self.answers.remove(&token) {
                (pending.reply)(Err(error()));
            }
        }
    }

    fn create_context(&mut self) -> ContextInfo {
        self.next_context += 1;
        self.next_realm += 1;
        let info = ContextInfo {
            id: format!("context-{}", self.next_context),
            url: "about:blank".into(),
            realm: Some(self.next_realm),
            parent: None,
        };
        let window = Rc::new(RefCell::new(Window {
            document: parse_without_scripts(""),
            ..Window::default()
        }));
        let js = realm(&window);
        self.contexts.push(BrowsingContext {
            info: info.clone(),
            js,
            window,
            navigation: None,
            history: History {
                entries: vec![Entry {
                    position: js::Position::default(),
                    url: None,
                    state: None,
                    document: self.next_realm,
                }],
                index: 0,
            },
            pointer: (0.0, 0.0),
            buttons: Vec::new(),
            keys: Vec::new(),
            element: None,
            waking: false,
            attended_until: Instant::now() + self.attention,
            worker: None,
        });
        self.emit(Event::ContextCreated(info.clone()));
        info
    }

    /// Every context: each top-level one, followed by the contexts of the
    /// iframes below it, parents before children, in tree order.
    fn context_tree(&mut self) -> Vec<ContextInfo> {
        // The documents may have gained or lost iframes since they were last looked at.
        self.adopt_frames();
        let loaded: Vec<ContextId> = self.contexts.iter().map(|c| c.info.id.clone()).collect();
        for id in &loaded {
            self.find_frames(id);
        }
        // The children of each context, by the iframe element they are for.
        let mut children: HashMap<&str, HashMap<NodeId, &str>> = HashMap::new();
        for frame in &self.frames {
            children.entry(&frame.parent).or_default().insert(frame.element, &frame.id);
        }
        for child in &self.contexts {
            if let (Some(parent), Some(element)) = (&child.info.parent, child.element) {
                children.entry(parent).or_default().insert(element, &child.info.id);
            }
        }
        let loaded: HashMap<&str, &BrowsingContext> =
            self.contexts.iter().map(|context| (context.info.id.as_str(), context)).collect();

        fn visit(
            context: &BrowsingContext,
            children: &HashMap<&str, HashMap<NodeId, &str>>,
            loaded: &HashMap<&str, &BrowsingContext>,
            tree: &mut Vec<ContextInfo>,
        ) {
            tree.push(context.info.clone());
            let Some(below) = children.get(context.info.id.as_str()) else { return };
            let window = context.window.borrow();
            for element in window.document.elements() {
                let Some(id) = below.get(&element) else { continue };
                match loaded.get(id) {
                    Some(child) => visit(child, children, loaded, tree),
                    None => tree.push(ContextInfo {
                        id: (*id).to_owned(),
                        url: FrameSource::of(&window, element).url(),
                        realm: None,
                        parent: Some(context.info.id.clone()),
                    }),
                }
            }
        }
        let mut tree = Vec::new();
        let shown =
            |context: &&BrowsingContext| context.info.parent.is_none() && context.worker.is_none();
        for context in self.contexts.iter().filter(shown) {
            visit(context, &children, &loaded, &mut tree);
        }
        tree
    }

    /// One context, by its id or by its realm.
    fn lookup(&self, by: &Lookup) -> Result<ContextInfo> {
        let loaded = self.contexts.iter().filter(|c| c.worker.is_none()).find(|context| match by {
            Lookup::Id(id) => context.info.id == *id,
            Lookup::Realm(realm) => context.info.realm == Some(*realm),
        });
        if let Some(context) = loaded {
            return Ok(context.info.clone());
        }
        let Lookup::Id(id) = by else { return Err(EngineError::NoSuchContext(String::new())) };
        let unknown = || EngineError::NoSuchContext(id.clone());
        let frame = self.frames.iter().find(|frame| frame.id == *id).ok_or_else(unknown)?;
        let parent =
            self.contexts.iter().find(|c| c.info.id == frame.parent).ok_or_else(unknown)?;
        Ok(ContextInfo {
            id: frame.id.clone(),
            url: FrameSource::of(&parent.window.borrow(), frame.element).url(),
            realm: None,
            parent: Some(frame.parent.clone()),
        })
    }

    /// Brings the child contexts of a context in line with the iframes of its
    /// document: a new iframe gets a context (not loaded), and the context of
    /// an iframe that is gone is destroyed.
    fn find_frames(&mut self, id: &str) {
        let Some(context) = self.contexts.iter().find(|context| context.info.id == id) else {
            return;
        };
        let iframes: Vec<NodeId> = {
            let window = context.window.borrow();
            let document = &window.document;
            document
                .elements()
                .into_iter()
                .filter(|node| document.is_element(*node, "iframe"))
                .collect()
        };
        let known: Vec<NodeId> = self
            .frames
            .iter()
            .filter(|frame| frame.parent == id)
            .map(|frame| frame.element)
            .chain(
                self.contexts
                    .iter()
                    .filter(|child| child.info.parent.as_deref() == Some(id))
                    .filter_map(|child| child.element),
            )
            .collect();
        if iframes.is_empty() && known.is_empty() {
            return;
        }
        for element in &iframes {
            if known.contains(element) {
                continue;
            }
            self.new_frame(id, *element);
        }
        let gone: Vec<ContextId> = self
            .frames
            .iter()
            .filter(|f| f.parent == id && !iframes.contains(&f.element))
            .map(|f| f.id.clone())
            .chain(
                self.contexts
                    .iter()
                    .filter(|child| {
                        child.info.parent.as_deref() == Some(id)
                            && child.element.is_none_or(|element| !iframes.contains(&element))
                    })
                    .map(|child| child.info.id.clone()),
            )
            .collect();
        for child in gone {
            self.destroy(&child, None);
        }
    }

    /// Destroys the context of an iframe, and those below it. `url`: what the
    /// iframe showed, if it was never loaded.
    fn destroy(&mut self, id: &str, url: Option<String>) {
        if let Some(index) = self.frames.iter().position(|frame| frame.id == id) {
            let frame = self.frames.remove(index);
            self.emit(Event::ContextDestroyed(ContextInfo {
                id: frame.id,
                url: url.unwrap_or_else(|| "about:blank".into()),
                realm: None,
                parent: Some(frame.parent),
            }));
            return;
        }
        self.destroy_children(id);
        let Some(index) = self.contexts.iter().position(|context| context.info.id == id) else {
            return;
        };
        self.cancel_fetches(id);
        self.abandon_answers(id, || EngineError::NoSuchContext(id.to_owned()));
        let closed = self.contexts.remove(index);
        if closed.info.parent.is_none() {
            self.storage.borrow_mut().close_top_context(id);
        }
        // The document the iframe is in cannot reach the window any more.
        if let (Some(parent), Some(element)) = (&closed.info.parent, closed.element)
            && let Some(parent) = self.contexts.iter().find(|c| c.info.id == *parent)
        {
            let mut window = parent.window.borrow_mut();
            let gone = closed.js.global();
            if window.frame_globals.get(&element) == Some(&gone) {
                window.frame_globals.remove(&element);
            }
            window.opaque_frames.remove(&element);
        }
        if let Some((_, reply)) = closed.navigation.and_then(|navigation| navigation.waiting) {
            reply(Err(EngineError::NavigationAborted));
        }
        self.emit(Event::ContextDestroyed(closed.info));
    }

    /// Gives a context to each iframe whose window a script has asked for
    /// (`iframe.contentWindow`) before it had one, and loads what it refers to.
    fn adopt_frames(&mut self) {
        loop {
            let mut made = Vec::new();
            for context in &self.contexts {
                let mut window = context.window.borrow_mut();
                for (element, js, child) in std::mem::take(&mut window.made_frames) {
                    made.push((context.info.id.clone(), element, js, child));
                }
            }
            if made.is_empty() {
                return;
            }
            for (parent, element, js, window) in made {
                // The iframe was taken out of the document and put back: the
                // window it had is gone.
                let old = self.contexts.iter().find(|child| {
                    child.info.parent.as_deref() == Some(&parent) && child.element == Some(element)
                });
                if let Some(old) = old.map(|old| old.info.id.clone()) {
                    self.destroy(&old, None);
                    let global = js.global();
                    if let Ok(parent) = self.context(&parent) {
                        parent.window.borrow_mut().frame_globals.insert(element, global);
                    }
                }
                let known = self.frames.iter().find(|f| f.parent == parent && f.element == element);
                let id = match known {
                    Some(frame) => frame.id.clone(),
                    None => self.new_frame(&parent, element),
                };
                self.wake_with(&id, true, Some((js, window)));
            }
        }
    }

    /// Notes that the iframe `element` of the document of `parent` has a
    /// context, which is not loaded, and announces it.
    fn new_frame(&mut self, parent: &str, element: NodeId) -> ContextId {
        self.next_context += 1;
        let frame = Frame {
            id: format!("context-{}", self.next_context),
            parent: parent.to_owned(),
            element,
        };
        // Like Chromium, a new context is announced before it has a document.
        self.emit(Event::ContextCreated(ContextInfo {
            id: frame.id.clone(),
            url: "about:blank".into(),
            realm: None,
            parent: Some(parent.to_owned()),
        }));
        let id = frame.id.clone();
        self.frames.push(frame);
        id
    }

    /// Starts the workers scripts have made, ends the ones they have
    /// terminated or that closed themselves, and carries the messages between
    /// workers and their owners: each is a task of its own on the other side.
    fn run_workers(&mut self) {
        // New workers. A worker may make workers too.
        let mut started = Vec::new();
        for context in &self.contexts {
            let mut window = context.window.borrow_mut();
            let realm = context.info.realm;
            for (number, url, name) in std::mem::take(&mut window.workers.started) {
                started.push((context.info.id.clone(), realm, number, url, name));
            }
        }
        for (owner, owner_realm, number, url, name) in started {
            self.start_worker(&owner, owner_realm, number, &url, &name);
        }

        // `terminate()` ends a worker at once: what was posted to it before, and
        // what it has posted and has not been delivered, is dropped.
        let mut ended = Vec::new();
        for context in &self.contexts {
            let mut window = context.window.borrow_mut();
            for number in std::mem::take(&mut window.workers.ended) {
                window.workers.posted.retain(|(to, _)| *to != number);
                ended.push((context.info.id.clone(), number));
            }
        }
        for (owner, number) in ended {
            if let Some(index) = self.worker_index(&owner, number) {
                self.end_worker(index);
            }
        }

        // From the owners to the workers.
        let mut posted = Vec::new();
        for context in &self.contexts {
            let mut window = context.window.borrow_mut();
            for (number, message) in std::mem::take(&mut window.workers.posted) {
                posted.push((context.info.id.clone(), number, message));
            }
        }
        for (owner, number, message) in posted {
            if let Some(index) = self.worker_index(&owner, number)
                && let Some(worker) = &mut self.contexts[index].worker
            {
                worker.inbox.push_back(message);
            }
        }
        for index in 0..self.contexts.len() {
            loop {
                let context = &mut self.contexts[index];
                // A worker that has closed itself runs no more tasks.
                if context.window.borrow().workers.closed {
                    break;
                }
                let Some(worker) = context.worker.as_mut().filter(|worker| !worker.loading) else {
                    break;
                };
                let Some(message) = worker.inbox.pop_front() else { break };
                context.fire("workerMessage", &js_string(&message));
            }
        }

        // From the workers to their owners, and the end of those that closed.
        let mut said = Vec::new();
        let mut closed = Vec::new();
        for context in &self.contexts {
            let Some(worker) = &context.worker else { continue };
            let mut window = context.window.borrow_mut();
            for (message, text) in std::mem::take(&mut window.workers.said) {
                said.push((worker.owner.clone(), worker.owner_realm, worker.number, message, text));
            }
            if window.workers.closed {
                closed.push(context.info.id.clone());
            }
        }
        for (owner, realm, number, message, text) in said {
            let Some(owner) = self.contexts.iter_mut().find(|c| c.info.id == owner) else {
                continue;
            };
            if owner.info.realm == realm {
                let kind = if message { "message" } else { "error" };
                owner.fire("workerSaid", &format!("{number}, \"{kind}\", {}", js_string(&text)));
            }
        }
        for id in closed {
            if let Some(index) = self.contexts.iter().position(|context| context.info.id == id) {
                self.end_worker(index);
            }
        }
    }

    /// Gives a new worker its realm and asks for its script.
    fn start_worker(
        &mut self,
        owner: &str,
        owner_realm: Option<u64>,
        number: u32,
        url: &str,
        name: &str,
    ) {
        let Some(owning) = self.contexts.iter().find(|context| context.info.id == owner) else {
            return;
        };
        let Ok(target) = url::parse_fetchable(url, None) else {
            if let Some(owning) = self.contexts.iter_mut().find(|c| c.info.id == owner) {
                owning.fire("workerSaid", &format!("{number}, \"failed\", \"\""));
            }
            return;
        };
        self.next_context += 1;
        self.next_realm += 1;
        let id = format!("worker-{}", self.next_context);
        let (jar, storage) = (self.jar.clone(), self.storage.clone());
        let (top_site, top_context) = {
            let window = owning.window.borrow();
            (Some(window.top_site()), window.top_context.clone())
        };
        let mut asker = Asker::resource(&owning.window.borrow(), Dest::Worker, "same-origin");
        let attended_until = owning.attended_until;
        let window = Window {
            document: parse_without_scripts(""),
            url: Some(target.clone()),
            jar,
            storage,
            top_context,
            realm: self.next_realm,
            top_site,
            ..Window::default()
        };
        let window = Rc::new(RefCell::new(window));
        let js = realm(&window);
        let info = ContextInfo {
            id: id.clone(),
            url: url.to_owned(),
            realm: Some(self.next_realm),
            parent: None,
        };
        let mut context = BrowsingContext {
            info,
            js,
            window,
            navigation: None,
            history: History {
                entries: vec![Entry {
                    position: js::Position::default(),
                    url: None,
                    state: None,
                    document: self.next_realm,
                }],
                index: 0,
            },
            pointer: (0.0, 0.0),
            buttons: Vec::new(),
            keys: Vec::new(),
            element: None,
            waking: false,
            attended_until,
            worker: Some(Worker {
                owner: owner.to_owned(),
                owner_realm,
                number,
                loading: true,
                inbox: VecDeque::new(),
            }),
        };
        context.fire("becomeWorker", &js_string(name));
        self.contexts.push(context);
        let request =
            dispatch(&mut self.client, &self.jar, &mut asker, "GET", &target, plain(), &[]);
        self.fetches.insert(request, Load::new(id, Purpose::WorkerScript, target, "GET", asker));
    }

    /// Where the worker that `owner` knows by `number` is among the contexts.
    fn worker_index(&self, owner: &str, number: u32) -> Option<usize> {
        self.contexts.iter().position(|context| {
            let worker = context.worker.as_ref();
            worker.is_some_and(|worker| worker.owner == owner && worker.number == number)
        })
    }

    /// Ends the worker at `index`, and the workers it made.
    fn end_worker(&mut self, index: usize) {
        let id = self.contexts[index].info.id.clone();
        self.end_workers_of(&id);
        let Some(index) = self.contexts.iter().position(|context| context.info.id == id) else {
            return;
        };
        self.cancel_fetches(&id);
        self.contexts.remove(index);
    }

    /// Ends the workers that the document of a context has made.
    fn end_workers_of(&mut self, id: &str) {
        let owned = |context: &BrowsingContext| {
            context.worker.as_ref().is_some_and(|worker| worker.owner == id)
        };
        while let Some(index) = self.contexts.iter().position(owned) {
            self.end_worker(index);
        }
    }

    /// Destroys the contexts of the iframes of a context's document.
    fn destroy_children(&mut self, id: &str) {
        self.end_workers_of(id);
        let urls: HashMap<NodeId, String> = match self.contexts.iter().find(|c| c.info.id == id) {
            Some(context) => {
                let window = context.window.borrow();
                let frames = self.frames.iter().filter(|frame| frame.parent == id);
                frames.map(|f| (f.element, FrameSource::of(&window, f.element).url())).collect()
            }
            None => HashMap::new(),
        };
        let children: Vec<(ContextId, Option<String>)> = self
            .frames
            .iter()
            .filter(|frame| frame.parent == id)
            .map(|frame| (frame.id.clone(), urls.get(&frame.element).cloned()))
            .chain(
                self.contexts
                    .iter()
                    .filter(|child| child.info.parent.as_deref() == Some(id))
                    .map(|child| (child.info.id.clone(), None)),
            )
            .collect();
        // In tree order, like the events of Chromium.
        let mut ordered = children;
        let position = |runtime: &Runtime, child: &str| {
            runtime
                .frames
                .iter()
                .find(|frame| frame.id == child)
                .map(|frame| frame.element)
                .or_else(|| runtime.contexts.iter().find(|c| c.info.id == child)?.element)
                .map_or(usize::MAX, NodeId::index)
        };
        ordered.sort_by_key(|(child, _)| position(self, child));
        for (child, url) in ordered {
            self.destroy(&child, url);
        }
    }

    /// If `id` is the context of an iframe that has not been loaded, gives it
    /// a document: with `load`, the one the iframe refers to, which the
    /// requests for the context then wait for.
    fn wake(&mut self, id: &str, load: bool) {
        self.wake_with(id, load, None);
    }

    /// `made`: the realm and the window of the iframe's blank document, when
    /// a script has asked for its global object already.
    fn wake_with(&mut self, id: &str, load: bool, made: Option<(JsContext, Rc<RefCell<Window>>)>) {
        let Some(index) = self.frames.iter().position(|frame| frame.id == id) else { return };
        let frame = self.frames.remove(index);
        let Some(parent) = self.contexts.iter().find(|c| c.info.id == frame.parent) else { return };
        let (source, base) = {
            let window = parent.window.borrow();
            (FrameSource::of(&window, frame.element), window.url.clone())
        };
        let (js, window) = made.unwrap_or_else(|| {
            let window = blank_child(&parent.window.borrow(), parent.js.global(), frame.element);
            let window = Rc::new(RefCell::new(window));
            (blank_realm(&window), window)
        });
        parent.window.borrow_mut().frame_globals.insert(frame.element, js.global());
        self.next_realm += 1;
        window.borrow_mut().realm = self.next_realm;
        let info = ContextInfo {
            id: frame.id,
            url: "about:blank".into(),
            realm: Some(self.next_realm),
            parent: Some(frame.parent),
        };
        self.contexts.push(BrowsingContext {
            info,
            js,
            window,
            navigation: None,
            history: History {
                entries: vec![Entry {
                    position: js::Position::default(),
                    url: None,
                    state: None,
                    document: self.next_realm,
                }],
                index: 0,
            },
            pointer: (0.0, 0.0),
            buttons: Vec::new(),
            keys: Vec::new(),
            element: Some(frame.element),
            waking: false,
            attended_until: Instant::now() + self.attention,
            worker: None,
        });
        let target = match source {
            _ if !load => return,
            // The document of the parent asks for it.
            FrameSource::Url(target) => match &base {
                Some(parent) => {
                    let (origin, referrer) = (parent.origin(), parent.clone());
                    let sent = Sent { origin, referrer, post: None, user: false };
                    Target::Follow(target, Box::new(sent))
                }
                None => Target::Fetch(target),
            },
            FrameSource::Inline(source) => {
                Target::Inline { url: "about:srcdoc".into(), base, source }
            }
            FrameSource::Blank => return,
        };
        if let Ok(context) = self.context(id) {
            context.waking = true;
        }
        // What an iframe shows first takes the place of its blank document.
        let started = NavigationWait::Started;
        self.start_navigation(id, target, Handling::Replace, started, Box::new(|_| {}));
    }

    /// The context's navigation has ended, one way or another: what waited
    /// for the iframe's document can go on.
    fn settled(&mut self, id: &str) {
        let attention = self.attention;
        if let Ok(context) = self.context(id) {
            context.waking = false;
            // A page sets itself up with timers right after it has loaded.
            context.attended_until = context.attended_until.max(Instant::now() + attention);
        }
        self.find_frames(id);
        self.retry_parked();
    }

    fn close_context(&mut self, id: &str) -> Result<()> {
        let index = self
            .contexts
            .iter()
            .position(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        let _ = index;
        self.destroy(id, None);
        self.retry_parked();
        Ok(())
    }

    fn context(&mut self, id: &str) -> Result<&mut BrowsingContext> {
        self.contexts
            .iter_mut()
            .find(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))
    }

    /// Starts a navigation. `reply` is called when it has come as far as
    /// `wait` asks for, or has failed.
    fn navigate(&mut self, id: &str, input: &str, wait: NavigationWait, reply: NavigationReply) {
        if let Err(error) = self.context(id) {
            return reply(Err(error));
        }
        // Like Chromium, the URL is not resolved against the current document:
        // a relative URL is an invalid argument.
        let target = match url::parse(input, None) {
            Ok(target) if target.href == "about:blank" => {
                Target::Inline { url: target.href, base: None, source: String::new() }
            }
            Ok(_) => match url::parse_fetchable(input, None) {
                Ok(target) => Target::Fetch(target),
                Err(error) => return reply(Err(EngineError::NavigationFailed(error.reason()))),
            },
            Err(UrlError::Invalid(reason)) => return reply(Err(EngineError::InvalidUrl(reason))),
            Err(UrlError::Unsupported(reason)) => {
                return reply(Err(EngineError::NavigationFailed(reason)));
            }
        };
        let Ok(context) = self.context(id) else { return };
        if let Target::Fetch(target) = &target {
            // To a fragment of the document that is shown: nothing is loaded.
            let mut window = context.window.borrow_mut();
            if window.is_fragment_of_document(target) {
                window.go_to_fragment(target.clone(), false);
                let moved = window.moves.pop();
                drop(window);
                if let Some(Move::Fragment { replace, from, to, saved }) = moved {
                    reply(Ok(self.fragment_navigated(id, replace, &from, to, saved)));
                }
                return;
            }
        }
        // Navigating to the URL that is shown replaces its entry, as in Chromium.
        let handling = match &target {
            Target::Fetch(target) if context.history.current().href() == target.href => {
                Handling::Replace
            }
            _ => Handling::Push,
        };
        self.start_navigation(id, target, handling, wait, reply);
    }

    /// The top-level context that the context is shown in.
    fn top_context(&self, id: &str) -> ContextId {
        let mut top = id;
        while let Some(parent) = self
            .contexts
            .iter()
            .find(|context| context.info.id == top)
            .and_then(|context| context.info.parent.as_deref())
        {
            top = parent;
        }
        top.to_owned()
    }

    /// Tells the documents that share a storage area with one that changed it
    /// (HTML §12.2.1 "broadcast"): a `storage` event at each window.
    fn broadcast_storage(&mut self) {
        // A listener may change the storage again.
        for _ in 0..8 {
            let changes = std::mem::take(&mut self.storage.borrow_mut().changes);
            if changes.is_empty() {
                return;
            }
            for change in changes {
                let optional = |text: &Option<String>| match text {
                    Some(text) => js_string(text),
                    None => "null".into(),
                };
                let code = format!(
                    "__kasumi.storageChanged({},{},{},{},{})",
                    change.top_context.is_some(),
                    optional(&change.key),
                    optional(&change.old),
                    optional(&change.new),
                    js_string(&change.url),
                );
                for context in &mut self.contexts {
                    let told = {
                        let window = context.window.borrow();
                        let same_origin =
                            window.url.as_ref().is_some_and(|url| url.origin() == change.origin);
                        let same_top_context = change
                            .top_context
                            .as_ref()
                            .is_none_or(|top_context| *top_context == window.top_context);
                        window.realm != change.source && same_origin && same_top_context
                    };
                    if told {
                        context.evaluate(&code);
                    }
                }
            }
        }
    }

    /// Has the documents with targets of an `IntersectionObserver` or a
    /// `ResizeObserver` look at
    /// them again, if they have changed since they last did. This is the
    /// only place such a document is laid out without being asked.
    fn check_observers(&mut self) {
        // A document that has been scrolled is told so first, once for all
        // the moves since the last time.
        for context in &mut self.contexts {
            if std::mem::take(&mut context.window.borrow_mut().scrolled) {
                context.evaluate("__kasumi.scrolled()");
            }
        }
        // What an observer is told may change the document again.
        for round in 0..4 {
            let mut checked = false;
            for context in &mut self.contexts {
                {
                    let mut window = context.window.borrow_mut();
                    let key = (window.styles_key(), window.scroll);
                    if !window.observing || window.observed == Some(key) {
                        continue;
                    }
                    if round == 3 {
                        // More than that waits for the next turn of the loop.
                        window.wake_at(Instant::now());
                        continue;
                    }
                    window.observed = Some(key);
                }
                checked = true;
                context.evaluate("__kasumi.checkObservers()");
            }
            if !checked {
                break;
            }
        }
    }

    /// The site of the top-level document that the context is shown in.
    fn top_site(&self, id: &str) -> String {
        let mut context = self.contexts.iter().find(|context| context.info.id == id);
        while let Some(parent) = context.and_then(|context| context.info.parent.as_deref()) {
            context = self.contexts.iter().find(|context| context.info.id == parent);
        }
        context.map_or("null".into(), |context| context.window.borrow().top_site())
    }

    /// Fetches the document of the history entry at `index` again and shows
    /// it for that entry.
    fn revisit(&mut self, id: &str, index: usize, wait: NavigationWait, reply: NavigationReply) {
        let Ok(context) = self.context(id) else { return };
        let target = match &context.history.entries[index].url {
            Some(url) => Target::Fetch(url.clone()),
            None => Target::Inline { url: "about:blank".into(), base: None, source: String::new() },
        };
        self.start_navigation(id, target, Handling::Traverse(index), wait, reply);
    }

    /// Moves `delta` entries through the context's history.
    fn traverse(&mut self, id: &str, delta: i64) -> Result<()> {
        let context = self.context(id)?;
        let history = &mut context.history;
        let index = (history.index as i64)
            .checked_add(delta)
            .filter(|index| (0..history.entries.len() as i64).contains(index));
        let Some(index) = index.map(|index| index as usize) else {
            return Err(EngineError::NoSuchHistoryEntry(delta));
        };
        if delta == 0 {
            return Ok(());
        }
        if history.entries[index].document != history.current().document {
            self.revisit(id, index, NavigationWait::Started, Box::new(|_| {}));
            return Ok(());
        }
        history.entries[history.index].position = context.window.borrow().position();
        let position = history.entries[index].position;
        // Another entry of the same document: it stays, and is told.
        history.index = index;
        let entry = history.current();
        let (url, state) = (entry.url.clone(), entry.state.clone());
        let view = history.view();
        let from = {
            let mut window = context.window.borrow_mut();
            let from = window.href();
            window.url = url;
            window.history = view;
            from
        };
        let to = context.history.current().href();
        context.info.url = to.clone();
        let info = self.next_navigation_info(id, &to);
        self.emit(Event::FragmentNavigated(info));
        self.traversed(id, state.as_deref(), &from, &to);
        self.context(id)?.window.borrow_mut().restore_position(position);
        Ok(())
    }

    /// A navigation that is over as soon as it has begun.
    fn next_navigation_info(&mut self, id: &str, url: &str) -> NavigationInfo {
        self.next_navigation += 1;
        NavigationInfo {
            context: id.to_owned(),
            navigation: format!("navigation-{}", self.next_navigation),
            url: url.to_owned(),
            at: SystemTime::now(),
        }
    }

    /// Tells the context's document that it is shown for another entry of
    /// the history now (`popstate`, `hashchange`).
    fn traversed(&mut self, id: &str, state: Option<&str>, from: &str, to: &str) {
        let Ok(context) = self.context(id) else { return };
        let state = state.map_or("null".to_owned(), js_string);
        context.fire("traversed", &format!("{state}, {}, {}", js_string(from), js_string(to)));
    }

    /// The page has navigated to a fragment of its document: the history
    /// follows, and the document and whoever listens are told.
    fn fragment_navigated(
        &mut self,
        id: &str,
        replace: bool,
        from: &str,
        to: Url,
        saved: js::Position,
    ) -> NavigationInfo {
        let href = to.href.clone();
        if let Ok(context) = self.context(id) {
            let document = context.history.current().document;
            context.history.entries[context.history.index].position = saved;
            let position = js::Position { scroll: None, manual: saved.manual };
            let entry = Entry { position, url: Some(to), state: None, document };
            match replace {
                true => context.history.entries[context.history.index] = entry,
                false => context.history.push(entry),
            }
            context.info.url = href.clone();
        }
        let info = self.next_navigation_info(id, &href);
        self.emit(Event::FragmentNavigated(info.clone()));
        self.traversed(id, None, from, &href);
        info
    }

    fn start_navigation(
        &mut self,
        id: &str,
        target: Target,
        handling: Handling,
        wait: NavigationWait,
        reply: NavigationReply,
    ) {
        if let Ok(context) = self.context(id) {
            context.fire("beforeUnload", "");
        }
        let previous = self.context(id).ok().and_then(|context| context.navigation.take());

        self.next_navigation += 1;
        let mut navigation = Navigation {
            id: format!("navigation-{}", self.next_navigation),
            url: match &target {
                Target::Fetch(url) | Target::Follow(url, _) => url.href.clone(),
                Target::Inline { url, .. } => url.clone(),
            },
            waiting: Some((wait, reply)),
            stage: Stage::Requested(None),
            handling,
        };
        let info = navigation.info(id);
        self.emit(Event::NavigationStarted(info.clone()));
        // The navigation that was under way gives way to this one.
        if let Some(previous) = previous {
            self.abort(id, previous);
        }
        navigation.reached(NavigationWait::Started, &info);

        // The top-level document of an iframe's context decides its cookies.
        let top = match self.context(id) {
            Ok(context) if context.info.parent.is_some() => Some(self.top_site(id)),
            _ => None,
        };
        match target {
            Target::Fetch(target) => {
                let mut asker = Asker::navigation(None, top, true);
                let (client, jar) = (&mut self.client, &self.jar);
                let request = dispatch(client, jar, &mut asker, "GET", &target, plain(), &[]);
                let purpose = Purpose::Document(None);
                let load = Load::new(id.to_owned(), purpose, target.clone(), "GET", asker);
                self.fetches.insert(request, load);
                navigation.stage = Stage::Requested(Some(target));
                if let Ok(context) = self.context(id) {
                    context.navigation = Some(navigation);
                }
            }
            Target::Follow(target, sent) => {
                let mut asker = Asker::navigation(Some(sent.referrer.clone()), top, sent.user);
                let (method, headers, body) = sent.request(&target);
                let (client, jar) = (&mut self.client, &self.jar);
                let request = dispatch(client, jar, &mut asker, method, &target, headers, body);
                let purpose = Purpose::Document(Some(sent));
                let load = Load::new(id.to_owned(), purpose, target.clone(), method, asker);
                self.fetches.insert(request, load);
                navigation.stage = Stage::Requested(Some(target));
                if let Ok(context) = self.context(id) {
                    context.navigation = Some(navigation);
                }
            }
            Target::Inline { base, source, .. } => {
                navigation.stage = Stage::Requested(base);
                if let Ok(context) = self.context(id) {
                    context.navigation = Some(navigation);
                }
                self.commit(id, &source);
            }
        }
    }

    /// Gives up the context's navigation, if one is under way.
    fn abort(&mut self, id: &str, navigation: Navigation) {
        self.cancel_fetches(id);
        self.emit(Event::NavigationAborted(navigation.info(id)));
        if let Some((_, reply)) = navigation.waiting {
            reply(Err(EngineError::NavigationAborted));
        }
        if let Ok(context) = self.context(id) {
            context.waking = false;
        }
        self.retry_parked();
    }

    /// Abandons every request made for the context's current document.
    fn cancel_fetches(&mut self, id: &str) {
        let client = &mut self.client;
        self.fetches.retain(|request, Load { context, .. }| {
            if context == id {
                client.cancel(*request);
            }
            context != id
        });
        self.deferred.remove(id);
        if let Ok(context) = self.context(id) {
            for sheet in context.window.borrow_mut().stylesheets.values_mut() {
                if matches!(sheet, Stylesheet::Loading) {
                    *sheet = Stylesheet::Failed;
                }
            }
        }
    }

    /// A part of a response to a script's request has arrived.
    fn part(&mut self, request: RequestId, part: Part) {
        let head = match part {
            Part::Head(head) => head,
            Part::Body(bytes) => {
                let Some(load) = self.fetches.get(&request) else { return };
                let (Purpose::Script(script, _), Some(true)) = (&load.purpose, load.headed) else {
                    return;
                };
                // The bytes go over as a binary string.
                let binary: String = bytes.iter().map(|byte| char::from(*byte)).collect();
                let arguments = format!("{script}, {}", js_string(&binary));
                let id = load.context.clone();
                if let Ok(context) = self.context(&id) {
                    context.fire("fetchedBody", &arguments);
                }
                return;
            }
        };
        let Some(load) = self.fetches.remove(&request) else { return };
        load.asker.receive(&self.jar, &load.method, &load.url, &head);
        // A redirect is followed, and what is left of its response is not needed.
        let Some((mut load, Ok(head))) = self.redirected(load, Ok(head)) else {
            return self.client.cancel(request);
        };
        let Purpose::Script(script, fetch) = &load.purpose else { return };
        let (script, id) = (*script, load.context.clone());
        let exposure = match fetch.check_response(&head) {
            Ok(exposure) => exposure,
            Err(reason) => {
                self.client.cancel(request);
                return self.fail_request(&id, script, fetch, &reason);
            }
        };
        let headers: String = fetch
            .visible_headers(&head, exposure)
            .iter()
            .map(|(name, value)| format!("{name}: {value}\n"))
            .collect();
        // An opaque response shows nothing of what arrived.
        let arguments = match exposure {
            Exposure::Opaque => format!("{script}, \"opaque\", 0, \"\", \"\", \"\", false"),
            _ => format!(
                "{script}, {}, {}, {}, {}, {}, {}",
                js_string(exposure.name()),
                head.status,
                js_string(&head.status_text),
                js_string(fetch.url.without_fragment()),
                js_string(&headers),
                fetch.redirects > 0,
            ),
        };
        load.headed = Some(!matches!(exposure, Exposure::Opaque));
        self.fetches.insert(request, load);
        if let Ok(context) = self.context(&id) {
            context.fire("fetched", &arguments);
        }
    }

    /// A response has arrived, or its request has failed.
    fn receive(&mut self, request: RequestId, response: std::result::Result<Response, String>) {
        let Some(load) = self.fetches.remove(&request) else { return };
        if load.headed.is_some() {
            // The end of a response that the script has been getting in parts.
            let Purpose::Script(script, fetch) = &load.purpose else { return };
            if let Err(reason) = &response {
                warn(&format!("the response from {} broke off: {reason}", fetch.url.href));
            }
            if let Ok(context) = self.context(&load.context) {
                context.fire("fetchedEnd", &format!("{script}, {}", response.is_err()));
            }
            return;
        }
        // Whatever the response is, and wherever it leads, it may set cookies.
        if let Ok(response) = &response {
            load.asker.receive(&self.jar, &load.method, &load.url, response);
        }
        // HTTP redirects are followed here, whatever the response is for.
        let (load, response) = match self.redirected(load, response) {
            Some(received) => received,
            None => return,
        };
        let Load { context: id, purpose, asker, .. } = load;
        let Ok(context) = self.context(&id) else { return };
        // A subresource that cannot be loaded contributes nothing.
        let document_url = context.info.url.clone();
        let text = |response: std::result::Result<Response, String>| {
            let response =
                response.ok().filter(|response| (200..300).contains(&response.status))?;
            let content_type = response.header("content-type");
            let declared = encoding::declared_by_resource(content_type, &response.body);
            let (text, warning) = encoding::decode(&response.body, declared.as_ref());
            if let Some(warning) = warning {
                warn(&format!("a resource of {document_url}: {warning}"));
            }
            Some(text)
        };
        match purpose {
            Purpose::Document(_) => match response {
                Ok(response) => {
                    let content_type = response.header("content-type");
                    let declared = encoding::declared_by_document(content_type, &response.body);
                    let (source, warning) = encoding::decode(&response.body, declared.as_ref());
                    if let (Some(warning), Some(navigation)) = (warning, &context.navigation) {
                        warn(&format!("{}: {warning}", navigation.url));
                    }
                    self.commit(&id, &source);
                }
                Err(reason) => {
                    let Some(navigation) = context.navigation.take() else { return };
                    self.emit(Event::NavigationFailed(navigation.info(&id)));
                    if let Some((_, reply)) = navigation.waiting {
                        reply(Err(EngineError::NavigationFailed(reason)));
                    }
                    self.settled(&id);
                }
            },
            Purpose::BlockingScript(script) => {
                if let Some(code) = text(response) {
                    context.run_script(script, &code, &load.url.href, 1);
                }
                if let Some(Navigation { stage: Stage::Parsing { blocked, .. }, .. }) =
                    &mut context.navigation
                {
                    *blocked = false;
                }
                self.advance(&id);
            }
            Purpose::InsertedScript(script, realm) => {
                // The document may have been replaced meanwhile.
                if context.info.realm != realm {
                    return;
                }
                {
                    let mut window = context.window.borrow_mut();
                    window.loading_scripts = window.loading_scripts.saturating_sub(1);
                }
                let code = text(response);
                if let Some(code) = &code {
                    context.run_script(script, code, &load.url.href, 1);
                }
                // HTML §4.12.1.1 execute the script element: load, or error.
                context.fire("scriptLoaded", &format!("{}, {}", script.index(), code.is_some()));
                self.advance(&id);
            }
            Purpose::WorkerScript => {
                let Some(worker) = &mut context.worker else { return };
                match text(response) {
                    Some(code) => {
                        worker.loading = false;
                        let url = Some(load.url.href.as_str());
                        if let Err(exception) =
                            context.js.evaluate_reporting(&code, url, 1, REPORTER)
                        {
                            js::report(&exception);
                        }
                        // The messages that were posted meanwhile are due.
                        context.window.borrow_mut().wake_at(Instant::now());
                    }
                    None => {
                        // HTML §10.2.5: a script that cannot be fetched is an
                        // error event at the Worker object.
                        let (owner, realm, number) =
                            (worker.owner.clone(), worker.owner_realm, worker.number);
                        if let Some(index) = self.worker_index(&owner, number) {
                            self.end_worker(index);
                        }
                        let owner = self.contexts.iter_mut().find(|c| c.info.id == owner);
                        if let Some(owner) = owner.filter(|owner| owner.info.realm == realm) {
                            owner.fire("workerSaid", &format!("{number}, \"failed\", \"\""));
                        }
                    }
                }
            }
            Purpose::DeferredScript(index) => {
                if let Some(slot) = self.deferred.get_mut(&id).and_then(|list| list.get_mut(index))
                    && let Deferred::Loading(script) = *slot
                {
                    let ready = |code| Deferred::Ready(script, code, load.url.href);
                    *slot = text(response).map_or(Deferred::Failed, ready);
                }
                self.advance(&id);
            }
            Purpose::Preflight(script, fetch) => {
                let allowed = response.and_then(|response| fetch.check_preflight(&response));
                match allowed {
                    Ok(allowance) => {
                        let key = (fetch.origin.clone(), fetch.url.href.clone());
                        self.preflights.insert(key, allowance);
                        self.send(&id, script, fetch, asker);
                    }
                    Err(reason) => self.fail_request(&id, script, &fetch, &reason),
                }
            }
            // The requests of scripts are streamed (`part`): one that ends
            // without its head has failed.
            Purpose::Script(script, fetch) => {
                let reason = response.err().unwrap_or_else(|| "the response has no head".into());
                self.fail_request(&id, script, &fetch, &reason);
            }
            Purpose::Stylesheet(href) => {
                let sheet = text(response).map_or(Stylesheet::Failed, Stylesheet::Loaded);
                let loaded = matches!(sheet, Stylesheet::Loaded(_));
                let links: Vec<NodeId> = {
                    let window = &mut *context.window.borrow_mut();
                    let (arrived, waiting) =
                        window.awaited_sheets.drain(..).partition(|(_, awaited)| *awaited == href);
                    window.awaited_sheets = waiting;
                    window.stylesheets.insert(href.clone(), sheet);
                    arrived
                        .into_iter()
                        .map(|(link, _)| link)
                        .filter(|link| {
                            window.document.is_inclusive_ancestor(Document::ROOT, *link)
                                && js::sheet_of(window, *link).is_some_and(|url| url.href == href)
                        })
                        .collect()
                };
                for link in links {
                    context.fire("sheetLoaded", &format!("{}, {loaded}", link.index()));
                }
                self.advance(&id);
                self.retry_parked();
            }
        }
    }

    /// The document of the context's navigation has arrived: the context
    /// shows it from now on, in a new realm.
    fn commit(&mut self, id: &str, source: &str) {
        if let Ok(context) = self.context(id) {
            context.fire("pageHide", "");
        }
        // What the previous document was still loading is of no use any more,
        // and neither are the contexts of its iframes.
        self.cancel_fetches(id);
        self.destroy_children(id);
        self.abandon_answers(id, || EngineError::DocumentUnloaded);
        self.next_realm += 1;
        let realm_id = self.next_realm;
        let (jar, top_site) = (self.jar.clone(), self.top_site(id));
        let (storage, top_context) = (self.storage.clone(), self.top_context(id));
        // The document the context's iframe is in, if it is an iframe's.
        let embedder = self.contexts.iter().find(|c| c.info.id == id).and_then(|child| {
            let parent = child.info.parent.as_deref()?;
            let parent = self.contexts.iter().find(|c| c.info.id == parent)?;
            let url = parent.window.borrow().url.clone();
            Some((parent.info.id.clone(), child.element?, parent.js.global(), url))
        });
        let Ok(context) = self.context(id) else { return };
        let Some(navigation) = &mut context.navigation else { return };
        let Stage::Requested(target) = &mut navigation.stage else { return };
        let target = target.take();

        // Outside of `Parser::run`, the tree under construction lives in the
        // window, where scripts and other requests find it.
        let mut parser = html::Parser::new(source);
        let top_site = context.info.parent.is_some().then_some(top_site);
        let realm = realm_id;
        let mut window =
            Window { url: target, jar, storage, top_context, realm, top_site, ..Window::default() };
        let reached =
            embedder.as_ref().is_some_and(|(.., url)| reachable(window.url.as_ref(), url.as_ref()));
        if reached {
            window.embedder =
                embedder.as_ref().map(|(_, element, global, _)| (global.clone(), *element));
        }
        std::mem::swap(parser.document_mut(), &mut window.document);
        // The history takes the document in.
        let history = &mut context.history;
        history.entries[history.index].position = context.window.borrow().position();
        let entry = Entry {
            position: js::Position::default(),
            url: window.url.clone(),
            state: None,
            document: realm_id,
        };
        match navigation.handling {
            Handling::Push => history.push(entry),
            Handling::Replace => history.entries[history.index] = entry,
            Handling::Traverse(index) => {
                // The entries scripts added to the document that was shown
                // for this entry belong to the new one now.
                let old = history.entries[index].document;
                let same = |entry: &Entry| entry.document == old;
                let first = (0..index).rev().take_while(|at| same(&history.entries[*at])).last();
                let last = (index..history.entries.len())
                    .take_while(|at| same(&history.entries[*at]))
                    .last();
                for entry in &mut history.entries[first.unwrap_or(index)..=last.unwrap_or(index)] {
                    entry.document = realm_id;
                }
                history.entries[index].url = entry.url;
                history.index = index;
            }
        }
        window.history = history.view();
        navigation.stage = Stage::Parsing { parser: Box::new(parser), blocked: false };
        context.info.url = navigation.url.clone();
        let info = navigation.info(id);
        context.show(window, realm_id);
        let global = context.js.global();
        if let Some((parent, element, ..)) = embedder
            && let Some(parent) = self.contexts.iter().find(|c| c.info.id == parent)
        {
            let mut window = parent.window.borrow_mut();
            if reached {
                window.opaque_frames.remove(&element);
                window.frame_globals.insert(element, global);
            } else {
                window.frame_globals.remove(&element);
                window.opaque_frames.insert(element);
            }
        }
        self.emit(Event::NavigationCommitted(info));
        self.retry_parked();
        self.advance(id);
    }

    /// Moves the context's navigation as far as it goes without waiting:
    /// parsing and running scripts (HTML §4.12.1.1 Processing model), then the
    /// end of parsing (§13.2.7 The end).
    fn advance(&mut self, id: &str) {
        let Some(context) = self.contexts.iter_mut().find(|c| c.info.id == id) else { return };
        let Some(mut navigation) = context.navigation.take() else { return };

        while let Stage::Parsing { parser, blocked: false } = &mut navigation.stage {
            let (script, recorded) = {
                let window = &mut *context.window.borrow_mut();
                // What the last script wrote comes before the rest of the input.
                let written = std::mem::take(&mut window.written);
                if !written.is_empty() {
                    parser.write(&written);
                }
                parser.define(&window.custom_names);
                std::mem::swap(parser.document_mut(), &mut window.document);
                if window.observe_parser {
                    parser.document_mut().insertions = Some(Vec::new());
                }
                let script = parser.run();
                std::mem::swap(parser.document_mut(), &mut window.document);
                (script, window.observe_parser)
            };
            // Deliver at the microtask checkpoint before running the script.
            if recorded {
                context.fire("parserAdded", "");
            }
            let (script, line) = match script {
                Some(html::Paused::Script(script, line)) => (script, line),
                // Its constructor and callbacks run before what is in it is parsed.
                Some(html::Paused::Custom(element)) => {
                    context.fire("customParsed", &element.index().to_string());
                    continue;
                }
                None => {
                    navigation.stage = Stage::Parsed;
                    context.sync_patterns();
                    context.fire("setReadyState", "\"interactive\"");
                    break;
                }
            };
            let prepared = prepare_script(&context.window.borrow(), script);
            match prepared {
                None => {}
                Some(Script::Inline(code)) => {
                    context.run_script(script, &code, &navigation.url, line);
                    if context.window.borrow().follow.is_some() {
                        // The script navigates away: the rest of the document
                        // is not needed. `follow_links` takes it from here.
                        context.navigation = Some(navigation);
                        return;
                    }
                }
                // It runs when it arrives, and the parser does not wait.
                Some(Script::Async(source)) => {
                    context.window.borrow_mut().inserted_scripts.push((script, source));
                }
                Some(Script::External { url, defer: false }) => {
                    let mut asker =
                        Asker::resource(&context.window.borrow(), Dest::Script, "no-cors");
                    let (client, jar) = (&mut self.client, &self.jar);
                    let request = dispatch(client, jar, &mut asker, "GET", &url, plain(), &[]);
                    let purpose = Purpose::BlockingScript(script);
                    let load = Load::new(id.to_owned(), purpose, url, "GET", asker);
                    self.fetches.insert(request, load);
                    navigation.stage = match navigation.stage {
                        Stage::Parsing { parser, .. } => Stage::Parsing { parser, blocked: true },
                        other => other,
                    };
                }
                Some(Script::External { url, defer: true }) => {
                    let list = self.deferred.entry(id.to_owned()).or_default();
                    let mut asker =
                        Asker::resource(&context.window.borrow(), Dest::Script, "no-cors");
                    let (client, jar) = (&mut self.client, &self.jar);
                    let request = dispatch(client, jar, &mut asker, "GET", &url, plain(), &[]);
                    let purpose = Purpose::DeferredScript(list.len());
                    let load = Load::new(id.to_owned(), purpose, url, "GET", asker);
                    self.fetches.insert(request, load);
                    list.push(Deferred::Loading(script));
                }
            }
        }
        request_stylesheets(context, &mut self.client, &mut self.fetches);

        if matches!(navigation.stage, Stage::Parsed) {
            let pending = self.deferred.get(id).is_some_and(|list| {
                list.iter().any(|script| matches!(script, Deferred::Loading(_)))
            });
            if !pending {
                // Deferred scripts run before DOMContentLoaded.
                for script in self.deferred.remove(id).unwrap_or_default() {
                    if let Deferred::Ready(script, code, url) = script {
                        context.run_script(script, &code, &url, 1);
                    }
                }
                context.fire("fire", "\"document\", \"DOMContentLoaded\", true");
                let info = navigation.info(id);
                emit(&mut self.subscribers, Event::DomContentLoaded(info.clone()));
                navigation.reached(NavigationWait::Interactive, &info);
                navigation.stage = Stage::Interactive;
                // Those scripts may have added style sheets.
                request_stylesheets(context, &mut self.client, &mut self.fetches);
            }
        }
        if matches!(navigation.stage, Stage::Interactive)
            && !context.window.borrow().awaits_stylesheets()
            && !context.window.borrow().awaits_scripts()
        {
            context.fire("setReadyState", "\"complete\"");
            context.fire("fire", "\"window\", \"load\", false");
            context.fire("pageShow", "");
            let position = context.history.current().position;
            context.window.borrow_mut().restore_position(position);
            context.fire("autofocus", "");
            context.fire("refresh", "");
            // The contexts of the document's iframes are announced before its load.
            self.find_frames(id);
            let info = navigation.info(id);
            self.emit(Event::Load(info.clone()));
            navigation.reached(NavigationWait::Complete, &info);
            self.settled(id);
        } else {
            context.navigation = Some(navigation);
        }
    }

    /// Performs mouse input in a context. The element under the pointer is
    /// looked up anew for every press and release, since the handlers of one
    /// event may change the page before the next.
    fn pointer(&mut self, id: &str, actions: &[PointerAction]) -> Result<()> {
        for action in actions {
            let context = self
                .contexts
                .iter_mut()
                .find(|c| c.info.id == id)
                .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
            let (function, button) = match *action {
                PointerAction::Wheel { x, y, delta_x, delta_y } => {
                    let scroll = context.window.borrow().scroll;
                    if x + f64::from(scroll.0) < 0.0 || y + f64::from(scroll.1) < 0.0 {
                        return Err(EngineError::OutOfBounds);
                    }
                    let author = request_stylesheets(context, &mut self.client, &mut self.fetches);
                    let target = {
                        let window = context.window.borrow();
                        layout::hit(
                            &lay_out(&window, &author),
                            &window.document,
                            &window.styles(&author),
                            x as f32,
                            y as f32,
                            window.scroll,
                        )
                    };
                    // Over nothing that is laid out, the wheel still turns for the document.
                    let target = target.map_or(-1, |node| node.index() as i64);
                    context.window.borrow_mut().user_active = true;
                    context.fire("wheel", &format!("{target}, {x}, {y}, {delta_x}, {delta_y}"));
                    context.window.borrow_mut().user_active = false;
                    continue;
                }
                PointerAction::Move { x, y } | PointerAction::MoveBy { x, y } => {
                    let relative = matches!(action, PointerAction::MoveBy { .. });
                    let (from_x, from_y) = if relative { context.pointer } else { (0.0, 0.0) };
                    let (x, y) = (from_x + x, from_y + y);
                    // The point is in the viewport, but need not be inside
                    // it: any point of the document can be reached, also
                    // below the viewport, without scrolling to it first.
                    let scroll = context.window.borrow().scroll;
                    if x + f64::from(scroll.0) < 0.0 || y + f64::from(scroll.1) < 0.0 {
                        return Err(EngineError::OutOfBounds);
                    }
                    context.pointer = (x, y);
                    ("pointerMove", 0)
                }
                PointerAction::Down { button } => {
                    if context.buttons.contains(&button) {
                        continue;
                    }
                    context.buttons.push(button);
                    ("pointerDown", button)
                }
                PointerAction::Up { button } => {
                    if !context.buttons.contains(&button) {
                        continue;
                    }
                    context.buttons.retain(|held| *held != button);
                    ("pointerUp", button)
                }
            };
            let (x, y) = context.pointer;
            let author = request_stylesheets(context, &mut self.client, &mut self.fetches);
            let target = {
                let window = context.window.borrow();
                layout::hit(
                    &lay_out(&window, &author),
                    &window.document,
                    &window.styles(&author),
                    x as f32,
                    y as f32,
                    window.scroll,
                )
            };
            if function == "pointerMove" {
                // What the pointer is over is what `:hover` matches. Over
                // nothing that is laid out, the page is still told what the
                // pointer has left.
                context.window.borrow_mut().hovered = target;
                let target = target.map_or(-1, |node| node.index() as i64);
                context.fire(function, &format!("{target}, {x}, {y}"));
                continue;
            }
            // Nothing is laid out where the pointer is: nothing to tell.
            if let Some(target) = target {
                context.window.borrow_mut().user_active = true;
                context.fire(function, &format!("{}, {x}, {y}, {button}", target.index()));
                context.window.borrow_mut().user_active = false;
            }
        }
        Ok(())
    }

    /// Carries out what scripts have done to the history, and starts the
    /// navigations that links, forms and scripts asked for.
    fn follow_links(&mut self) {
        // Telling a document that it moved may make it move again.
        for _ in 0..8 {
            let moved: Vec<(ContextId, Vec<Move>)> = self
                .contexts
                .iter()
                .filter_map(|context| {
                    let moves = std::mem::take(&mut context.window.borrow_mut().moves);
                    (!moves.is_empty()).then(|| (context.info.id.clone(), moves))
                })
                .collect();
            if moved.is_empty() {
                break;
            }
            for (id, moves) in moved {
                for step in moves {
                    self.record(&id, step);
                }
            }
        }
        for context in &self.contexts {
            let mut window = context.window.borrow_mut();
            if !window.moves.is_empty() {
                // More than that waits for the next turn of the loop.
                window.wake_at(Instant::now());
            }
        }

        let followed: Vec<(ContextId, Target, Handling)> = self
            .contexts
            .iter()
            .filter_map(|context| {
                let mut window = context.window.borrow_mut();
                let submission = window.follow.take()?;
                // Like Chromium, a document that leaves before it has loaded
                // leaves no entry behind, and neither does one that is
                // asked for again.
                let again = submission.post.is_none()
                    && window.url.as_ref().is_some_and(|url| url.href == submission.url.href);
                let handling = match submission.replace || context.navigation.is_some() || again {
                    true => Handling::Replace,
                    false => Handling::Push,
                };
                // A document without a URL of its own says nothing about itself.
                let target = match &window.url {
                    Some(referrer) => {
                        let (origin, referrer) = (referrer.origin(), referrer.clone());
                        let (post, user) = (submission.post, submission.user);
                        let sent = Sent { origin, referrer, post, user };
                        Target::Follow(submission.url, Box::new(sent))
                    }
                    None => Target::Fetch(submission.url),
                };
                Some((context.info.id.clone(), target, handling))
            })
            .collect();
        for (id, target, handling) in followed {
            self.start_navigation(&id, target, handling, NavigationWait::Started, Box::new(|_| {}));
        }
    }

    /// Brings the context's history up to date with what a script of its
    /// document did.
    fn record(&mut self, id: &str, step: Move) {
        match step {
            Move::State { saved, replace, url, state } => {
                let Ok(context) = self.context(id) else { return };
                let document = context.history.current().document;
                context.history.entries[context.history.index].position = saved;
                let entry = Entry { position: saved, url, state, document };
                let href = entry.href();
                match replace {
                    true => context.history.entries[context.history.index] = entry,
                    false => context.history.push(entry),
                }
                context.info.url = href.clone();
                let info = HistoryInfo { context: id.to_owned(), url: href, at: SystemTime::now() };
                self.emit(Event::HistoryUpdated(info));
            }
            Move::Fragment { replace, from, to, saved } => {
                self.fragment_navigated(id, replace, &from, to, saved);
            }
            Move::Go(0) => {
                let Ok(context) = self.context(id) else { return };
                let index = context.history.index;
                self.revisit(id, index, NavigationWait::Started, Box::new(|_| {}));
            }
            // Beyond the ends of the history there is nowhere to go.
            Move::Go(delta) => {
                let _ = self.traverse(id, delta);
            }
        }
    }

    /// The author style sheets of the context's document, or `None` while
    /// some of them are still on their way.
    fn styles(&mut self, id: &str) -> Result<Option<Rc<AuthorStyles>>> {
        let context = self
            .contexts
            .iter_mut()
            .find(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        // The document may have gained style sheets since they were last looked for.
        let author = request_stylesheets(context, &mut self.client, &mut self.fetches);
        Ok((!context.window.borrow().awaits_stylesheets()).then_some(author))
    }

    fn retry_parked(&mut self) {
        for request in std::mem::take(&mut self.parked) {
            self.handle(request);
        }
    }

    /// A request addresses the context: its document is attended for a while,
    /// and the other documents of the same page (the frames around it) no
    /// longer are. Nobody looks at several frames at once.
    fn attend(&mut self, id: &str) {
        let now = Instant::now();
        let root = |runtime: &Runtime, id: &str| {
            let mut current = id.to_owned();
            while let Some(parent) = runtime
                .contexts
                .iter()
                .find(|context| context.info.id == current)
                .and_then(|context| context.info.parent.clone())
            {
                current = parent;
            }
            current
        };
        let window = root(self, id);
        let others: Vec<ContextId> = self
            .contexts
            .iter()
            .filter(|context| {
                context.info.id != id
                    && (context.info.parent.is_some() || context.info.id == window)
            })
            .map(|context| context.info.id.clone())
            .filter(|other| root(self, other) == window)
            .collect();
        let until = now + self.attention;
        for context in &mut self.contexts {
            if context.info.id == id {
                if context.attended_until <= now {
                    // Timers that were held back are looked at again right away.
                    context.window.borrow_mut().wake_at(now);
                }
                context.attended_until = until;
            } else if others.contains(&context.info.id) {
                context.attended_until = context.attended_until.min(now);
            }
        }
    }

    /// Whether the context's document gets its timers as they are due.
    fn is_attended(&self, context: &BrowsingContext, now: Instant) -> bool {
        // A worker is looked at when the document that made it is.
        let context = match &context.worker {
            Some(worker) => {
                let owner = self.contexts.iter().find(|c| c.info.id == worker.owner);
                owner.unwrap_or(context)
            }
            None => context,
        };
        context.navigation.is_some() || now < context.attended_until
    }

    /// When the timers of the context's document run next: when the first is
    /// due or, for an unattended document, at the next shared tick after that.
    fn timer_due(&self, context: &BrowsingContext, now: Instant) -> Option<Instant> {
        let due = context.window.borrow().timer?;
        if self.is_attended(context, now) {
            return Some(due);
        }
        let interval = UNATTENDED_INTERVAL.as_nanos();
        let ticks = due.saturating_duration_since(self.epoch).as_nanos().div_ceil(interval);
        Some(self.epoch + Duration::from_nanos((ticks * interval) as u64))
    }

    /// Runs the timers that are due in every context.
    fn run_timers(&mut self) {
        let now = Instant::now();
        let due: Vec<(usize, bool)> = self
            .contexts
            .iter()
            .enumerate()
            .filter(|(_, context)| self.timer_due(context, now).is_some_and(|due| due <= now))
            .map(|(index, context)| (index, self.is_attended(context, now)))
            .collect();
        for (index, attended) in due {
            let context = &mut self.contexts[index];
            context.window.borrow_mut().timer = None;
            // Animation frames are for documents somebody looks at.
            // One timer for each call, so that the microtasks of one run
            // before the next. -2: more of those that were due together.
            loop {
                match context.js.evaluate(&format!("__kasumi.runTimers({attended})")) {
                    Ok(JsValue::Number(-2.0)) => continue,
                    Ok(JsValue::Number(wait)) if wait >= 0.0 => {
                        context
                            .window
                            .borrow_mut()
                            .wake_at(Instant::now() + Duration::from_millis(wait as u64));
                    }
                    Ok(_) => {}
                    Err(exception) => js::report(&exception),
                }
                break;
            }
        }
    }

    fn emit(&mut self, event: Event) {
        emit(&mut self.subscribers, event);
    }
}

fn emit(subscribers: &mut Vec<Listener>, event: Event) {
    subscribers.retain_mut(|subscriber| subscriber(&event));
}

/// `text` as a JavaScript string literal.
fn js_string(text: &str) -> String {
    let mut literal = String::with_capacity(text.len() + 2);
    literal.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                literal.push('\\');
                literal.push(c);
            }
            // Control characters and the line separators cannot stand in a literal as they are.
            c if c < ' ' || c == '\u{2028}' || c == '\u{2029}' => {
                literal.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => literal.push(c),
        }
    }
    literal.push('"');
    literal
}

/// Lays out the page for the viewport and returns its rectangles.
fn lay_out(window: &Window, author: &AuthorStyles) -> Rc<Vec<layout::Rect>> {
    window.layout(author)
}

fn parse_without_scripts(source: &str) -> Document {
    let mut parser = html::Parser::new(source);
    while parser.run().is_some() {}
    parser.finish()
}

enum Script {
    Inline(String),
    /// `defer`: the script runs once parsing is over.
    External {
        url: Url,
        defer: bool,
    },
    /// `async`: the script is fetched beside the parser and runs when it arrives.
    Async(String),
}

/// What to run for a script element, or `None` if it is not a classic script
/// to execute (HTML §4.12.1.1 "prepare a script").
fn prepare_script(window: &Window, script: NodeId) -> Option<Script> {
    let document = &window.document;
    let element = document.element(script)?;
    let kind = element.attribute("type").unwrap_or("").trim().to_ascii_lowercase();
    let classic = [
        "",
        "text/javascript",
        "application/javascript",
        "text/ecmascript",
        "application/ecmascript",
    ];
    if !classic.contains(&kind.as_str()) || element.attribute("nomodule").is_some() {
        return None;
    }
    let Some(source) = element.attribute("src") else {
        let code: String = document
            .node(script)
            .children
            .iter()
            .filter_map(|child| match &document.node(*child).data {
                NodeData::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // defer and async apply to external scripts only.
        return Some(Script::Inline(code));
    };
    let url = url::parse_fetchable(source, Some(window.url.as_ref()?)).ok()?;
    // HTML §4.12.1.1: async wins over defer.
    if element.attribute("async").is_some() {
        return Some(Script::Async(source.to_owned()));
    }
    let defer = element.attribute("defer").is_some();
    Some(Script::External { url, defer })
}

/// Collects the author style sheets of the context's document, and requests
/// the external ones it refers to that have not been requested before.
fn request_stylesheets(
    context: &mut BrowsingContext,
    client: &mut Client,
    fetches: &mut HashMap<RequestId, Load>,
) -> Rc<AuthorStyles> {
    let window = &mut *context.window.borrow_mut();
    let mut missing = Vec::new();
    let styles = js::author_styles(window, &mut missing);
    for target in missing {
        if window.stylesheets.contains_key(&target.href) {
            continue;
        }
        window.stylesheets.insert(target.href.clone(), Stylesheet::Loading);
        let mut asker = Asker::resource(window, Dest::Style, "no-cors");
        let request = dispatch(client, &window.jar, &mut asker, "GET", &target, plain(), &[]);
        let purpose = Purpose::Stylesheet(target.href.clone());
        fetches.insert(request, Load::new(context.info.id.clone(), purpose, target, "GET", asker));
    }
    styles
}

/// Reports something the user of the engine should know about but that is
/// not an error: the page keeps working, possibly not as its author meant.
fn warn(message: &str) {
    eprintln!("kasumi: warning: {message}");
}
