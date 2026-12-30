//! The engine thread: owns every browsing context and processes requests in order.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use kasumi_js::Context as JsContext;

use crate::dom::{Document, NodeData, NodeId};
use crate::js::{self, Page};
use crate::net::url::HttpUrl;
use crate::net::{http, url};
use crate::style::AuthorStyles;
use crate::{
    AxNode, ContextId, ContextInfo, EngineError, Event, JsException, JsValue, NavigationInfo,
    Result, a11y, css, html, layout, paint, style,
};

pub(crate) enum Request {
    Subscribe(Sender<Event>),
    CreateContext(Sender<ContextInfo>),
    CloseContext(ContextId, Sender<Result<()>>),
    Contexts(Sender<Vec<ContextInfo>>),
    Navigate(ContextId, String, Sender<Result<NavigationInfo>>),
    AccessibilityTree(ContextId, Sender<Result<AxNode>>),
    Screenshot(ContextId, Sender<Result<Vec<u8>>>),
    Evaluate(ContextId, String, Sender<Result<std::result::Result<JsValue, JsException>>>),
}

struct BrowsingContext {
    info: ContextInfo,
    js: JsContext,
    /// Shared with the host function of `js`. Never borrowed while script runs.
    page: Rc<RefCell<Page>>,
}

impl BrowsingContext {
    fn new(info: ContextInfo, page: Page) -> Self {
        let page = Rc::new(RefCell::new(page));
        BrowsingContext { info, js: realm(&page), page }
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

#[derive(Default)]
struct Runtime {
    contexts: Vec<BrowsingContext>,
    next_context: u64,
    next_navigation: u64,
    subscribers: Vec<Sender<Event>>,
}

pub(crate) fn spawn() -> Sender<Request> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("kasumi-engine".into())
        .spawn(move || {
            let mut runtime = Runtime::default();
            // The event loop: wait for a request or for the next timer,
            // whichever comes first. Ends when every `Engine` handle has been dropped.
            loop {
                let deadline =
                    runtime.contexts.iter().filter_map(|context| context.page.borrow().timer).min();
                let request = match deadline {
                    Some(deadline) => {
                        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                            Ok(request) => Some(request),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    None => match rx.recv() {
                        Ok(request) => Some(request),
                        Err(_) => break,
                    },
                };
                if let Some(request) = request {
                    runtime.handle(request);
                }
                runtime.run_timers();
            }
        })
        .expect("failed to spawn the engine thread");
    tx
}

impl Runtime {
    // A failed `send` on a reply channel means the caller went away; ignore it.
    fn handle(&mut self, request: Request) {
        match request {
            Request::Subscribe(subscriber) => self.subscribers.push(subscriber),
            Request::CreateContext(reply) => {
                let _ = reply.send(self.create_context());
            }
            Request::CloseContext(id, reply) => {
                let _ = reply.send(self.close_context(&id));
            }
            Request::Contexts(reply) => {
                let _ = reply.send(self.contexts.iter().map(|c| c.info.clone()).collect());
            }
            Request::Navigate(id, url, reply) => {
                let _ = reply.send(self.navigate(&id, &url));
            }
            Request::AccessibilityTree(id, reply) => {
                let _ = reply.send(self.context(&id).map(|context| {
                    let page = &mut *context.page.borrow_mut();
                    let author = load_author_styles(page);
                    a11y::build(&page.document, &style::compute(&page.document, &author))
                }));
            }
            Request::Screenshot(id, reply) => {
                let _ = reply.send(self.context(&id).map(|context| {
                    let page = &mut *context.page.borrow_mut();
                    let author = load_author_styles(page);
                    let styles = style::compute(&page.document, &author);
                    let (width, height) = crate::VIEWPORT;
                    let (rects, background) =
                        layout::layout(&page.document, &styles, width as f32, height as f32);
                    paint::paint(&rects, background, width, height).to_png()
                }));
            }
            Request::Evaluate(id, source, reply) => {
                let _ = reply.send(self.context(&id).map(|c| c.js.evaluate(&source)));
            }
        }
    }

    fn create_context(&mut self) -> ContextInfo {
        self.next_context += 1;
        let info =
            ContextInfo { id: format!("context-{}", self.next_context), url: "about:blank".into() };
        let page = Page { document: parse_without_scripts(""), ..Page::default() };
        self.contexts.push(BrowsingContext::new(info.clone(), page));
        self.emit(Event::ContextCreated(info.clone()));
        info
    }

    fn close_context(&mut self, id: &str) -> Result<()> {
        let index = self
            .contexts
            .iter()
            .position(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))?;
        let closed = self.contexts.remove(index);
        self.emit(Event::ContextDestroyed(closed.info));
        Ok(())
    }

    fn context(&mut self, id: &str) -> Result<&mut BrowsingContext> {
        self.contexts
            .iter_mut()
            .find(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))
    }

    fn navigate(&mut self, id: &str, input: &str) -> Result<NavigationInfo> {
        self.context(id)?;
        let target = if input.trim() == "about:blank" {
            None
        } else {
            Some(url::parse_http(input).map_err(EngineError::NavigationFailed)?)
        };
        let href = target.as_ref().map_or("about:blank".to_owned(), |url| url.href.clone());

        self.next_navigation += 1;
        let navigation = format!("navigation-{}", self.next_navigation);
        let info = |at| NavigationInfo {
            context: id.to_owned(),
            navigation: navigation.clone(),
            url: href.clone(),
            at,
        };
        self.emit(Event::NavigationStarted(info(SystemTime::now())));

        let response = match target.as_ref().map(http::get).transpose() {
            Ok(response) => response,
            Err(reason) => {
                self.emit(Event::NavigationFailed(info(SystemTime::now())));
                return Err(EngineError::NavigationFailed(reason));
            }
        };
        let source = response
            .map(|response| String::from_utf8_lossy(&response.body).into_owned())
            .unwrap_or_default();

        // A new document gets a new realm.
        let context = self.context(id)?;
        context.info.url = href.clone();
        *context =
            BrowsingContext::new(context.info.clone(), Page { url: target, ..Page::default() });
        let deferred = load_document(context, &source);

        fire(context, "setReadyState", "\"interactive\"");
        // HTML §13.2.7 The end: deferred scripts run before DOMContentLoaded.
        for code in deferred {
            if let Err(exception) = context.js.evaluate(&code) {
                js::report(&exception);
            }
        }
        fire(context, "fire", "\"document\", \"DOMContentLoaded\", true");
        self.emit(Event::DomContentLoaded(info(SystemTime::now())));

        let context = self.context(id)?;
        fire(context, "setReadyState", "\"complete\"");
        fire(context, "fire", "\"window\", \"load\", false");
        let loaded = info(SystemTime::now());
        self.emit(Event::Load(loaded.clone()));
        Ok(loaded)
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
        self.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }
}

/// Calls a function of the prelude's engine interface.
fn fire(context: &mut BrowsingContext, function: &str, arguments: &str) {
    if let Err(exception) = context.js.evaluate(&format!("__kasumi.{function}({arguments})")) {
        js::report(&exception);
    }
}

fn parse_without_scripts(source: &str) -> Document {
    let mut parser = html::Parser::new(source);
    while parser.run().is_some() {}
    parser.finish()
}

/// Parses `source` into the context's page, running scripts as the parser
/// reaches them (HTML §4.12.1.1 Processing model). Returns the deferred
/// scripts, to run once parsing is over.
fn load_document(context: &mut BrowsingContext, source: &str) -> Vec<String> {
    let mut parser = html::Parser::new(source);
    let mut deferred = Vec::new();
    while let Some(script) = parser.run() {
        let Some((code, defer)) =
            prepare_script(parser.document_mut(), script, &context.page.borrow())
        else {
            continue;
        };
        if defer {
            deferred.push(code);
            continue;
        }
        // The script sees the tree as parsed so far, and may change it.
        std::mem::swap(parser.document_mut(), &mut context.page.borrow_mut().document);
        if let Err(exception) = context.js.evaluate(&code) {
            js::report(&exception);
        }
        std::mem::swap(parser.document_mut(), &mut context.page.borrow_mut().document);
    }
    context.page.borrow_mut().document = parser.finish();
    deferred
}

/// The source of a script element and whether it runs after parsing, or
/// `None` if it is not a classic script to execute (HTML §4.12.1.1 "prepare a script").
fn prepare_script(document: &Document, script: NodeId, page: &Page) -> Option<(String, bool)> {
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
        return Some((code, false));
    };
    let target = url::resolve(page.url.as_ref()?, source).ok()?;
    let response =
        http::get(&target).ok().filter(|response| (200..300).contains(&response.status))?;
    // Async scripts run when fetched; with blocking fetches, running them after parsing is one valid order.
    let defer = element.attribute("defer").is_some() || element.attribute("async").is_some();
    Some((String::from_utf8_lossy(&response.body).into_owned(), defer))
}

/// Collects the author style sheets of a document in cascade order: `style`
/// elements and `<link rel="stylesheet">`, each preceded by what it imports.
fn load_author_styles(page: &mut Page) -> AuthorStyles {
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
                add_stylesheet(&mut styles, page, &text, base.as_deref(), 0);
            }
            "link" => {
                let rel = element.attribute("rel").unwrap_or("").to_ascii_lowercase();
                let is_stylesheet = rel.split_ascii_whitespace().any(|token| token == "stylesheet")
                    && !rel.split_ascii_whitespace().any(|token| token == "alternate");
                let href = element.attribute("href").map(str::to_owned);
                if let (true, Some(href), Some(base)) = (is_stylesheet, href, base.as_deref()) {
                    fetch_stylesheet(&mut styles, page, base, &href, 0);
                }
            }
            _ => {}
        }
    }
    styles
}

fn fetch_stylesheet(
    styles: &mut AuthorStyles,
    page: &mut Page,
    base: &str,
    reference: &str,
    depth: u8,
) {
    let Ok(target) = url::parse_http(base).and_then(|base| url::resolve(&base, reference)) else {
        return;
    };
    let text =
        page.stylesheets.entry(target.href.clone()).or_insert_with(|| fetch_text(&target)).clone();
    // A style sheet that cannot be loaded contributes nothing.
    if let Some(text) = text {
        add_stylesheet(styles, page, &text, Some(&target.href), depth);
    }
}

fn fetch_text(target: &HttpUrl) -> Option<String> {
    let response =
        http::get(target).ok().filter(|response| (200..300).contains(&response.status))?;
    Some(String::from_utf8_lossy(&response.body).into_owned())
}

fn add_stylesheet(
    styles: &mut AuthorStyles,
    page: &mut Page,
    text: &str,
    base: Option<&str>,
    depth: u8,
) {
    let sheet = css::parse_stylesheet(text);
    // The depth limit guards against import cycles.
    if let (Some(base), true) = (base, depth < 8) {
        for import in &sheet.imports {
            fetch_stylesheet(styles, page, base, import, depth + 1);
        }
    }
    styles.rules.extend(sheet.rules);
}
