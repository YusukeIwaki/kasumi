//! Iframes: the child browsing contexts of a document. A child is only an
//! entry until something needs its document.

use crate::dom::{Document, NodeId};
use crate::history::{Entry, History};
use crate::js::{self, Window};
use crate::navigation::{Handling, Sent, Target, parse_without_scripts};
use crate::net::url::{self, Url};
use crate::runtime::{BrowsingContext, Runtime, realm};
use crate::{ContextId, ContextInfo, Event, JsValue, NavigationWait};
use crate::{JsContext, JsGlobal, JsReturned};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// The context of an iframe whose document has not been needed yet. It costs
/// nothing but this entry: no realm, no request.
pub(crate) struct Frame {
    pub(crate) id: ContextId,
    pub(crate) parent: ContextId,
    /// The iframe element in the parent's document.
    pub(crate) element: NodeId,
}

/// What an iframe shows (HTML §4.8.5 "process the iframe attributes").
pub(crate) enum FrameSource {
    Url(Url),
    /// The `srcdoc` attribute.
    Inline(String),
    Blank,
}

impl FrameSource {
    pub(crate) fn of(parent: &Window, element: NodeId) -> FrameSource {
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

    pub(crate) fn url(&self) -> String {
        match self {
            FrameSource::Url(target) => target.href.clone(),
            FrameSource::Inline(_) => "about:srcdoc".into(),
            FrameSource::Blank => "about:blank".into(),
        }
    }
}

/// The operations of the host function that answer with the window of
/// another document (`None`: another operation). `own`: the global object of `window`.
pub(crate) fn frame_operation(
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
pub(crate) fn reachable(child: Option<&Url>, parent: Option<&Url>) -> bool {
    match (child, parent) {
        (None, _) => true,
        (Some(child), _) if child.href.starts_with("about:") => true,
        (Some(child), Some(parent)) => child.origin() == parent.origin(),
        (Some(_), None) => false,
    }
}

impl Runtime {
    /// Brings the child contexts of a context in line with the iframes of its
    /// document: a new iframe gets a context (not loaded), and the context of
    /// an iframe that is gone is destroyed.
    pub(crate) fn find_frames(&mut self, id: &str) {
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

    /// Gives a context to each iframe whose window a script has asked for
    /// (`iframe.contentWindow`) before it had one, and loads what it refers to.
    pub(crate) fn adopt_frames(&mut self) {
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

    /// Destroys the contexts of the iframes of a context's document.
    pub(crate) fn destroy_children(&mut self, id: &str) {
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
    pub(crate) fn wake(&mut self, id: &str, load: bool) {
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
}
