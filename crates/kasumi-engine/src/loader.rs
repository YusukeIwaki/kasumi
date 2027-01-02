//! The requests of the engine thread: who asks and what goes with the
//! request, where redirects lead, and what a response is for.

use crate::dom::{Document, NodeId};
use crate::js::{self, Stylesheet, Window};
use crate::navigation::{Deferred, Navigation, Sent, Stage};
use crate::net::cookie::{self, Jar};
use crate::net::encoding;
use crate::net::fetch::{Exposure, Fetch, Mode, Redirect};
use crate::net::http::{Client, Part, RequestId, Response};
use crate::net::site;
use crate::net::url::{self, Url};
use crate::runtime::{REPORTER, Runtime, js_string, warn};
use crate::style::AuthorStyles;
use crate::{ContextId, EngineError, Event};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// What a request is for, as servers are told (`Sec-Fetch-Dest`).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Dest {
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
pub(crate) enum Distance {
    SameOrigin,
    SameSite,
    CrossSite,
}

/// On whose behalf a request is made. This decides which cookies go with
/// it and what the `Sec-Fetch-*` headers say (Fetch Metadata Request Headers).
#[derive(Clone)]
pub(crate) struct Asker {
    /// The document that makes the request. `None`: the user does.
    pub(crate) document: Option<Url>,
    /// The site of the top-level document that the response is for. `None`:
    /// the response is to be the top-level document itself.
    pub(crate) top: Option<String>,
    pub(crate) dest: Dest,
    /// `Sec-Fetch-Mode`.
    pub(crate) mode: &'static str,
    /// Whether cookies go with the request and are taken from the response.
    pub(crate) credentials: bool,
    /// The user set a navigation off.
    pub(crate) user: bool,
    /// The farthest the request has been from the document: redirects count.
    pub(crate) farthest: Distance,
}

impl Asker {
    /// A navigation of a context to a document. `top`: the site of the
    /// top-level document, when the context is an iframe's.
    pub(crate) fn navigation(document: Option<Url>, top: Option<String>, user: bool) -> Asker {
        let dest = if top.is_some() { Dest::Iframe } else { Dest::Document };
        let farthest = Distance::SameOrigin;
        Asker { document, top, dest, mode: "navigate", credentials: true, user, farthest }
    }

    /// A request for something the page's document needs.
    pub(crate) fn resource(window: &Window, dest: Dest, mode: &'static str) -> Asker {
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
    pub(crate) fn cookie_context(&self, method: &str, url: &Url) -> cookie::Context {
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
    pub(crate) fn sign(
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
    pub(crate) fn receive(&self, jar: &RefCell<Jar>, method: &str, url: &Url, response: &Response) {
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
pub(crate) fn dispatch(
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
pub(crate) fn plain() -> Vec<(String, String)> {
    vec![("Accept".to_owned(), DOCUMENT_ACCEPT.to_owned())]
}

pub(crate) const DOCUMENT_ACCEPT: &str = "text/html,application/xhtml+xml,*/*;q=0.8";

/// A request that is under way.
pub(crate) struct Load {
    pub(crate) context: ContextId,
    pub(crate) purpose: Purpose,
    /// What was asked for last: after a redirect, where it led.
    pub(crate) url: Url,
    /// Its method. After a redirect it may be another than at first.
    pub(crate) method: String,
    /// How many redirects have been followed.
    pub(crate) redirects: u8,
    pub(crate) asker: Asker,
    /// Of a response that arrives in parts: the script has its head, and
    /// whether it gets to see the body.
    pub(crate) headed: Option<bool>,
}

impl Load {
    pub(crate) fn new(
        context: ContextId,
        purpose: Purpose,
        url: Url,
        method: &str,
        asker: Asker,
    ) -> Load {
        Load { context, purpose, url, method: method.to_owned(), redirects: 0, asker, headed: None }
    }
}

/// Fetch §4.4 step 5: more redirects than this is an error.
const MOST_REDIRECTS: u8 = 20;

/// What a response is for.
pub(crate) enum Purpose {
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

/// Collects the author style sheets of the context's document, and requests
/// the external ones it refers to that have not been requested before.
pub(crate) fn request_stylesheets(
    context: &str,
    window: &RefCell<Window>,
    client: &mut Client,
    fetches: &mut HashMap<RequestId, Load>,
) -> Rc<AuthorStyles> {
    let window = &mut *window.borrow_mut();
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
        fetches.insert(request, Load::new(context.to_owned(), purpose, target, "GET", asker));
    }
    styles
}

impl Runtime {
    /// Requests the external scripts that have been inserted since the last look.
    fn start_scripts(&mut self) {
        let mut failed = Vec::new();
        for context in &mut self.contexts {
            let Some(window) = context.window.clone() else { continue };
            let scripts = std::mem::take(&mut window.borrow_mut().inserted_scripts);
            for (script, source) in scripts {
                let target = {
                    let window = window.borrow();
                    let base = window.url.as_ref();
                    base.and_then(|base| url::parse_fetchable(&source, Some(base)).ok())
                };
                let Some(target) = target else {
                    failed.push((context.info.id.clone(), script));
                    continue;
                };
                let mut asker = Asker::resource(&window.borrow(), Dest::Script, "no-cors");
                let (client, jar) = (&mut self.client, &self.jar);
                let request = dispatch(client, jar, &mut asker, "GET", &target, plain(), &[]);
                let purpose = Purpose::InsertedScript(script, context.info.realm);
                let id = context.info.id.clone();
                self.fetches.insert(request, Load::new(id, purpose, target, "GET", asker));
                window.borrow_mut().loading_scripts += 1;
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
            let Some(window) = context.window.clone() else { continue };
            let links = {
                let window = &mut *window.borrow_mut();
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
            request_stylesheets(&context.info.id, &window, &mut self.client, &mut self.fetches);
            for link in links {
                let state = {
                    let window = &mut *window.borrow_mut();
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
    pub(crate) fn start_requests(&mut self) {
        let mut started = Vec::new();
        let mut aborted = Vec::new();
        for context in &self.contexts {
            let Some(window) = &context.window else { continue };
            let mut window = window.borrow_mut();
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
            let Ok((_, window)) = self.shown(&id) else { continue };
            let asker = Asker::resource(&window.borrow(), Dest::Empty, "cors");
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
    pub(crate) fn send(&mut self, id: &str, script: u64, fetch: Box<Fetch>, mut asker: Asker) {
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

    /// Abandons every request made for the context's current document.
    pub(crate) fn cancel_fetches(&mut self, id: &str) {
        let client = &mut self.client;
        self.fetches.retain(|request, Load { context, .. }| {
            if context == id {
                client.cancel(*request);
            }
            context != id
        });
        self.deferred.remove(id);
        if let Ok((_, window)) = self.shown(id) {
            for sheet in window.borrow_mut().stylesheets.values_mut() {
                if matches!(sheet, Stylesheet::Loading) {
                    *sheet = Stylesheet::Failed;
                }
            }
        }
    }

    /// A part of a response to a script's request has arrived.
    pub(crate) fn part(&mut self, request: RequestId, part: Part) {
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
    pub(crate) fn receive(
        &mut self,
        request: RequestId,
        response: std::result::Result<Response, String>,
    ) {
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
                if let Some(window) = &context.window {
                    let mut window = window.borrow_mut();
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
                        if let Some(js) = &mut context.js
                            && let Err(exception) = js.evaluate_reporting(&code, url, 1, REPORTER)
                        {
                            js::report(&exception);
                        }
                        // The messages that were posted meanwhile are due.
                        if let Some(window) = &context.window {
                            window.borrow_mut().wake_at(Instant::now());
                        }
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
                let Some(window) = &context.window else { return };
                let links: Vec<NodeId> = {
                    let window = &mut *window.borrow_mut();
                    let (arrived, waiting) =
                        window.awaited_sheets.drain(..).partition(|(_, awaited)| *awaited == href);
                    window.awaited_sheets = waiting;
                    window.stylesheets.insert(href.clone(), sheet);
                    window.parsed.borrow_mut().remove(&js::SheetSource::External(href.clone()));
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
}
