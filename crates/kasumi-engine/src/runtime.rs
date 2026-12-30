//! The engine thread: owns every browsing context and processes requests in order.

use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::SystemTime;

use kasumi_js::Context as JsContext;

use crate::dom::Document;
use crate::net::{http, url};
use crate::{
    AxNode, ContextId, ContextInfo, EngineError, Event, JsException, JsValue, NavigationInfo,
    Result,
};
use crate::{a11y, html};

pub(crate) enum Request {
    Subscribe(Sender<Event>),
    CreateContext(Sender<ContextInfo>),
    CloseContext(ContextId, Sender<Result<()>>),
    Contexts(Sender<Vec<ContextInfo>>),
    Navigate(ContextId, String, Sender<Result<NavigationInfo>>),
    AccessibilityTree(ContextId, Sender<Result<AxNode>>),
    Evaluate(
        ContextId,
        String,
        Sender<Result<std::result::Result<JsValue, JsException>>>,
    ),
}

struct BrowsingContext {
    info: ContextInfo,
    js: JsContext,
    document: Document,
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
            // Ends when every `Engine` handle has been dropped.
            for request in rx {
                runtime.handle(request);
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
                let _ = reply.send(self.context(&id).map(|c| a11y::build(&c.document)));
            }
            Request::Evaluate(id, source, reply) => {
                let _ = reply.send(self.context(&id).map(|c| c.js.evaluate(&source)));
            }
        }
    }

    fn create_context(&mut self) -> ContextInfo {
        self.next_context += 1;
        let info = ContextInfo {
            id: format!("context-{}", self.next_context),
            url: "about:blank".into(),
        };
        self.contexts.push(BrowsingContext {
            info: info.clone(),
            js: JsContext::new(),
            document: html::parse(b""),
        });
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

    fn navigate(&mut self, id: &str, input: &str) -> Result<NavigationInfo> {
        self.context(id)?;
        let target = if input.trim() == "about:blank" {
            None
        } else {
            Some(url::parse_http(input).map_err(EngineError::NavigationFailed)?)
        };
        let href = target
            .as_ref()
            .map_or("about:blank".to_owned(), |url| url.href.clone());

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

        // A new document gets a new realm.
        let context = self.context(id)?;
        context.info.url = href.clone();
        context.js = JsContext::new();
        context.document =
            html::parse(response.as_ref().map_or(&[][..], |response| &response.body));

        self.emit(Event::DomContentLoaded(info(SystemTime::now())));
        let loaded = info(SystemTime::now());
        self.emit(Event::Load(loaded.clone()));
        Ok(loaded)
    }

    fn context(&mut self, id: &str) -> Result<&mut BrowsingContext> {
        self.contexts
            .iter_mut()
            .find(|c| c.info.id == id)
            .ok_or_else(|| EngineError::NoSuchContext(id.to_owned()))
    }

    fn emit(&mut self, event: Event) {
        self.subscribers
            .retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }
}
