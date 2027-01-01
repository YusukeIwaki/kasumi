//! Navigations: what replaces the document of a browsing context, stage by
//! stage (HTML §7.4). Each stage goes on when what it waits for has arrived;
//! nothing here waits.

use crate::dom::{Document, NodeData, NodeId};
use crate::frames::reachable;
use crate::history::Entry;
use crate::js::{self, Move, Window};
use crate::loader::{
    Asker, DOCUMENT_ACCEPT, Dest, Load, Purpose, dispatch, plain, request_stylesheets,
};
use crate::net::url::{self, Url, UrlError};
use crate::runtime::{NavigationReply, Runtime, emit};
use crate::{ContextId, EngineError, Event, NavigationInfo, NavigationWait, html};
use std::time::{Instant, SystemTime};

/// What goes with the request for a document when a link or a form of
/// another document leads there.
pub(crate) struct Sent {
    /// The origin of that document, serialized.
    pub(crate) origin: String,
    /// Its URL.
    pub(crate) referrer: Url,
    /// The form's data, if it is posted.
    pub(crate) post: Option<js::Post>,
    /// The user set the navigation off.
    pub(crate) user: bool,
}

impl Sent {
    /// The request for `url`: its method, headers and body.
    pub(crate) fn request(&self, url: &Url) -> (&'static str, Vec<(String, String)>, &[u8]) {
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

/// What a navigation does to the history when its document arrives.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Handling {
    /// A new entry after the current one.
    Push,
    /// The new document takes the place of the current entry.
    Replace,
    /// The document is fetched again for the entry at this position, which
    /// keeps its state: going back or forward, or reloading.
    Traverse(usize),
}

/// Where a navigation leads.
pub(crate) enum Target {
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

pub(crate) struct Navigation {
    pub(crate) id: String,
    pub(crate) url: String,
    /// Who started the navigation and how far it must come before they are
    /// told. `None` once they have been.
    pub(crate) waiting: Option<(NavigationWait, NavigationReply)>,
    pub(crate) stage: Stage,
    pub(crate) handling: Handling,
}

impl Navigation {
    pub(crate) fn info(&self, context: &str) -> NavigationInfo {
        NavigationInfo {
            context: context.to_owned(),
            navigation: self.id.clone(),
            url: self.url.clone(),
            at: SystemTime::now(),
        }
    }

    /// Tells whoever is waiting, if the navigation has come far enough for them.
    pub(crate) fn reached(&mut self, point: NavigationWait, info: &NavigationInfo) {
        if let Some((_, reply)) = self.waiting.take_if(|(wait, _)| *wait <= point) {
            reply(Ok(info.clone()));
        }
    }
}

pub(crate) enum Stage {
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
pub(crate) enum Deferred {
    /// The script element.
    Loading(NodeId),
    Ready(NodeId, String, String),
    Failed,
}

pub(crate) fn parse_without_scripts(source: &str) -> Document {
    let mut parser = html::Parser::new(source);
    while parser.run().is_some() {}
    parser.finish()
}

pub(crate) enum Script {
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

impl Runtime {
    /// Starts a navigation. `reply` is called when it has come as far as
    /// `wait` asks for, or has failed.
    pub(crate) fn navigate(
        &mut self,
        id: &str,
        input: &str,
        wait: NavigationWait,
        reply: NavigationReply,
    ) {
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
        let Ok((context, shown)) = self.shown(id) else { return };
        if let Target::Fetch(target) = &target {
            // To a fragment of the document that is shown: nothing is loaded.
            let mut window = shown.borrow_mut();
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

    /// A navigation that is over as soon as it has begun.
    pub(crate) fn next_navigation_info(&mut self, id: &str, url: &str) -> NavigationInfo {
        self.next_navigation += 1;
        NavigationInfo {
            context: id.to_owned(),
            navigation: format!("navigation-{}", self.next_navigation),
            url: url.to_owned(),
            at: SystemTime::now(),
        }
    }

    /// The page has navigated to a fragment of its document: the history
    /// follows, and the document and whoever listens are told.
    pub(crate) fn fragment_navigated(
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

    pub(crate) fn start_navigation(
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

    /// The document of the context's navigation has arrived: the context
    /// shows it from now on, in a new realm.
    pub(crate) fn commit(&mut self, id: &str, source: &str) {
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
            let url = parent.window.as_ref()?.borrow().url.clone();
            Some((parent.info.id.clone(), child.element?, parent.js.as_ref()?.global(), url))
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
        if let Some(shown) = &context.window {
            history.entries[history.index].position = shown.borrow().position();
        }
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
        let global = context.js.as_ref().map(|js| js.global());
        if let Some((parent, element, ..)) = embedder
            && let Some(parent) = self.contexts.iter().find(|c| c.info.id == parent)
            && let (Some(window), Some(global)) = (&parent.window, global)
        {
            let mut window = window.borrow_mut();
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
    pub(crate) fn advance(&mut self, id: &str) {
        let Some(context) = self.contexts.iter_mut().find(|c| c.info.id == id) else { return };
        let Some(window) = context.window.clone() else { return };
        let Some(mut navigation) = context.navigation.take() else { return };

        while let Stage::Parsing { parser, blocked: false } = &mut navigation.stage {
            let (script, recorded) = {
                let window = &mut *window.borrow_mut();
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
            let prepared = prepare_script(&window.borrow(), script);
            match prepared {
                None => {}
                Some(Script::Inline(code)) => {
                    context.run_script(script, &code, &navigation.url, line);
                    if window.borrow().follow.is_some() {
                        // The script navigates away: the rest of the document
                        // is not needed. `follow_links` takes it from here.
                        context.navigation = Some(navigation);
                        return;
                    }
                }
                // It runs when it arrives, and the parser does not wait.
                Some(Script::Async(source)) => {
                    window.borrow_mut().inserted_scripts.push((script, source));
                }
                Some(Script::External { url, defer: false }) => {
                    let mut asker = Asker::resource(&window.borrow(), Dest::Script, "no-cors");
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
                    let mut asker = Asker::resource(&window.borrow(), Dest::Script, "no-cors");
                    let (client, jar) = (&mut self.client, &self.jar);
                    let request = dispatch(client, jar, &mut asker, "GET", &url, plain(), &[]);
                    let purpose = Purpose::DeferredScript(list.len());
                    let load = Load::new(id.to_owned(), purpose, url, "GET", asker);
                    self.fetches.insert(request, load);
                    list.push(Deferred::Loading(script));
                }
            }
        }
        request_stylesheets(id, &window, &mut self.client, &mut self.fetches);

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
                request_stylesheets(id, &window, &mut self.client, &mut self.fetches);
            }
        }
        if matches!(navigation.stage, Stage::Interactive)
            && !window.borrow().awaits_stylesheets()
            && !window.borrow().awaits_scripts()
        {
            context.fire("setReadyState", "\"complete\"");
            context.fire("fire", "\"window\", \"load\", false");
            context.fire("pageShow", "");
            let position = context.history.current().position;
            window.borrow_mut().restore_position(position);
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

    /// Carries out what scripts have done to the history, and starts the
    /// navigations that links, forms and scripts asked for.
    pub(crate) fn follow_links(&mut self) {
        // Telling a document that it moved may make it move again.
        for _ in 0..8 {
            let moved: Vec<(ContextId, Vec<Move>)> = self
                .contexts
                .iter()
                .filter_map(|context| {
                    let moves = std::mem::take(&mut context.window.as_ref()?.borrow_mut().moves);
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
            let Some(window) = &context.window else { continue };
            let mut window = window.borrow_mut();
            if !window.moves.is_empty() {
                // More than that waits for the next turn of the loop.
                window.wake_at(Instant::now());
            }
        }

        let followed: Vec<(ContextId, Target, Handling)> = self
            .contexts
            .iter()
            .filter_map(|context| {
                let mut window = context.window.as_ref()?.borrow_mut();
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
}
