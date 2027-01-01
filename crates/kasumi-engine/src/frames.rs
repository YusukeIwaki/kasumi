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
use std::rc::Rc;
use std::time::Instant;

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
        let Some(window) = &context.window else { return };
        let iframes: Vec<NodeId> = {
            let window = window.borrow();
            let document = &window.document;
            document
                .elements()
                .into_iter()
                .filter(|node| document.is_element(*node, "iframe"))
                .collect()
        };
        let known: Vec<NodeId> = self
            .contexts
            .iter()
            .filter(|child| child.info.parent.as_deref() == Some(id))
            .filter_map(|child| child.element)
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
            .contexts
            .iter()
            .filter(|child| {
                child.info.parent.as_deref() == Some(id)
                    && child.element.is_none_or(|element| !iframes.contains(&element))
            })
            .map(|child| child.info.id.clone())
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
                let Some(window) = &context.window else { continue };
                let mut window = window.borrow_mut();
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
                let of_iframe = |child: &&BrowsingContext| {
                    child.info.parent.as_deref() == Some(&parent) && child.element == Some(element)
                };
                let old =
                    self.contexts.iter().filter(|child| child.window.is_some()).find(of_iframe);
                if let Some(old) = old.map(|old| old.info.id.clone()) {
                    self.destroy(&old, None);
                    let global = js.global();
                    if let Ok(parent) = self.context(&parent)
                        && let Some(window) = &parent.window
                    {
                        window.borrow_mut().frame_globals.insert(element, global);
                    }
                }
                let known = self.contexts.iter().find(of_iframe).map(|known| known.info.id.clone());
                let id = known.unwrap_or_else(|| self.new_frame(&parent, element));
                self.wake_with(&id, true, Some((js, window)));
            }
        }
    }

    /// Gives the iframe `element` of the document of `parent` a context,
    /// which is not loaded: it has no window yet. Announces it.
    fn new_frame(&mut self, parent: &str, element: NodeId) -> ContextId {
        self.next_context += 1;
        let info = ContextInfo {
            id: format!("context-{}", self.next_context),
            url: "about:blank".into(),
            realm: None,
            parent: Some(parent.to_owned()),
        };
        self.contexts.push(BrowsingContext {
            info: info.clone(),
            js: None,
            window: None,
            navigation: None,
            history: History { entries: vec![Entry::blank(0)], index: 0 },
            pointer: (0.0, 0.0),
            buttons: Vec::new(),
            keys: Vec::new(),
            element: Some(element),
            waking: false,
            attended_until: Instant::now(),
            worker: None,
        });
        // Like Chromium, a new context is announced before it has a document.
        let id = info.id.clone();
        self.emit(Event::ContextCreated(info));
        id
    }

    /// Destroys the contexts of the iframes of a context's document.
    pub(crate) fn destroy_children(&mut self, id: &str) {
        self.end_workers_of(id);
        let window = self.contexts.iter().find(|c| c.info.id == id).and_then(|c| c.window.clone());
        // The children, where their iframes are in the document, and what
        // those that were never loaded would have shown.
        let mut children: Vec<(usize, ContextId, Option<String>)> = self
            .contexts
            .iter()
            .filter(|child| child.info.parent.as_deref() == Some(id))
            .map(|child| {
                let url = match (&window, child.element) {
                    (Some(window), Some(element)) if child.window.is_none() => {
                        Some(FrameSource::of(&window.borrow(), element).url())
                    }
                    _ => None,
                };
                (child.element.map_or(usize::MAX, NodeId::index), child.info.id.clone(), url)
            })
            .collect();
        // In tree order, like the events of Chromium.
        children.sort_by_key(|(position, ..)| *position);
        for (_, child, url) in children {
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
        let not_loaded = |c: &BrowsingContext| c.info.id == id && c.window.is_none();
        let Some(index) = self.contexts.iter().position(not_loaded) else { return };
        let child = &self.contexts[index];
        let parent = child.info.parent.as_ref().zip(child.element).and_then(|(parent, element)| {
            let parent = self.contexts.iter().find(|c| c.info.id == *parent)?;
            Some((parent.js.as_ref()?.global(), parent.window.clone()?, element))
        });
        let Some((parent_global, parent, element)) = parent else {
            self.contexts.remove(index);
            return;
        };
        let (source, base) = {
            let parent = parent.borrow();
            (FrameSource::of(&parent, element), parent.url.clone())
        };
        let (js, window) = made.unwrap_or_else(|| {
            let window = blank_child(&parent.borrow(), parent_global, element);
            let window = Rc::new(RefCell::new(window));
            (blank_realm(&window), window)
        });
        parent.borrow_mut().frame_globals.insert(element, js.global());
        self.next_realm += 1;
        window.borrow_mut().realm = self.next_realm;
        let child = &mut self.contexts[index];
        child.info.realm = Some(self.next_realm);
        child.js = Some(js);
        child.window = Some(window);
        child.history = History { entries: vec![Entry::blank(self.next_realm)], index: 0 };
        child.attended_until = Instant::now() + self.attention;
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
