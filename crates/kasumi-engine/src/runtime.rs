//! The engine thread: owns every browsing context and runs the event loop.
//!
//! Nothing here waits for the network. A request is started, and the loop
//! comes back to whatever it was for when the response has arrived, so one
//! slow server never holds up another context.

use crate::dom::NodeId;
use crate::frames::{FrameSource, frame_operation};
use crate::history::{Entry, History};
use crate::js::storage::WebStorage;
use crate::js::{self, Window};
use crate::loader::{Load, request_stylesheets};
use crate::navigation::{Deferred, Navigation, parse_without_scripts};
use crate::net::cookie::{self, Jar};
use crate::net::fetch::Allowance;
use crate::net::http::{Client, RequestId};
use crate::style::AuthorStyles;
use crate::workers::Worker;
use crate::{
    AxNode, ContextId, ContextInfo, Cookie, EngineError, Event, HelperCall, JsValue, KeyAction,
    NavigationInfo, NavigationWait, PointerAction, Result, Snapshot, a11y, layout, paint, snapshot,
};
use crate::{JsContext, JsReturned};
use kasumi_tls::{Reactor, Waker};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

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

pub(crate) type HelperReply = Box<dyn FnOnce(Result<HelperCall>) + Send>;

/// A helper call whose answer is still to come.
pub(crate) struct PendingAnswer {
    pub(crate) context: ContextId,
    pub(crate) realm: u64,
    pub(crate) reply: HelperReply,
}

/// How to name one context.
pub(crate) enum Lookup {
    Id(ContextId),
    Realm(u64),
}

impl Request {
    /// The context the request is for, if it is for one.
    pub(crate) fn context(&self) -> Option<&str> {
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

pub(crate) struct BrowsingContext {
    pub(crate) info: ContextInfo,
    /// The realm of the document the context shows. `None`, like `window`:
    /// the context of an iframe whose document has not been needed yet. It
    /// costs nothing but this entry: no realm, no request.
    pub(crate) js: Option<JsContext>,
    /// The window of that document. Shared with the host function of `js`.
    /// Never borrowed while script runs.
    pub(crate) window: Option<Rc<RefCell<Window>>>,
    /// The navigation under way, from its start until `load`.
    pub(crate) navigation: Option<Navigation>,
    pub(crate) history: History,
    /// Where the mouse pointer is, and which of its buttons are down.
    pub(crate) pointer: (f64, f64),
    pub(crate) buttons: Vec<u8>,
    /// The keys that are down, as (key, code), in the order they went down.
    pub(crate) keys: Vec<(String, String)>,
    /// The iframe element, in the parent's document, that this context is for.
    pub(crate) element: Option<NodeId>,
    /// The document of the iframe is being loaded because a request needed
    /// it. Requests for the context wait until it has.
    pub(crate) waking: bool,
    /// Until when the document counts as attended: a request for it came
    /// recently, or it has just loaded. After that its timers are thinned out.
    pub(crate) attended_until: Instant,
    /// Set when this is not a browsing context but the realm of a worker
    /// (see [`Worker`]).
    pub(crate) worker: Option<Worker>,
}

impl BrowsingContext {
    /// Replaces the document, and with it the realm.
    pub(crate) fn show(&mut self, window: Window, realm_id: u64) {
        let window = Rc::new(RefCell::new(window));
        self.js = Some(realm(&window));
        self.window = Some(window);
        self.info.realm = Some(realm_id);
    }

    pub(crate) fn evaluate(&mut self, code: &str) {
        if let Some(js) = &mut self.js
            && let Err(exception) = js.evaluate(code)
        {
            js::report(&exception);
        }
    }

    /// Runs the code of a script element (HTML §4.12.1.1 execute the script
    /// element): while it runs, it is the document's current script.
    pub(crate) fn run_script(&mut self, script: NodeId, code: &str, url: &str, line: i32) {
        self.fire("setCurrentScript", &script.index().to_string());
        if let Some(js) = &mut self.js
            && let Err(exception) = js.evaluate_reporting(code, Some(url), line, REPORTER)
        {
            js::report(&exception);
        }
        self.fire("setCurrentScript", "null");
    }

    /// Regular expressions are evaluated in the realm only for documents with patterns.
    pub(crate) fn sync_patterns(&mut self) {
        let Some(window) = &self.window else { return };
        let patterns = {
            let window = window.borrow();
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
    pub(crate) fn fire(&mut self, function: &str, arguments: &str) {
        self.evaluate(&format!("__kasumi.{function}({arguments})"));
    }
}

/// HTML §8.1.4.6: what a script throws is reported to its global object.
pub(crate) const REPORTER: &str = "(error) => __kasumi.uncaught(error)";

/// Creates a realm whose scripts see `window`.
pub(crate) fn realm(window: &Rc<RefCell<Window>>) -> JsContext {
    let mut js = JsContext::new();
    let shared = Rc::clone(window);
    let own = js.global();
    js.set_host_function(
        js::HOST_FUNCTION,
        Box::new(move |arguments| {
            if matches!(arguments.first(), Some(JsValue::String(op)) if op == "fetchFactory") {
                return Ok(JsReturned::Shared(include_str!("js/fetch.js")));
            }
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

pub(crate) struct Runtime {
    pub(crate) client: Client,
    /// The cookies. Windows share it, for `document.cookie`.
    pub(crate) jar: Rc<RefCell<Jar>>,
    /// What scripts keep in `localStorage` and `sessionStorage`.
    pub(crate) storage: Rc<RefCell<WebStorage>>,
    pub(crate) contexts: Vec<BrowsingContext>,
    /// What other origins have allowed in answer to a preflight, by the
    /// origin that asked and the URL it asked about.
    pub(crate) preflights: HashMap<(String, String), Allowance>,
    pub(crate) next_answer: u64,
    /// The helper calls that wait for an answer, by their token.
    pub(crate) answers: HashMap<u64, PendingAnswer>,
    /// The deferred scripts of each context's document, in document order.
    pub(crate) deferred: HashMap<ContextId, Vec<Deferred>>,
    /// The requests under way: which context they belong to, and what for.
    pub(crate) fetches: HashMap<RequestId, Load>,
    /// Requests that are answered once the context's style sheets have arrived.
    pub(crate) parked: Vec<Request>,
    pub(crate) next_context: u64,
    pub(crate) next_realm: u64,
    pub(crate) next_navigation: u64,
    pub(crate) subscribers: Vec<Listener>,
    /// How long a document stays attended after a request for it, or after it loaded.
    pub(crate) attention: Duration,
    /// What the timers of unattended documents are aligned to.
    pub(crate) epoch: Instant,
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
                runtime.run_posted_messages();
                runtime.run_timers();
                runtime.follow_links();
                runtime.adopt_frames();
                runtime.run_workers();
                runtime.start_requests();
                runtime.check_observers();
                runtime.broadcast_storage();
                runtime.deliver_answers();
                let now = Instant::now();
                let wake = runtime
                    .contexts
                    .iter()
                    .filter_map(|context| {
                        if context.window.as_ref()?.borrow().message_pending {
                            return Some(now);
                        }
                        runtime.timer_due(context, now)
                    })
                    .min();
                let timeout = wake.map(|due| due.saturating_duration_since(Instant::now()));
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

pub(crate) fn emit(subscribers: &mut Vec<Listener>, event: Event) {
    subscribers.retain_mut(|subscriber| subscriber(&event));
}

/// `text` as a JavaScript string literal.
pub(crate) fn js_string(text: &str) -> String {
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
fn lay_out(window: &Window, author: &AuthorStyles) -> Rc<layout::DisplayList> {
    window.layout(author)
}

/// Reports something the user of the engine should know about but that is
/// not an error: the page keeps working, possibly not as its author meant.
pub(crate) fn warn(message: &str) {
    eprintln!("kasumi: warning: {message}");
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
                    let _ = reply.send(self.shown(&id).map(|(_, window)| {
                        let window = window.borrow();
                        let styles = window.styles(&author);
                        a11y::build(&window.document, &styles, window.focus(), window.modal())
                    }));
                }
                Ok(None) => self.parked.push(Request::AccessibilityTree(id, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::Snapshot(id, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    let _ = reply.send(self.shown(&id).map(|(_, window)| {
                        let window = window.borrow();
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
                    let _ = reply.send(self.shown(&id).and_then(|(_, window)| {
                        let window = window.borrow();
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
                let _ = reply.send(self.shown(&id).map(|(context, window)| {
                    window.borrow_mut().clipboard = Some(clipboard);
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
                        window.borrow_mut().user_active = true;
                        context
                            .fire(function, &format!("{}, {}", js_string(&key), js_string(&code)));
                        window.borrow_mut().user_active = false;
                        context.fire("produceFrame", "");
                    }
                    window.borrow_mut().clipboard.take().unwrap_or_default()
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
                    let _ = reply.send(self.shown(&id).and_then(|(_, window)| {
                        let window = window.borrow();
                        let element = NodeId::from_index(node as usize);
                        if !window.document.contains(element) {
                            return Err(EngineError::NoSuchNode(node));
                        }
                        let rects = lay_out(&window, &author);
                        let (x, y, width, height) = rects
                            .first_area(&window.document, element)
                            .ok_or(EngineError::OutOfBounds)?;
                        // In the viewport, which the document may be scrolled under.
                        let (left, top) = match rects.is_fixed(&window.document, element) {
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
                    let _ = reply.send(self.shown(&id).and_then(|(_, window)| {
                        let mut window = window.borrow_mut();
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
                let Some(js) = &mut context.js else {
                    return reply(Err(EngineError::NoSuchContext(id)));
                };
                let realm = context.info.realm.unwrap_or_default();
                let arguments = [
                    JsValue::String(realm.to_string()),
                    JsValue::String(argument),
                    JsValue::String(if later { token.to_string() } else { String::new() }),
                ];
                let outcome = js.call_helper(helper, &arguments, script.as_deref());
                if later && outcome == Ok(JsValue::Undefined) {
                    // The helper has handed its answer to `__kasumi.later`.
                    self.answers.insert(token, PendingAnswer { context: id, realm, reply });
                } else {
                    reply(Ok(HelperCall { realm, outcome }));
                }
            }
        }
    }

    /// Passes on the answers that helpers promised and that have arrived.
    fn deliver_answers(&mut self) {
        if self.answers.is_empty() {
            return;
        }
        let arrived: Vec<_> = self
            .contexts
            .iter()
            .filter_map(|context| context.window.as_ref())
            .flat_map(|window| std::mem::take(&mut window.borrow_mut().answers))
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
    pub(crate) fn abandon_answers(&mut self, id: &str, error: impl Fn() -> EngineError) {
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
            js: Some(js),
            window: Some(window),
            navigation: None,
            history: History { entries: vec![Entry::blank(self.next_realm)], index: 0 },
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
        let loaded = self.contexts.iter().filter(|c| c.window.is_some());
        let loaded: Vec<ContextId> = loaded.map(|c| c.info.id.clone()).collect();
        for id in &loaded {
            self.find_frames(id);
        }
        // The children of each context, by the iframe element they are for.
        let mut children: HashMap<&str, HashMap<NodeId, &BrowsingContext>> = HashMap::new();
        for child in &self.contexts {
            if let (Some(parent), Some(element)) = (&child.info.parent, child.element) {
                children.entry(parent).or_default().insert(element, child);
            }
        }

        fn visit(
            context: &BrowsingContext,
            children: &HashMap<&str, HashMap<NodeId, &BrowsingContext>>,
            tree: &mut Vec<ContextInfo>,
        ) {
            tree.push(context.info.clone());
            let Some(below) = children.get(context.info.id.as_str()) else { return };
            let Some(window) = &context.window else { return };
            let window = window.borrow();
            for element in window.document.elements() {
                let Some(child) = below.get(&element) else { continue };
                if child.window.is_some() {
                    visit(child, children, tree);
                } else {
                    // Not loaded: it is at what it would show.
                    let url = FrameSource::of(&window, element).url();
                    tree.push(ContextInfo { url, ..child.info.clone() });
                }
            }
        }
        let mut tree = Vec::new();
        let shown =
            |context: &&BrowsingContext| context.info.parent.is_none() && context.worker.is_none();
        for context in self.contexts.iter().filter(shown) {
            visit(context, &children, &mut tree);
        }
        tree
    }

    /// One context, by its id or by its realm.
    fn lookup(&self, by: &Lookup) -> Result<ContextInfo> {
        let found = self.contexts.iter().filter(|c| c.worker.is_none()).find(|context| match by {
            Lookup::Id(id) => context.info.id == *id,
            Lookup::Realm(realm) => context.info.realm == Some(*realm),
        });
        let unknown = || {
            EngineError::NoSuchContext(match by {
                Lookup::Id(id) => id.clone(),
                Lookup::Realm(_) => String::new(),
            })
        };
        let context = found.ok_or_else(unknown)?;
        if context.window.is_some() {
            return Ok(context.info.clone());
        }
        // The context of an iframe that is not loaded is at what it would show.
        let parent = context.info.parent.as_ref().ok_or_else(unknown)?;
        let parent = self.contexts.iter().find(|c| c.info.id == *parent).ok_or_else(unknown)?;
        let (window, element) = parent.window.as_ref().zip(context.element).ok_or_else(unknown)?;
        let url = FrameSource::of(&window.borrow(), element).url();
        Ok(ContextInfo { url, ..context.info.clone() })
    }

    /// Destroys the context of an iframe, and those below it. `url`: what the
    /// iframe showed, if it was never loaded.
    pub(crate) fn destroy(&mut self, id: &str, url: Option<String>) {
        let not_loaded = |c: &BrowsingContext| c.info.id == id && c.window.is_none();
        if let Some(index) = self.contexts.iter().position(not_loaded) {
            let mut info = self.contexts.remove(index).info;
            if let Some(url) = url {
                info.url = url;
            }
            self.emit(Event::ContextDestroyed(info));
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
            && let Some(window) = &parent.window
            && let Some(gone) = closed.js.as_ref().map(JsContext::global)
        {
            let mut window = window.borrow_mut();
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

    /// The context's navigation has ended, one way or another: what waited
    /// for the iframe's document can go on.
    pub(crate) fn settled(&mut self, id: &str) {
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

    /// The context with this id, if it shows a document: the context of an
    /// iframe that has not been loaded is woken first (`wake`).
    pub(crate) fn context(&mut self, id: &str) -> Result<&mut BrowsingContext> {
        self.contexts
            .iter_mut()
            .find(|c| c.info.id == id && c.window.is_some())
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))
    }

    /// The context with this id and the window of the document it shows.
    pub(crate) fn shown(
        &mut self,
        id: &str,
    ) -> Result<(&mut BrowsingContext, Rc<RefCell<Window>>)> {
        let context = self.context(id)?;
        match context.window.clone() {
            Some(window) => Ok((context, window)),
            None => Err(EngineError::NoSuchContext(id.to_owned())),
        }
    }

    /// The top-level context that the context is shown in.
    pub(crate) fn top_context(&self, id: &str) -> ContextId {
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
                        let Some(window) = &context.window else { continue };
                        let window = window.borrow();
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
            if let Some(window) = &context.window
                && std::mem::take(&mut window.borrow_mut().scrolled)
            {
                context.evaluate("__kasumi.scrolled()");
            }
        }
        // What an observer is told may change the document again.
        for round in 0..4 {
            let mut checked = false;
            for context in &mut self.contexts {
                {
                    let Some(window) = &context.window else { continue };
                    let mut window = window.borrow_mut();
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
                layout::work::take();
                context.evaluate("__kasumi.checkObservers()");
                if crate::style::trace() {
                    // What looking the boxes of the targets up took.
                    let (lookups, steps) = layout::work::take();
                    eprintln!("layout lookups {lookups} steps {steps}");
                }
            }
            if !checked {
                break;
            }
        }
    }

    /// The site of the top-level document that the context is shown in.
    pub(crate) fn top_site(&self, id: &str) -> String {
        let mut context = self.contexts.iter().find(|context| context.info.id == id);
        while let Some(parent) = context.and_then(|context| context.info.parent.as_deref()) {
            context = self.contexts.iter().find(|context| context.info.id == parent);
        }
        let window = context.and_then(|context| context.window.as_ref());
        window.map_or("null".into(), |window| window.borrow().top_site())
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
            let window = context.window.clone();
            let window = window.ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
            let (function, button) = match *action {
                PointerAction::Wheel { x, y, delta_x, delta_y } => {
                    let scroll = window.borrow().scroll;
                    if x + f64::from(scroll.0) < 0.0 || y + f64::from(scroll.1) < 0.0 {
                        return Err(EngineError::OutOfBounds);
                    }
                    let author =
                        request_stylesheets(id, &window, &mut self.client, &mut self.fetches);
                    let target = {
                        let window = window.borrow();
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
                    window.borrow_mut().user_active = true;
                    context.fire("wheel", &format!("{target}, {x}, {y}, {delta_x}, {delta_y}"));
                    window.borrow_mut().user_active = false;
                    continue;
                }
                PointerAction::Move { x, y } | PointerAction::MoveBy { x, y } => {
                    let relative = matches!(action, PointerAction::MoveBy { .. });
                    let (from_x, from_y) = if relative { context.pointer } else { (0.0, 0.0) };
                    let (x, y) = (from_x + x, from_y + y);
                    // The point is in the viewport, but need not be inside
                    // it: any point of the document can be reached, also
                    // below the viewport, without scrolling to it first.
                    let scroll = window.borrow().scroll;
                    if x + f64::from(scroll.0) < 0.0 || y + f64::from(scroll.1) < 0.0 {
                        return Err(EngineError::OutOfBounds);
                    }
                    context.pointer = (x, y);
                    let buttons = context.buttons.iter().fold(0, |bits, button| {
                        bits | match button {
                            0 => 1,
                            1 => 4,
                            2 => 2,
                            _ => 0,
                        }
                    });
                    ("pointerMove", buttons)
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
            let author = request_stylesheets(id, &window, &mut self.client, &mut self.fetches);
            let target = {
                let window = window.borrow();
                layout::hit(
                    &lay_out(&window, &author),
                    &window.document,
                    &window.styles(&author),
                    x as f32,
                    y as f32,
                    window.scroll,
                )
            };
            // Hit-test with the previous style, then expose the new state
            // to event listeners and subsequent layout requests.
            {
                let mut window = window.borrow_mut();
                match action {
                    PointerAction::Move { .. } | PointerAction::MoveBy { .. } => {
                        window.hovered = target
                    }
                    PointerAction::Down { button: 0 } => window.active = target,
                    PointerAction::Up { button: 0 } => window.active = None,
                    _ => {}
                }
            }
            if matches!(action, PointerAction::Move { .. } | PointerAction::MoveBy { .. }) {
                let id = target.map_or(-1, |node| node.index() as i64);
                context.fire(function, &format!("{id}, {x}, {y}, {button}"));
            } else if let Some(target) = target {
                window.borrow_mut().user_active = true;
                context.fire(function, &format!("{}, {x}, {y}, {button}", target.index()));
                window.borrow_mut().user_active = false;
                context.fire("produceFrame", "");
            }
        }
        Ok(())
    }

    /// The author style sheets of the context's document, or `None` while
    /// some of them are still on their way.
    fn styles(&mut self, id: &str) -> Result<Option<Rc<AuthorStyles>>> {
        let context = self
            .contexts
            .iter_mut()
            .find(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        let window = context.window.clone();
        let window = window.ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        // The document may have gained style sheets since they were last looked for.
        let author = request_stylesheets(id, &window, &mut self.client, &mut self.fetches);
        Ok((!window.borrow().awaits_stylesheets()).then_some(author))
    }

    pub(crate) fn retry_parked(&mut self) {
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
                if context.attended_until <= now
                    && let Some(window) = &context.window
                {
                    // Timers that were held back are looked at again right away.
                    window.borrow_mut().wake_at(now);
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
        let due = context.window.as_ref()?.borrow().timer?;
        if self.is_attended(context, now) {
            return Some(due);
        }
        let interval = UNATTENDED_INTERVAL.as_nanos();
        let ticks = due.saturating_duration_since(self.epoch).as_nanos().div_ceil(interval);
        Some(self.epoch + Duration::from_nanos((ticks * interval) as u64))
    }

    /// Deliver one message per realm per turn, even when timers are throttled.
    fn run_posted_messages(&mut self) {
        for context in &mut self.contexts {
            let Some(window) = &context.window else { continue };
            if std::mem::take(&mut window.borrow_mut().message_pending) {
                context.evaluate("__kasumi.runPostedMessage()");
            }
        }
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
            let (Some(js), Some(window)) = (&mut context.js, &context.window) else { continue };
            window.borrow_mut().timer = None;
            // Animation frames are for documents somebody looks at.
            // One timer for each call, so that the microtasks of one run
            // before the next. -2: more of those that were due together.
            loop {
                match js.evaluate(&format!("__kasumi.runTimers({attended})")) {
                    Ok(JsValue::Number(-2.0)) => continue,
                    Ok(JsValue::Number(wait)) if wait >= 0.0 => {
                        window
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

    pub(crate) fn emit(&mut self, event: Event) {
        emit(&mut self.subscribers, event);
    }
}
