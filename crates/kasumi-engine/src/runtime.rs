//! The engine thread: owns every browsing context and runs the event loop.
//!
//! Nothing here waits for the network. A request is started, and the loop
//! comes back to whatever it was for when the response has arrived, so one
//! slow server never holds up another context.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use kasumi_js::Context as JsContext;
use kasumi_tls::{Reactor, Waker};

use crate::dom::{Document, NodeData, NodeId};
use crate::js::{self, Page, Stylesheet};
use crate::net::http::{Client, RequestId, Response};
use crate::net::url::{self, HttpUrl};
use crate::style::AuthorStyles;
use crate::{
    AxNode, ContextId, ContextInfo, EngineError, Event, HelperCall, JsValue, NavigationInfo,
    NavigationWait, Result, a11y, css, html, layout, paint, style,
};

/// Receives every event. Returns `false` once it is no longer interested.
pub(crate) type Listener = Box<dyn FnMut(&Event) -> bool + Send>;

pub(crate) type NavigationReply = Box<dyn FnOnce(Result<NavigationInfo>) + Send>;

pub(crate) enum Request {
    Subscribe(Listener),
    AcceptInsecureCertificates(bool),
    CreateContext(Sender<ContextInfo>),
    CloseContext(ContextId, Sender<Result<()>>),
    Contexts(Sender<Vec<ContextInfo>>),
    Navigate(ContextId, String, NavigationWait, NavigationReply),
    AccessibilityTree(ContextId, Sender<Result<AxNode>>),
    Screenshot(ContextId, Sender<Result<Vec<u8>>>),
    CallHelper {
        context: ContextId,
        helper: &'static str,
        argument: String,
        script: Option<String>,
        reply: Sender<Result<HelperCall>>,
    },
}

struct BrowsingContext {
    info: ContextInfo,
    js: JsContext,
    /// Shared with the host function of `js`. Never borrowed while script runs.
    page: Rc<RefCell<Page>>,
    /// The navigation under way, from its start until `load`.
    navigation: Option<Navigation>,
}

impl BrowsingContext {
    /// Replaces the document, and with it the realm.
    fn show(&mut self, page: Page, realm_id: u64) {
        self.page = Rc::new(RefCell::new(page));
        self.js = realm(&self.page);
        self.info.realm = realm_id;
    }

    fn evaluate(&mut self, code: &str) {
        if let Err(exception) = self.js.evaluate(code) {
            js::report(&exception);
        }
    }

    /// Calls a function of the prelude's engine interface.
    fn fire(&mut self, function: &str, arguments: &str) {
        self.evaluate(&format!("__kasumi.{function}({arguments})"));
    }
}

/// Creates a realm whose scripts see `page`.
fn realm(page: &Rc<RefCell<Page>>) -> JsContext {
    let mut js = JsContext::new();
    let shared = Rc::clone(page);
    js.set_host_function(
        js::HOST_FUNCTION,
        Box::new(move |arguments| match shared.try_borrow_mut() {
            Ok(mut page) => js::call(&mut page, arguments),
            Err(_) => Err("host: the page is busy".into()),
        }),
    );
    if let Err(exception) = js.evaluate(js::PRELUDE) {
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
    Requested(Option<HttpUrl>),
    /// The context shows the new document, which is being parsed.
    Parsing {
        parser: html::Parser,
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
    Loading,
    Ready(String),
    Failed,
}

/// What a response is for.
enum Purpose {
    Document,
    /// The script the parser is waiting for.
    BlockingScript,
    /// The deferred script at this position in the document's list.
    DeferredScript(usize),
    /// The style sheet at this URL.
    Stylesheet(String),
}

struct Runtime {
    client: Client,
    contexts: Vec<BrowsingContext>,
    /// The deferred scripts of each context's document, in document order.
    deferred: HashMap<ContextId, Vec<Deferred>>,
    /// The requests under way: which context they belong to, and what for.
    fetches: HashMap<RequestId, (ContextId, Purpose)>,
    /// Requests that are answered once the context's style sheets have arrived.
    parked: Vec<Request>,
    next_context: u64,
    next_realm: u64,
    next_navigation: u64,
    subscribers: Vec<Listener>,
}

/// Starts the engine thread. The waker makes it look at its requests.
pub(crate) fn spawn() -> (Sender<Request>, Waker) {
    let reactor = Reactor::new().expect("failed to create the event loop");
    let waker = reactor.waker();
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("kasumi-engine".into())
        .spawn(move || {
            let mut runtime = Runtime {
                client: Client::new(reactor),
                contexts: Vec::new(),
                deferred: HashMap::new(),
                fetches: HashMap::new(),
                parked: Vec::new(),
                next_context: 0,
                next_realm: 0,
                next_navigation: 0,
                subscribers: Vec::new(),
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
                let timer =
                    runtime.contexts.iter().filter_map(|context| context.page.borrow().timer).min();
                let timeout = timer.map(|due| due.saturating_duration_since(Instant::now()));
                runtime.client.wait(timeout, &mut responses);
                for (request, response) in responses.drain(..) {
                    runtime.receive(request, response);
                }
            }
        })
        .expect("failed to spawn the engine thread");
    (tx, waker)
}

impl Runtime {
    // A failed `send` on a reply channel means the caller went away; ignore it.
    fn handle(&mut self, request: Request) {
        match request {
            Request::Subscribe(subscriber) => self.subscribers.push(subscriber),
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
                let _ = reply.send(self.contexts.iter().map(|c| c.info.clone()).collect());
            }
            Request::Navigate(id, url, wait, reply) => self.navigate(&id, &url, wait, reply),
            Request::AccessibilityTree(id, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    let _ = reply.send(self.context(&id).map(|context| {
                        let page = context.page.borrow();
                        a11y::build(&page.document, &style::compute(&page.document, &author))
                    }));
                }
                Ok(None) => self.parked.push(Request::AccessibilityTree(id, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::Screenshot(id, reply) => match self.styles(&id) {
                Ok(Some(author)) => {
                    let _ = reply.send(self.context(&id).map(|context| {
                        let page = context.page.borrow();
                        let styles = style::compute(&page.document, &author);
                        let (width, height) = crate::VIEWPORT;
                        let (rects, background) =
                            layout::layout(&page.document, &styles, width as f32, height as f32);
                        paint::paint(&rects, background, width, height).to_png()
                    }));
                }
                Ok(None) => self.parked.push(Request::Screenshot(id, reply)),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Request::CallHelper { context, helper, argument, script, reply } => {
                let _ = reply.send(self.context(&context).map(|context| {
                    let realm = context.info.realm;
                    let arguments = [JsValue::String(realm.to_string()), JsValue::String(argument)];
                    let outcome = context.js.call_helper(helper, &arguments, script.as_deref());
                    HelperCall { realm, outcome }
                }));
            }
        }
    }

    fn create_context(&mut self) -> ContextInfo {
        self.next_context += 1;
        self.next_realm += 1;
        let info = ContextInfo {
            id: format!("context-{}", self.next_context),
            url: "about:blank".into(),
            realm: self.next_realm,
        };
        let page =
            Rc::new(RefCell::new(Page { document: parse_without_scripts(""), ..Page::default() }));
        let js = realm(&page);
        self.contexts.push(BrowsingContext { info: info.clone(), js, page, navigation: None });
        self.emit(Event::ContextCreated(info.clone()));
        info
    }

    fn close_context(&mut self, id: &str) -> Result<()> {
        let index = self
            .contexts
            .iter()
            .position(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        self.cancel_fetches(id);
        let closed = self.contexts.remove(index);
        if let Some((_, reply)) = closed.navigation.and_then(|navigation| navigation.waiting) {
            reply(Err(EngineError::NavigationAborted));
        }
        self.emit(Event::ContextDestroyed(closed.info));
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
        let target = if input.trim() == "about:blank" {
            None
        } else {
            match url::parse_http(input) {
                Ok(target) => Some(target),
                Err(reason) => return reply(Err(EngineError::NavigationFailed(reason))),
            }
        };
        self.abort_navigation(id);

        self.next_navigation += 1;
        let mut navigation = Navigation {
            id: format!("navigation-{}", self.next_navigation),
            url: target.as_ref().map_or("about:blank".to_owned(), |url| url.href.clone()),
            waiting: Some((wait, reply)),
            stage: Stage::Requested(None),
        };
        let info = navigation.info(id);
        self.emit(Event::NavigationStarted(info.clone()));
        navigation.reached(NavigationWait::Started, &info);

        match target {
            Some(target) => {
                let request = self.client.get(&target);
                self.fetches.insert(request, (id.to_owned(), Purpose::Document));
                navigation.stage = Stage::Requested(Some(target));
                if let Ok(context) = self.context(id) {
                    context.navigation = Some(navigation);
                }
            }
            None => {
                if let Ok(context) = self.context(id) {
                    context.navigation = Some(navigation);
                }
                self.commit(id, "");
            }
        }
    }

    /// Gives up the context's navigation, if one is under way.
    fn abort_navigation(&mut self, id: &str) {
        let Some(navigation) = self.context(id).ok().and_then(|c| c.navigation.take()) else {
            return;
        };
        self.cancel_fetches(id);
        self.emit(Event::NavigationAborted(navigation.info(id)));
        if let Some((_, reply)) = navigation.waiting {
            reply(Err(EngineError::NavigationAborted));
        }
        self.retry_parked();
    }

    /// Abandons every request made for the context's current document.
    fn cancel_fetches(&mut self, id: &str) {
        let client = &mut self.client;
        self.fetches.retain(|request, (context, _)| {
            if context == id {
                client.cancel(*request);
            }
            context != id
        });
        self.deferred.remove(id);
        if let Ok(context) = self.context(id) {
            for sheet in context.page.borrow_mut().stylesheets.values_mut() {
                if matches!(sheet, Stylesheet::Loading) {
                    *sheet = Stylesheet::Failed;
                }
            }
        }
    }

    /// A response has arrived, or its request has failed.
    fn receive(&mut self, request: RequestId, response: std::result::Result<Response, String>) {
        let Some((id, purpose)) = self.fetches.remove(&request) else { return };
        let Ok(context) = self.context(&id) else { return };
        // A subresource that cannot be loaded contributes nothing.
        let text = |response: std::result::Result<Response, String>| {
            let response =
                response.ok().filter(|response| (200..300).contains(&response.status))?;
            Some(String::from_utf8_lossy(&response.body).into_owned())
        };
        match purpose {
            Purpose::Document => match response {
                Ok(response) => self.commit(&id, &String::from_utf8_lossy(&response.body)),
                Err(reason) => {
                    let Some(navigation) = context.navigation.take() else { return };
                    self.emit(Event::NavigationFailed(navigation.info(&id)));
                    if let Some((_, reply)) = navigation.waiting {
                        reply(Err(EngineError::NavigationFailed(reason)));
                    }
                }
            },
            Purpose::BlockingScript => {
                if let Some(code) = text(response) {
                    context.evaluate(&code);
                }
                if let Some(Navigation { stage: Stage::Parsing { blocked, .. }, .. }) =
                    &mut context.navigation
                {
                    *blocked = false;
                }
                self.advance(&id);
            }
            Purpose::DeferredScript(index) => {
                if let Some(slot) = self.deferred.get_mut(&id).and_then(|list| list.get_mut(index))
                {
                    *slot = text(response).map_or(Deferred::Failed, Deferred::Ready);
                }
                self.advance(&id);
            }
            Purpose::Stylesheet(href) => {
                let sheet = text(response).map_or(Stylesheet::Failed, Stylesheet::Loaded);
                context.page.borrow_mut().stylesheets.insert(href, sheet);
                self.advance(&id);
                self.retry_parked();
            }
        }
    }

    /// The document of the context's navigation has arrived: the context
    /// shows it from now on, in a new realm.
    fn commit(&mut self, id: &str, source: &str) {
        // What the previous document was still loading is of no use any more.
        self.cancel_fetches(id);
        self.next_realm += 1;
        let realm_id = self.next_realm;
        let Ok(context) = self.context(id) else { return };
        let Some(navigation) = &mut context.navigation else { return };
        let Stage::Requested(target) = &mut navigation.stage else { return };
        let target = target.take();

        // Outside of `Parser::run`, the tree under construction lives in the
        // page, where scripts and other requests find it.
        let mut parser = html::Parser::new(source);
        let mut page = Page { url: target, ..Page::default() };
        std::mem::swap(parser.document_mut(), &mut page.document);
        navigation.stage = Stage::Parsing { parser, blocked: false };
        context.info.url = navigation.url.clone();
        context.show(page, realm_id);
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
            let script = {
                let page = &mut *context.page.borrow_mut();
                std::mem::swap(parser.document_mut(), &mut page.document);
                let script = parser.run();
                std::mem::swap(parser.document_mut(), &mut page.document);
                script
            };
            let Some(script) = script else {
                navigation.stage = Stage::Parsed;
                context.fire("setReadyState", "\"interactive\"");
                break;
            };
            let prepared = prepare_script(&context.page.borrow(), script);
            match prepared {
                None => {}
                Some(Script::Inline(code)) => context.evaluate(&code),
                Some(Script::External { url, defer: false }) => {
                    let request = self.client.get(&url);
                    self.fetches.insert(request, (id.to_owned(), Purpose::BlockingScript));
                    navigation.stage = match navigation.stage {
                        Stage::Parsing { parser, .. } => Stage::Parsing { parser, blocked: true },
                        other => other,
                    };
                }
                Some(Script::External { url, defer: true }) => {
                    let list = self.deferred.entry(id.to_owned()).or_default();
                    let request = self.client.get(&url);
                    let purpose = Purpose::DeferredScript(list.len());
                    self.fetches.insert(request, (id.to_owned(), purpose));
                    list.push(Deferred::Loading);
                }
            }
        }
        request_stylesheets(context, &mut self.client, &mut self.fetches);

        if matches!(navigation.stage, Stage::Parsed) {
            let pending = self
                .deferred
                .get(id)
                .is_some_and(|list| list.iter().any(|script| matches!(script, Deferred::Loading)));
            if !pending {
                // Deferred scripts run before DOMContentLoaded.
                for script in self.deferred.remove(id).unwrap_or_default() {
                    if let Deferred::Ready(code) = script {
                        context.evaluate(&code);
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
            && !context.page.borrow().awaits_stylesheets()
        {
            context.fire("setReadyState", "\"complete\"");
            context.fire("fire", "\"window\", \"load\", false");
            let info = navigation.info(id);
            emit(&mut self.subscribers, Event::Load(info.clone()));
            navigation.reached(NavigationWait::Complete, &info);
        } else {
            context.navigation = Some(navigation);
        }
    }

    /// The author style sheets of the context's document, or `None` while
    /// some of them are still on their way.
    fn styles(&mut self, id: &str) -> Result<Option<AuthorStyles>> {
        let context = self
            .contexts
            .iter_mut()
            .find(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        // The document may have gained style sheets since they were last looked for.
        let author = request_stylesheets(context, &mut self.client, &mut self.fetches);
        Ok((!context.page.borrow().awaits_stylesheets()).then_some(author))
    }

    fn retry_parked(&mut self) {
        for request in std::mem::take(&mut self.parked) {
            self.handle(request);
        }
    }

    /// Runs the timers that are due in every context.
    fn run_timers(&mut self) {
        let now = Instant::now();
        for context in &mut self.contexts {
            if !context.page.borrow().timer.is_some_and(|due| due <= now) {
                continue;
            }
            context.page.borrow_mut().timer = None;
            match context.js.evaluate("__kasumi.runTimers()") {
                Ok(JsValue::Number(wait)) if wait >= 0.0 => {
                    context
                        .page
                        .borrow_mut()
                        .wake_at(Instant::now() + Duration::from_millis(wait as u64));
                }
                Ok(_) => {}
                Err(exception) => js::report(&exception),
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

fn parse_without_scripts(source: &str) -> Document {
    let mut parser = html::Parser::new(source);
    while parser.run().is_some() {}
    parser.finish()
}

enum Script {
    Inline(String),
    /// `defer`: the script runs once parsing is over.
    External {
        url: HttpUrl,
        defer: bool,
    },
}

/// What to run for a script element, or `None` if it is not a classic script
/// to execute (HTML §4.12.1.1 "prepare a script").
fn prepare_script(page: &Page, script: NodeId) -> Option<Script> {
    let document = &page.document;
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
    let url = url::resolve(page.url.as_ref()?, source).ok()?;
    // Async scripts run when fetched; running them after parsing is one valid order.
    let defer = element.attribute("defer").is_some() || element.attribute("async").is_some();
    Some(Script::External { url, defer })
}

/// Collects the author style sheets of the context's document, and requests
/// the external ones it refers to that have not been requested before.
fn request_stylesheets(
    context: &mut BrowsingContext,
    client: &mut Client,
    fetches: &mut HashMap<RequestId, (ContextId, Purpose)>,
) -> AuthorStyles {
    let page = &mut *context.page.borrow_mut();
    let mut missing = Vec::new();
    let styles = author_styles(page, &mut missing);
    for target in missing {
        if page.stylesheets.contains_key(&target.href) {
            continue;
        }
        page.stylesheets.insert(target.href.clone(), Stylesheet::Loading);
        let request = client.get(&target);
        fetches.insert(request, (context.info.id.clone(), Purpose::Stylesheet(target.href)));
    }
    styles
}

/// Collects the author style sheets of a document in cascade order: `style`
/// elements and `<link rel="stylesheet">`, each preceded by what it imports.
/// External style sheets the page has not asked for yet are added to `missing`.
fn author_styles(page: &Page, missing: &mut Vec<HttpUrl>) -> AuthorStyles {
    let mut styles = AuthorStyles::default();
    let base = page.url.as_ref().map(|url| url.href.clone());
    for node in page.document.elements() {
        let Some(element) = page.document.element(node) else { continue };
        if !css::media_matches(element.attribute("media").unwrap_or("")) {
            continue;
        }
        match element.name.as_str() {
            "style" => {
                let text: String = page
                    .document
                    .node(node)
                    .children
                    .iter()
                    .filter_map(|child| match &page.document.node(*child).data {
                        NodeData::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                add_stylesheet(&mut styles, page, missing, &text, base.as_deref(), 0);
            }
            "link" => {
                let rel = element.attribute("rel").unwrap_or("").to_ascii_lowercase();
                let is_stylesheet = rel.split_ascii_whitespace().any(|token| token == "stylesheet")
                    && !rel.split_ascii_whitespace().any(|token| token == "alternate");
                if let (true, Some(href), Some(base)) =
                    (is_stylesheet, element.attribute("href"), base.as_deref())
                {
                    external_stylesheet(&mut styles, page, missing, base, href, 0);
                }
            }
            _ => {}
        }
    }
    styles
}

fn external_stylesheet(
    styles: &mut AuthorStyles,
    page: &Page,
    missing: &mut Vec<HttpUrl>,
    base: &str,
    reference: &str,
    depth: u8,
) {
    let Ok(target) = url::parse_http(base).and_then(|base| url::resolve(&base, reference)) else {
        return;
    };
    match page.stylesheets.get(&target.href) {
        Some(Stylesheet::Loaded(text)) => {
            add_stylesheet(styles, page, missing, text, Some(&target.href), depth);
        }
        Some(Stylesheet::Loading | Stylesheet::Failed) => {}
        None => missing.push(target),
    }
}

fn add_stylesheet(
    styles: &mut AuthorStyles,
    page: &Page,
    missing: &mut Vec<HttpUrl>,
    text: &str,
    base: Option<&str>,
    depth: u8,
) {
    let sheet = css::parse_stylesheet(text);
    // The depth limit guards against import cycles.
    if let (Some(base), true) = (base, depth < 8) {
        for import in &sheet.imports {
            external_stylesheet(styles, page, missing, base, import, depth + 1);
        }
    }
    styles.rules.extend(sheet.rules);
}
