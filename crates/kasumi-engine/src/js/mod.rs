//! The bridge between scripts and the engine.
//!
//! Scripts see the DOM through `prelude.js`, which implements the Web API
//! surface (Node, Element, events, ...) in JavaScript. The prelude reaches the
//! engine through a single host function taking an operation name and
//! primitive arguments; nodes cross the boundary as numeric ids. This keeps
//! the FFI surface to one function and the API shape out of Rust.

use std::cell::RefCell;
pub(crate) mod form;
pub(crate) mod history;
pub(crate) mod storage;

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::css::{self, Selector};
use crate::dom::{Document, Element, Namespace, NodeData, NodeId, XML_NAMESPACE, XMLNS_NAMESPACE};
use crate::net::cookie::{self, Jar};
use crate::net::fetch::{Credentials, Mode, Redirect};
use crate::net::site;
use crate::net::url::{self, Url};
use crate::style::{self, AuthorStyles, Damage, Styles};
use crate::{JsContext, JsException, JsGlobal, JsValue, a11y, html, layout, user_agent};
pub(crate) use form::{Post, Submission};
pub(crate) use history::{HistoryView, Move, Position};

/// The bytes of a binary string: one character for each byte.
fn binary(text: &str) -> Vec<u8> {
    text.chars().map(|c| c as u32 as u8).collect()
}

/// Evaluated in every new realm, before any page script.
pub(crate) const PRELUDE: &str = include_str!("prelude.js");

/// The name of the host function as the prelude finds it. The prelude removes
/// it from the global object, so page scripts cannot call it.
pub(crate) const HOST_FUNCTION: &str = "__kasumi_host";

/// Text and the exact style snapshot used to render it.
pub(crate) struct TextCache {
    key: StylesKey,
    styles: Rc<Styles>,
    text: a11y::RenderedText,
}

/// A window: one document, and the state that comes with it and that
/// scripts can reach. A navigation to another document makes a new one.
#[derive(Default)]
pub(crate) struct Window {
    pub document: Document,
    /// `None` for about:blank.
    pub url: Option<Url>,
    /// The external style sheets the document has asked for, by URL.
    pub stylesheets: HashMap<String, Stylesheet>,
    /// When the earliest timer of the page's scripts is due.
    pub timer: Option<Instant>,
    /// The realm has a MessagePort task ready, independent of timers.
    pub message_pending: bool,
    /// The element that has the focus, if one has.
    pub focused: Option<NodeId>,
    /// The modal dialog on top, as the scripts' side keeps track of it
    /// (`showModal()`): what is outside it is inert.
    pub modal: Option<NodeId>,
    pub keyboard_focus: bool,
    pub hovered: Option<NodeId>,
    pub active: Option<NodeId>,
    /// Where a link that was followed or a form that was submitted leads.
    /// The event loop picks it up and starts the navigation.
    pub follow: Option<Submission>,
    /// The cookies, which all documents share.
    pub jar: Rc<RefCell<Jar>>,
    /// What `localStorage` and `sessionStorage` hold, which all documents share.
    pub storage: Rc<RefCell<storage::WebStorage>>,
    /// The top-level context the document is shown in: `sessionStorage` is
    /// kept for each.
    pub top_context: String,
    /// The number of the document's realm.
    pub realm: u64,
    /// The site of the top-level document, for the document of an iframe.
    pub top_site: Option<String>,
    /// What is happening is the user's doing: an event of the mouse or the
    /// keyboard is being handled.
    pub user_active: bool,
    pub clipboard: Option<crate::Clipboard>,
    /// The session history as the document sees it.
    pub history: HistoryView,
    /// What scripts have done to the history since the event loop last looked.
    pub moves: Vec<Move>,
    /// The requests scripts have made (`fetch`) since the event loop last
    /// looked. It sends them.
    pub requests: Vec<ScriptRequest>,
    /// The requests of scripts that they have given up on (`AbortController`).
    pub aborted: Vec<u64>,
    /// The answers of helper calls that have arrived since the event loop
    /// last looked: the token of the call, and the answer or what the promise
    /// was rejected with.
    pub answers: Vec<(u64, Result<String, String>)>,
    /// What scripts have written with `document.write` and the parser has
    /// not been given yet.
    pub written: String,
    /// The external scripts to fetch and run as soon as they arrive: the
    /// ones scripts have inserted, and the `async` ones of the parser.
    /// With the address each had when it was prepared.
    pub inserted_scripts: Vec<(NodeId, String)>,
    /// How many of those are on their way. The load event waits for them.
    pub loading_scripts: usize,
    /// Last link destinations, including whether each is only a preload.
    pub sheet_links: HashMap<NodeId, (String, bool)>,
    pub links_revision: u64,
    /// The inserted `link` elements whose style sheet is on its way, with
    /// the address it was requested at.
    pub awaited_sheets: Vec<(NodeId, String)>,
    /// The rules of the style sheets scripts have changed (CSSOM
    /// `insertRule` and the like), as text, by the `style` or `link` element
    /// of the sheet: they take the place of what the element says.
    pub sheet_rules: HashMap<NodeId, String>,
    /// The rules of the sheets the document has adopted (`adoptedStyleSheets`).
    pub adopted_rules: String,
    /// The names scripts have defined as custom elements: the parser pauses
    /// when it inserts one, for its constructor and callbacks to run.
    pub custom_names: HashSet<String>,
    /// The windows of the document's iframes that its scripts may reach
    /// (`contentWindow`: those of its origin), by the iframe element.
    pub frame_globals: HashMap<NodeId, JsGlobal>,
    /// The iframes that show a document of another origin.
    pub opaque_frames: HashSet<NodeId>,
    /// The iframes a script asked the window of before the event loop gave
    /// them a context: the realm and the window made for them meanwhile
    /// (`Runtime::adopt_frames`).
    pub made_frames: Vec<(NodeId, JsContext, Rc<RefCell<Window>>)>,
    /// When the document is shown in an iframe of a document of its origin:
    /// the window of that document, and the iframe element there.
    pub embedder: Option<(JsGlobal, NodeId)>,
    /// What the scripts have done with workers since the event loop last
    /// looked (`Runtime::run_workers`).
    pub workers: Workers,
    /// How far the document is scrolled: where the top left of the viewport
    /// is in it.
    pub scroll: (f32, f32),
    /// The document has been scrolled, and has not been told (`scroll`).
    pub scrolled: bool,
    /// A child-list observer registered while the parser was running.
    pub observe_parser: bool,
    /// The document has targets of an `IntersectionObserver` or a `ResizeObserver`.
    pub observing: bool,
    /// What the document was like, and where it was scrolled to, when those
    /// targets were last checked.
    pub observed: Option<(StylesKey, (f32, f32))>,
    /// The author style sheets as parsed last, what they were parsed from,
    /// and the external ones that were missing then.
    pub authored: RefCell<Option<Authored>>,
    /// What each of the author style sheets was parsed to when they were
    /// last collected: a sheet whose text has stayed is not parsed again.
    pub parsed: RefCell<HashMap<SheetSource, ParsedSheet>>,
    /// The styles computed last, and what they were computed from.
    pub computed: RefCell<Option<(StylesKey, Rc<Styles>)>>,
    /// Which style sheets they were computed with ([`AuthorStyles::serial`]).
    pub computed_with: std::cell::Cell<u64>,
    /// Built lazily for innerText and reused while computed styles are current.
    pub rendered_text: Option<Box<TextCache>>,
    /// The layout made last, and what it was made from.
    pub laid_out: RefCell<Option<(StylesKey, Rc<layout::DisplayList>)>>,
    /// What the last layout left to make the next one from, if the document
    /// had been laid out before it, and the nodes that have changed since
    /// then in a way a layout may see.
    pub retained: RefCell<Option<layout::Retained>>,
    pub stale: RefCell<Vec<NodeId>>,
    /// The refs the snapshots of the document have given to its elements.
    pub refs: RefCell<crate::snapshot::Refs>,
}

/// Where a box that is scrolled into view ends up in the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alignment {
    Start,
    Center,
    End,
    /// The nearer edge, and nothing if the box is in view already.
    Nearest,
}

impl Alignment {
    pub fn parse(name: &str) -> Option<Alignment> {
        Some(match name {
            "start" => Alignment::Start,
            "center" => Alignment::Center,
            "end" => Alignment::End,
            "nearest" => Alignment::Nearest,
            _ => return None,
        })
    }

    /// The scroll position, on one axis, that puts a box from `start`,
    /// `length` long, where this says, in a viewport `view` long that is
    /// scrolled to `current`.
    fn position(self, start: f32, length: f32, current: f32, view: f32) -> f32 {
        let end = start + length;
        match self {
            Alignment::Start => start,
            Alignment::Center => start + (length - view) / 2.0,
            Alignment::End => end - view,
            Alignment::Nearest => {
                let before = start < current;
                let after = end > current + view;
                match (before, after) {
                    // In view, or covering it.
                    (false, false) | (true, true) => current,
                    (true, false) => start,
                    (false, true) => end - view,
                }
            }
        }
    }
}

/// Everything the computed styles depend on: the document, how many of its
/// style sheets have arrived, and the state selectors see.
pub(crate) type StylesKey = (u64, usize, css::State);

/// A request a script has made. `id` is how the script knows it.
pub(crate) struct ScriptRequest {
    pub id: u64,
    pub method: String,
    pub url: Url,
    /// Names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub mode: Mode,
    pub credentials: Credentials,
    pub redirect: Redirect,
}

/// An external style sheet of a page.
pub(crate) enum Stylesheet {
    /// Requested, and not answered yet.
    Loading,
    Loaded(String),
    /// It could not be loaded, and contributes nothing.
    Failed,
}

impl Window {
    /// Whether a style sheet the document asked for has not arrived yet.
    pub fn awaits_stylesheets(&self) -> bool {
        self.stylesheets.values().any(|sheet| matches!(sheet, Stylesheet::Loading))
    }

    /// Whether a script that runs when it arrives has not arrived yet.
    pub fn awaits_scripts(&self) -> bool {
        self.loading_scripts > 0 || !self.inserted_scripts.is_empty()
    }

    /// The site of the top-level document this one is shown in, serialized.
    pub fn top_site(&self) -> String {
        match (&self.top_site, &self.url) {
            (Some(top), _) => top.clone(),
            (None, Some(url)) => site::of(url),
            (None, None) => "null".into(),
        }
    }

    /// How the document relates to the top-level one, as cookies see it.
    pub fn cookie_context(&self) -> cookie::Context {
        match &self.url {
            Some(url) if site::of(url) == self.top_site() => cookie::Context::SameSite,
            _ => cookie::Context::CrossSite,
        }
    }

    /// Asks the event loop to run this window's timers no later than `at`.
    pub fn wake_at(&mut self, at: Instant) {
        self.timer = Some(self.timer.map_or(at, |timer| timer.min(at)));
    }

    /// The focused element, as long as it is still in the document.
    pub fn focus(&self) -> Option<NodeId> {
        self.focused.filter(|node| self.document.is_inclusive_ancestor(Document::ROOT, *node))
    }

    /// The modal dialog that makes the rest of the document inert
    /// (HTML §6.3.1), as long as it is in the document and open.
    pub fn modal(&self) -> Option<NodeId> {
        self.modal.filter(|node| {
            self.document.is_inclusive_ancestor(Document::ROOT, *node)
                && self.document.element(*node).is_some_and(|e| e.attribute("open").is_some())
        })
    }

    /// What the styles and the layout of the document depend on.
    pub fn styles_key(&self) -> StylesKey {
        let raw = self.state();
        let state = self
            .authored
            .borrow()
            .as_ref()
            .map_or(raw, |(_, author, _)| author.state_key(&self.document, raw));
        let arrived =
            self.stylesheets.values().filter(|s| !matches!(s, Stylesheet::Loading)).count();
        if matches!(style::trace_mode(), "keys" | "full-state") {
            eprintln!(
                "style key revision={} arrived={arrived} focus={:?} hover={:?} active={:?} keyboard={}",
                self.document.revision(),
                state.focused,
                state.hovered,
                state.active,
                state.keyboard
            );
        }
        (self.document.revision(), arrived, state)
    }

    /// The styles and the layout of the document as it is now. The style
    /// sheets are only parsed when what was computed last is out of date:
    /// scripts ask for boxes one element at a time.
    pub fn laid_out_now(&self) -> (Rc<Styles>, Rc<layout::DisplayList>) {
        let key = self.styles_key();
        let fresh = |known: &StylesKey| *known == key;
        let styles = self.computed.borrow().as_ref().filter(|(k, _)| fresh(k)).map(|c| c.1.clone());
        let rects = self.laid_out.borrow().as_ref().filter(|(k, _)| fresh(k)).map(|l| l.1.clone());
        match (styles, rects) {
            (Some(styles), Some(rects)) => (styles, rects),
            _ => {
                let author = author_styles(self, &mut Vec::new());
                (self.styles(&author), self.layout(&author))
            }
        }
    }

    /// Scrolls the document to this point of it, or as close as it reaches
    /// (CSSOM View §5 "scroll to"). The `scroll` event comes from the event loop.
    pub fn scroll_to(&mut self, x: f32, y: f32) {
        let (_, rects) = self.laid_out_now();
        let viewport = (crate::VIEWPORT.0 as f32, crate::VIEWPORT.1 as f32);
        let (width, height) = layout::extent(&rects, viewport);
        let to = (x.clamp(0.0, width - viewport.0), y.clamp(0.0, height - viewport.1));
        if to != self.scroll {
            self.scroll = to;
            self.scrolled = true;
            self.wake_at(Instant::now());
        }
    }

    /// Whether all of the box of an element is in the viewport. An element
    /// without a box is not.
    pub fn in_view(&mut self, element: NodeId) -> bool {
        let (_, rects) = self.laid_out_now();
        let Some((x, y, width, height)) = rects.first_area(&self.document, element) else {
            return false;
        };
        let (left, top) = match rects.is_fixed(&self.document, element) {
            true => (0.0, 0.0),
            false => self.scroll,
        };
        let (x, y) = (x - left, y - top);
        x >= 0.0
            && y >= 0.0
            && x + width <= crate::VIEWPORT.0 as f32
            && y + height <= crate::VIEWPORT.1 as f32
    }

    /// Scrolls the box of an element into view (CSSOM View §7 "scroll an
    /// element into view"). False if the element has no box.
    pub fn scroll_into_view(
        &mut self,
        element: NodeId,
        block: Alignment,
        inline: Alignment,
    ) -> bool {
        let (_, rects) = self.laid_out_now();
        let Some((x, y, width, height)) = rects.first_area(&self.document, element) else {
            return false;
        };
        // A fixed box is where it is, wherever the document is scrolled to.
        if !rects.is_fixed(&self.document, element) {
            let viewport = (crate::VIEWPORT.0 as f32, crate::VIEWPORT.1 as f32);
            let to_x = inline.position(x, width, self.scroll.0, viewport.0);
            let to_y = block.position(y, height, self.scroll.1, viewport.1);
            self.scroll_to(to_x, to_y);
        }
        true
    }

    /// The computed styles of the document. `author` is what
    /// [`author_styles`] returns for the document as it is now.
    pub fn styles(&self, author: &AuthorStyles) -> Rc<Styles> {
        let state = self.state();
        let key = self.styles_key();
        let mut computed = self.computed.borrow_mut();
        // Why the whole document is computed, if it comes to that.
        let mut reason = "first";
        if let Some((known, styles)) = &mut *computed {
            if *known == key {
                return styles.clone();
            }
            if known.0 == key.0
                && known.1 == key.1
                && let Some(unique) = Rc::get_mut(styles)
                && author.update_colors(
                    &self.document,
                    known.2,
                    key.2,
                    unique,
                    &mut self.stale.borrow_mut(),
                )
            {
                self.settle_stale();
                // Only geometry consumers read this cache. Screenshots
                // always build a fresh display list with the current ink.
                if let Some((layout_key, _)) = self.laid_out.borrow_mut().as_mut()
                    && *layout_key == *known
                {
                    *layout_key = key;
                }
                *known = key;
                return styles.clone();
            }
            // The document has changed, or more of the state than colors
            // depend on: the elements that can reach are computed again.
            let changes = self.document.take_changes();
            reason = if changes.since != known.0 {
                "unrecorded"
            } else if let Some(list) = changes.list {
                let unique = Rc::make_mut(styles);
                let states = (known.2, key.2);
                let with = self.computed_with.get();
                let mut stale = self.stale.borrow_mut();
                match author.update(&self.document, &list, states, state, unique, with, &mut stale)
                {
                    Ok(damage) => {
                        drop(stale);
                        self.settle_stale();
                        self.computed_with.set(author.serial());
                        let same = style::check(unique, || {
                            style::compute(&self.document, author, state, None, "check")
                        });
                        // Where the boxes are has not changed with the document:
                        // the layout of before is the layout of now. Its colors
                        // may be old ones, which nothing reads from here.
                        if let Some((layout_key, rects)) = self.laid_out.borrow_mut().as_mut()
                            && *layout_key == *known
                            && damage != Damage::Layout
                            && same
                            && style::trace_mode() != "relayout"
                        {
                            let (width, height) = crate::VIEWPORT;
                            let (width, height) = (width as f32, height as f32);
                            let whole = || layout::reference(&self.document, unique, width, height);
                            if let Some(whole) =
                                layout::check(rects, &format!("{damage:?}"), false, whole)
                            {
                                *rects = Rc::new(layout::DisplayList::new(whole));
                            }
                            if style::trace() {
                                eprintln!("style layout kept damage={damage:?}");
                            }
                            *layout_key = key;
                        }
                        *known = key;
                        return styles.clone();
                    }
                    Err(reason) => reason,
                }
            } else {
                changes.lost
            };
        }
        // What changes from here on is recorded against these styles. What
        // has changed up to here is not known box by box: the next layout
        // is made from nothing.
        self.document.take_changes();
        self.retained.replace(None);
        self.stale.borrow_mut().clear();
        self.computed_with.set(author.serial());
        let mut styles = style::compute(&self.document, author, state, None, reason);
        // CSS Containment 3: container queries ask for the sizes of
        // boxes. The document is laid out with the styles so far, and
        // the styles are computed again with those sizes at hand. One
        // round: a container whose own size depends on a query that
        // changes it is not followed up.
        if author.queries_containers() && styles.containers().next().is_some() {
            let (width, height) = crate::VIEWPORT;
            let rects = layout::layout(&self.document, &styles, width as f32, height as f32).0;
            let mut sizes = style::ContainerSizes::new();
            for container in styles.containers() {
                let area = rects.iter().find(|rect| rect.area == Some(container));
                if let (Some(area), Some(style)) = (area, styles.get(container)) {
                    sizes.insert(container.index(), style.content_box(area.width, area.height));
                }
            }
            styles = style::compute(&self.document, author, state, Some(&sizes), "container-sizes");
        }
        let styles = Rc::new(styles);
        *computed = Some((key, styles.clone()));
        styles
    }

    /// Keeps the list of changed nodes short. Nothing is made from a
    /// layout that was not kept, and a list this long is of most of the
    /// document: the next layout is then made from nothing.
    fn settle_stale(&self) {
        let mut stale = self.stale.borrow_mut();
        if self.retained.borrow().is_none() {
            stale.clear();
        } else if stale.len() > 4096 {
            stale.sort_unstable_by_key(|node| node.index());
            stale.dedup();
            if stale.len() > 4096 {
                self.retained.replace(None);
                stale.clear();
            }
        }
    }

    /// The layout of the document for the viewport: its rectangles.
    pub fn layout(&self, author: &AuthorStyles) -> Rc<layout::DisplayList> {
        let styles = self.styles(author);
        let key = self.computed.borrow().as_ref().map(|(key, _)| *key);
        let mut laid_out = self.laid_out.borrow_mut();
        match (&*laid_out, key) {
            (Some((known, rects)), Some(key)) if *known == key => rects.clone(),
            _ => {
                let (width, height) = (crate::VIEWPORT.0 as f32, crate::VIEWPORT.1 as f32);
                let before = self.retained.take();
                let stale = std::mem::take(&mut *self.stale.borrow_mut());
                // A document that is laid out a second time has changed
                // since the first, and may go on to: from here on each
                // layout leaves what the next one can be made from.
                let again = laid_out.is_some() && style::trace_mode() != "relayout";
                let rects = if again {
                    let (mut rects, mut retained) = layout::relayout(
                        &self.document,
                        &styles,
                        width,
                        height,
                        before.as_ref(),
                        &stale,
                    );
                    let whole = || layout::reference(&self.document, &styles, width, height);
                    if let Some(whole) = layout::check(&rects, "reuse", true, whole) {
                        (rects, retained) = (whole, None);
                    }
                    self.retained.replace(retained);
                    rects
                } else {
                    layout::layout(&self.document, &styles, width, height).0
                };
                let rects = Rc::new(layout::DisplayList::new(rects));
                *laid_out = key.map(|key| (key, rects.clone()));
                rects
            }
        }
    }

    /// The state of the document that selectors can see.
    pub fn state(&self) -> css::State {
        let target = self.fragment_target();
        css::State {
            keyboard: self.keyboard_focus,
            focused: self.focus(),
            target,
            hovered: self.hovered,
            active: self.active,
        }
    }

    pub fn href(&self) -> String {
        self.url.as_ref().map_or("about:blank".to_owned(), |url| url.href.clone())
    }
}

/// Collects the author style sheets of a document in cascade order: `style`
/// elements and `<link rel="stylesheet">`, each preceded by what it imports.
/// External style sheets the page has not asked for yet are added to `missing`.
pub(crate) fn author_styles(window: &Window, missing: &mut Vec<Url>) -> Rc<AuthorStyles> {
    // Scripts change the document far more often than its style sheets, and
    // parsing those is most of the work: what was parsed last is kept for as
    // long as the text of the sheets, and which of them have arrived, stay.
    let mut hasher = DefaultHasher::new();
    let base = window.url.as_ref().map(|url| url.href.clone());
    base.hash(&mut hasher);
    window.stylesheets.len().hash(&mut hasher);
    window
        .stylesheets
        .values()
        .filter(|s| matches!(s, Stylesheet::Loading))
        .count()
        .hash(&mut hasher);
    let mut sources = Vec::new();
    for node in window.document.elements() {
        let Some(element) = window.document.element(node) else { continue };
        let name = element.name.as_str();
        if (name != "style" && name != "link")
            || !css::media_matches(element.attribute("media").unwrap_or(""))
        {
            continue;
        }
        name.hash(&mut hasher);
        // What the text of the sheet of the element is like. That of an
        // external sheet stays for as long as it is not requested again.
        let mut text = DefaultHasher::new();
        if let Some(rules) = window.sheet_rules.get(&node) {
            rules.hash(&mut text);
        } else if name == "style" {
            for child in &window.document.node(node).children {
                if let NodeData::Text(piece) = &window.document.node(*child).data {
                    piece.hash(&mut text);
                }
            }
        } else {
            element.attribute("rel").hash(&mut hasher);
            element.attribute("href").hash(&mut hasher);
        }
        let text = text.finish();
        text.hash(&mut hasher);
        sources.push((node, text));
    }
    window.adopted_rules.hash(&mut hasher);
    let key = hasher.finish();
    if let Some((known, styles, lacking)) = &*window.authored.borrow()
        && *known == key
    {
        missing.extend(lacking.iter().cloned());
        return styles.clone();
    }

    // What was collected last shares the sheets: without it, a sheet that
    // has only grown can be added to in place.
    let old = window.authored.borrow_mut().take().map(|(_, styles, _)| styles.outline());
    let mut sheets = Sheets {
        window,
        styles: AuthorStyles::default(),
        lacking: Vec::new(),
        known: window.parsed.take(),
        used: HashMap::new(),
        grown: HashMap::new(),
    };
    for (node, hash) in sources {
        let Some(element) = window.document.element(node) else { continue };
        if let Some(rules) = window.sheet_rules.get(&node) {
            sheets.text(SheetSource::Element(node), rules, hash, base.as_deref());
            continue;
        }
        match element.name.as_str() {
            "style" => {
                let text: String = window
                    .document
                    .node(node)
                    .children
                    .iter()
                    .filter_map(|child| match &window.document.node(*child).data {
                        NodeData::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                sheets.text(SheetSource::Element(node), &text, hash, base.as_deref());
            }
            _ => {
                if is_preload(element) {
                    if let Some(target) = sheet_of(window, node)
                        && !window.stylesheets.contains_key(&target.href)
                    {
                        sheets.lacking.push(target);
                    }
                    continue;
                }
                let rel = element.attribute("rel").unwrap_or("").to_ascii_lowercase();
                let is_stylesheet = rel.split_ascii_whitespace().any(|token| token == "stylesheet")
                    && !rel.split_ascii_whitespace().any(|token| token == "alternate");
                if let (true, Some(href), Some(base)) =
                    (is_stylesheet, element.attribute("href"), base.as_deref())
                {
                    sheets.external(base, href, 0);
                }
            }
        }
    }
    // CSSOM §6.2: adopted sheets come after those of the document's elements.
    if !window.adopted_rules.is_empty() {
        let hash = hash_of(&window.adopted_rules);
        sheets.text(SheetSource::Adopted, &window.adopted_rules, hash, base.as_deref());
    }
    let Sheets { mut styles, lacking, used, grown, .. } = sheets;
    if let Some(old) = old {
        styles.follow(&old, &grown, window.computed_with.get());
    }
    // What a sheet that is no longer there was parsed to goes with it.
    window.parsed.replace(used);
    let styles = Rc::new(styles);
    missing.extend(lacking.iter().cloned());
    *window.authored.borrow_mut() = Some((key, styles.clone(), lacking));
    styles
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Where the text of a style sheet of a document comes from.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum SheetSource {
    /// A `style` element, or the rules scripts have given the sheet of a
    /// `style` or `link` element.
    Element(NodeId),
    /// The response at this URL.
    External(String),
    /// The sheets the document has adopted.
    Adopted,
}

/// A style sheet as parsed, and the text it was parsed from: its hash and
/// its length (those of an external sheet are not looked at: what was parsed
/// is dropped when a response arrives).
pub(crate) struct ParsedSheet {
    hash: u64,
    length: usize,
    sheet: Rc<css::Stylesheet>,
}

/// The author style sheets of a document while they are collected.
struct Sheets<'a> {
    window: &'a Window,
    styles: AuthorStyles,
    /// External style sheets the page has not asked for yet.
    lacking: Vec<Url>,
    /// What the sheets were parsed to when they were last collected.
    known: HashMap<SheetSource, ParsedSheet>,
    /// What the sheets collected so far are parsed to.
    used: HashMap<SheetSource, ParsedSheet>,
    /// The sheets parsed anew from text that has only gained rules
    /// ([`AuthorStyles::follow`]).
    grown: HashMap<u64, (u64, Vec<u32>)>,
}

impl Sheets<'_> {
    /// Adds a sheet whose text is in the document. It is only parsed if the
    /// text is not what it was last time, and if only more text follows
    /// what it was, only what follows is parsed.
    fn text(&mut self, source: SheetSource, text: &str, hash: u64, base: Option<&str>) {
        let known = self.used.remove(&source).or_else(|| self.known.remove(&source));
        let mut replaced = None;
        let sheet = match known {
            Some(known) if known.hash == hash && known.length == text.len() => Some(known.sheet),
            Some(mut known) => {
                let more = (known.length < text.len()
                    && text.is_char_boundary(known.length)
                    && hash_of(&text[..known.length]) == known.hash)
                    .then(|| &text[known.length..]);
                let added = more.filter(|more| {
                    Rc::get_mut(&mut known.sheet).is_some_and(|sheet| sheet.append(more))
                });
                if let Some(more) = added {
                    trace_parse("more", more.len(), &known.sheet);
                    Some(known.sheet)
                } else {
                    replaced = Some(known.sheet);
                    None
                }
            }
            None => None,
        };
        let sheet = sheet.unwrap_or_else(|| {
            let sheet = Rc::new(css::parse_stylesheet(text));
            trace_parse("text", text.len(), &sheet);
            // A script has put rules in among those of the sheet.
            if let Some(old) = replaced
                && let Some(added) = sheet.grown_from(&old)
            {
                self.grown.insert(sheet.serial, (old.serial, added));
            }
            sheet
        });
        let parsed = ParsedSheet { hash, length: text.len(), sheet: sheet.clone() };
        self.used.insert(source, parsed);
        self.add(&sheet, base, 0);
    }

    fn external(&mut self, base: &str, reference: &str, depth: u8) {
        let Ok(target) =
            url::parse(base, None).and_then(|base| url::parse_fetchable(reference, Some(&base)))
        else {
            return;
        };
        let window = self.window;
        match window.stylesheets.get(&target.href) {
            Some(Stylesheet::Loaded(text)) => {
                let source = SheetSource::External(target.href.clone());
                let known = self.used.remove(&source).or_else(|| self.known.remove(&source));
                let sheet = match known {
                    Some(known) if known.length == text.len() => known.sheet,
                    _ => {
                        if style::trace() {
                            eprintln!(
                                "style parse {}",
                                window.url.as_ref().map_or("", |url| url.href.as_str())
                            );
                        }
                        let sheet = Rc::new(css::parse_stylesheet(text));
                        trace_parse("external", text.len(), &sheet);
                        sheet
                    }
                };
                let parsed = ParsedSheet { hash: 0, length: text.len(), sheet: sheet.clone() };
                self.used.insert(source, parsed);
                self.add(&sheet, Some(&target.href), depth);
            }
            Some(Stylesheet::Loading | Stylesheet::Failed) => {}
            None => self.lacking.push(target),
        }
    }

    /// CSS Cascade §6.1: what a sheet imports comes before its own rules.
    fn add(&mut self, sheet: &Rc<css::Stylesheet>, base: Option<&str>, depth: u8) {
        let layers = self.styles.name_layers(sheet);
        // The depth limit guards against import cycles.
        if let (Some(base), true) = (base, depth < 8) {
            for import in &sheet.imports {
                self.external(base, import, depth + 1);
            }
        }
        self.styles.add_rules(sheet, layers);
    }
}

/// In a measuring build, says that text of a style sheet has been parsed:
/// where it is from (`more`: only what was added at the end of a sheet), how
/// much of it, and how many rules the sheet has now.
fn trace_parse(what: &str, bytes: usize, sheet: &css::Stylesheet) {
    if style::trace() {
        eprintln!("style parsed {what} {bytes} {}", sheet.rules.len());
    }
}

/// What the scripts of a realm have asked of workers, until the event loop
/// carries it out. A worker is known to its owner by a number.
#[derive(Default)]
pub(crate) struct Workers {
    /// The number of the worker made last.
    pub made: u32,
    /// Workers to start: number, the URL of the script, name.
    pub started: Vec<(u32, String, String)>,
    /// Messages for workers: number, the message as text.
    pub posted: Vec<(u32, String)>,
    /// Workers to end (`terminate()`).
    pub ended: Vec<u32>,
    /// In the realm of a worker: what it says to its owner. `true`: a message.
    /// `false`: an exception nothing in the worker handled, as JSON.
    pub said: Vec<(bool, String)>,
    /// In the realm of a worker: it has closed itself (`close()`).
    pub closed: bool,
}

/// A hash of what the author style sheets were parsed from, the sheets, and
/// the external ones the page had not asked for.
pub(crate) type Authored = (u64, Rc<AuthorStyles>, Vec<Url>);

pub(crate) fn is_preload(element: &Element) -> bool {
    let has = |token: &str| {
        element
            .attribute("rel")
            .unwrap_or("")
            .split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case(token))
    };
    has("preload")
        && !has("stylesheet")
        && element.attribute("as").is_some_and(|v| v.eq_ignore_ascii_case("style"))
}

/// The address of the style sheet a `link` element names, if it names one
/// that applies.
pub(crate) fn sheet_of(window: &Window, link: NodeId) -> Option<Url> {
    let element = window.document.element(link)?;
    let rel = element.attribute("rel").unwrap_or("").to_ascii_lowercase();
    let mut tokens = rel.split_ascii_whitespace();
    if element.name != "link"
        || (!tokens.clone().any(|token| token == "stylesheet") && !is_preload(element))
        || tokens.any(|token| token == "alternate")
        || !css::media_matches(element.attribute("media").unwrap_or(""))
    {
        return None;
    }
    url::parse_fetchable(element.attribute("href")?, Some(window.url.as_ref()?)).ok()
}

/// Reports an uncaught exception of a page script.
pub(crate) fn report(exception: &JsException) {
    eprintln!("kasumi: uncaught {}", exception.text);
}

type HostResult = Result<JsValue, String>;

fn node_list(nodes: impl IntoIterator<Item = NodeId>) -> JsValue {
    let ids: Vec<String> = nodes.into_iter().map(|node| node.index().to_string()).collect();
    JsValue::String(ids.join(","))
}

fn optional_node(node: Option<NodeId>) -> JsValue {
    node.map_or(JsValue::Null, |node| JsValue::Number(node.index() as f64))
}

// HTML §7.2.2.3: named access on the Window object.
fn window_names(element: &Element) -> impl Iterator<Item = &str> {
    let named = element.namespace == Namespace::Html
        && matches!(element.name.as_str(), "embed" | "form" | "iframe" | "img" | "object");
    element
        .attribute("id")
        .into_iter()
        .chain(if named { element.attribute("name") } else { None })
        .filter(|name| !name.is_empty())
}

fn contains_names(document: &Document, root: NodeId) -> bool {
    let named = |id| document.element(id).is_some_and(|e| window_names(e).next().is_some());
    if document.node(root).children.is_empty() {
        named(root)
    } else {
        document.descendants(root).into_iter().any(named)
    }
}

/// In a measuring build, says what the prelude tells about a sheet: how much
/// text, and how many rules it has parsed and serialized since it last told.
fn trace_sheet(how: &str, rules: &str, serialized: Option<&JsValue>) {
    if style::trace() {
        let serialized = match serialized {
            Some(JsValue::Number(count)) => *count,
            _ => 0.0,
        };
        eprintln!("style sheet {how} {} {serialized}", rules.len());
    }
}

/// Dispatches one call of the host function: `arguments[0]` names the operation.
pub(crate) fn call(window: &mut Window, arguments: &[JsValue]) -> HostResult {
    let Some(JsValue::String(operation)) = arguments.first() else {
        return Err("host: missing operation".into());
    };
    let arguments = &arguments[1..];
    let string = |index: usize| match arguments.get(index) {
        Some(JsValue::String(text)) => Ok(text.as_str()),
        _ => Err(format!("host {operation}: argument {index} must be a string")),
    };
    let node = |index: usize| match arguments.get(index) {
        Some(JsValue::Number(id))
            if *id >= 0.0 && window.document.contains(NodeId::from_index(*id as usize)) =>
        {
            Ok(NodeId::from_index(*id as usize))
        }
        _ => Err(format!("host {operation}: argument {index} must be a node")),
    };
    let optional = |index: usize| match arguments.get(index) {
        None | Some(JsValue::Null | JsValue::Undefined) => Ok(None),
        Some(_) => node(index).map(Some),
    };
    let flag = |index: usize| matches!(arguments.get(index), Some(JsValue::Boolean(true)));
    let element = |document: &Document, id: NodeId| -> Result<Element, String> {
        document.element(id).cloned().ok_or_else(|| format!("host {operation}: not an element"))
    };

    Ok(match operation.as_str() {
        "type" => {
            // DOM §4.4 nodeType
            let kind = match window.document.node(node(0)?).data {
                NodeData::Element(_) => 1,
                NodeData::Text(_) => 3,
                NodeData::Comment(_) => 8,
                NodeData::Document => 9,
                NodeData::Doctype => 10,
                NodeData::Fragment => 11,
            };
            JsValue::Number(f64::from(kind))
        }
        "name" => JsValue::String(element(&window.document, node(0)?)?.name),
        "namespace" => {
            JsValue::String(element(&window.document, node(0)?)?.namespace.uri().to_owned())
        }
        // The template contents of a template element.
        "content" => optional_node(element(&window.document, node(0)?)?.content),
        "ancestors" => {
            let parent = |id: &NodeId| window.document.node(*id).parent;
            node_list(std::iter::successors(parent(&node(0)?), parent))
        }
        "parent" => optional_node(window.document.node(node(0)?).parent),
        "children" => node_list(window.document.node(node(0)?).children.iter().copied()),
        "data" => match &window.document.node(node(0)?).data {
            NodeData::Text(text) | NodeData::Comment(text) => JsValue::String(text.clone()),
            _ => JsValue::Null,
        },
        "setData" => {
            let (id, text) = (node(0)?, string(1)?.to_owned());
            window.document.set_data(id, text);
            JsValue::Undefined
        }
        "createElement" => {
            // The optional second argument is the namespace, for createElementNS.
            let namespace = match arguments.get(1) {
                Some(JsValue::String(uri)) if uri == Namespace::Svg.uri() => Namespace::Svg,
                Some(JsValue::String(uri)) if uri == Namespace::MathMl.uri() => Namespace::MathMl,
                _ => Namespace::Html,
            };
            // Only HTML element names are case-insensitive.
            let name = match namespace {
                Namespace::Html => string(0)?.to_ascii_lowercase(),
                _ => string(0)?.to_owned(),
            };
            if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '>' || c == '<')
            {
                return Err("InvalidCharacterError: invalid element name".into());
            }
            let mut element = Element::new(name, Vec::new());
            element.namespace = namespace;
            if element.is_html("template") {
                element.content = Some(window.document.create(NodeData::Fragment));
            }
            optional_node(Some(window.document.create(NodeData::Element(element))))
        }
        "createText" => {
            optional_node(Some(window.document.create(NodeData::Text(string(0)?.to_owned()))))
        }
        "createComment" => {
            optional_node(Some(window.document.create(NodeData::Comment(string(0)?.to_owned()))))
        }
        "createFragment" => optional_node(Some(window.document.create(NodeData::Fragment))),
        // DOM §4.5.1: the root of a document that is not shown, and a
        // doctype for one. They live in the same tree store as the page.
        "createDocumentNode" => optional_node(Some(window.document.create(NodeData::Document))),
        // DOMParser: a document that is not shown, holding this markup parsed
        // as a whole document. Its scripts do not run.
        "parseDocument" => {
            let mut parser = html::Parser::new(string(0)?);
            while parser.run().is_some() {}
            let parsed = parser.finish();
            let made = window.document.create(NodeData::Document);
            for child in &parsed.node(Document::ROOT).children {
                let copy = window.document.import(&parsed, *child, true);
                window.document.insert_before(made, copy, None);
            }
            optional_node(Some(made))
        }
        "createDoctype" => optional_node(Some(window.document.create(NodeData::Doctype))),
        "insertBefore" => {
            let (parent, child, reference) = (node(0)?, node(1)?, optional(2)?);
            // DOM §4.2.3 Ensure pre-insertion validity
            if window.document.is_inclusive_ancestor(child, parent) {
                return Err("HierarchyRequestError: the new child contains the parent".into());
            }
            if reference
                .is_some_and(|reference| window.document.node(reference).parent != Some(parent))
            {
                return Err("NotFoundError: the reference node is not a child of this node".into());
            }
            if matches!(
                window.document.node(parent).data,
                NodeData::Text(_) | NodeData::Comment(_) | NodeData::Doctype
            ) {
                return Err("HierarchyRequestError: this node type cannot have children".into());
            }
            // Inserting a node before itself leaves it in place.
            let reference = if reference == Some(child) {
                let siblings = &window.document.node(parent).children;
                siblings
                    .iter()
                    .position(|sibling| *sibling == child)
                    .and_then(|at| siblings.get(at + 1))
                    .copied()
            } else {
                reference
            };
            let names = contains_names(&window.document, child);
            window.document.insert_before(parent, child, reference);
            JsValue::Boolean(names)
        }
        "remove" => {
            let child = node(0)?;
            window.document.detach(child);
            JsValue::Boolean(contains_names(&window.document, child))
        }
        "clone" => {
            let (id, deep) = (node(0)?, flag(1));
            optional_node(Some(window.document.clone_subtree(id, deep)))
        }
        "getAttribute" => {
            let element = element(&window.document, node(0)?)?;
            element
                .attribute(&attribute_name(&element, string(1)?))
                .map_or(JsValue::Null, |value| JsValue::String(value.to_owned()))
        }
        "setAttribute" => {
            let (id, value) = (node(0)?, string(2)?.to_owned());
            let name = attribute_name(&element(&window.document, id)?, string(1)?);
            if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "=/>\"'".contains(c))
            {
                return Err("InvalidCharacterError: invalid attribute name".into());
            }
            if let Some(element) = window.document.attribute_mut(id, &name) {
                match element.attributes.iter_mut().find(|(key, _)| *key == name) {
                    Some(attribute) => attribute.1 = value,
                    None => element.attributes.push((name, value)),
                }
            }
            JsValue::Undefined
        }
        "removeAttribute" => {
            let id = node(0)?;
            let name = attribute_name(&element(&window.document, id)?, string(1)?);
            if let Some(element) = window.document.attribute_mut(id, &name) {
                element.remove_attribute(&name);
            }
            JsValue::Undefined
        }
        // The value of the attribute with exactly this qualified name.
        "attributeValue" => element(&window.document, node(0)?)?
            .attribute(string(1)?)
            .map_or(JsValue::Null, |value| JsValue::String(value.to_owned())),
        "removeAttributeExact" => {
            let name = string(1)?.to_owned();
            if let Some(element) = window.document.attribute_mut(node(0)?, &name) {
                element.remove_attribute(&name);
            }
            JsValue::Undefined
        }
        // The qualified name of the attribute with this namespace ("" for
        // none) and local name, or null.
        "attributeNS" => {
            let element = element(&window.document, node(0)?)?;
            let namespace = Some(string(1)?).filter(|namespace| !namespace.is_empty());
            match element.attribute_index(namespace, string(2)?) {
                Some(index) => JsValue::String(element.attributes[index].0.clone()),
                None => JsValue::Null,
            }
        }
        // DOM §4.9 setAttributeNS. Answers the qualified name of the attribute
        // that now has the value.
        "setAttributeNS" => {
            let (id, qualified, value) = (node(0)?, string(2)?, string(3)?.to_owned());
            let namespace = Some(string(1)?).filter(|namespace| !namespace.is_empty());
            // DOM §1.4 "validate and extract"
            if qualified.is_empty()
                || qualified.contains(|c: char| c.is_whitespace() || "=/>\"'".contains(c))
            {
                return Err("InvalidCharacterError: invalid qualified name".into());
            }
            let (prefix, local) = match qualified.split_once(':') {
                Some((prefix, local)) => (Some(prefix), local),
                None => (None, qualified),
            };
            let xmlns = qualified == "xmlns" || prefix == Some("xmlns");
            if (prefix.is_some() && namespace.is_none())
                || (prefix == Some("xml") && namespace != Some(XML_NAMESPACE))
                || xmlns != (namespace == Some(XMLNS_NAMESPACE))
            {
                return Err("NamespaceError: the prefix does not fit the namespace".into());
            }
            // The attribute that gets the value may have another qualified
            // name (another prefix): anything of the element may change.
            let Some(element) = window.document.element_mut(id) else {
                return Ok(JsValue::Undefined);
            };
            let name = match element.attribute_index(namespace, local) {
                Some(index) => {
                    element.attributes[index].1 = value;
                    element.attributes[index].0.clone()
                }
                None => {
                    // An attribute of another namespace with the same qualified
                    // name gives way: attributes are told apart by that name.
                    element.remove_attribute(qualified);
                    element.attributes.push((qualified.to_owned(), value));
                    if let Some(namespace) = namespace {
                        element.set_attribute_namespace(qualified, namespace);
                    }
                    qualified.to_owned()
                }
            };
            JsValue::String(name)
        }
        // The namespace of each attribute, in order, "-" for none.
        "attributeNamespaces" => {
            let element = element(&window.document, node(0)?)?;
            let namespaces: Vec<&str> = element
                .attributes
                .iter()
                .map(|(name, _)| element.attribute_namespace(name).unwrap_or("-"))
                .collect();
            JsValue::String(namespaces.join(" "))
        }
        "value" => {
            let (id, element) = (node(0)?, element(&window.document, node(0)?)?);
            match element.name.as_str() {
                // A textarea's default value is its text content (HTML §4.10.11).
                "textarea" => JsValue::String(
                    element.value.unwrap_or_else(|| text_content(&window.document, id)),
                ),
                _ => JsValue::String(element.current_value().unwrap_or("").to_owned()),
            }
        }
        "setValue" => {
            let (id, value) = (node(0)?, string(1)?.to_owned());
            if let Some(element) = window.document.element_mut(id) {
                element.value = Some(value);
            }
            JsValue::Undefined
        }
        "checked" => JsValue::Boolean(element(&window.document, node(0)?)?.is_checked()),
        "setChecked" => {
            let (id, checked) = (node(0)?, flag(1));
            if let Some(element) = window.document.element_mut(id) {
                element.checked = Some(checked);
            }
            JsValue::Undefined
        }
        // HTML §4.10.10: the selectedness of an option. `null` forgets what
        // was set, which leaves the attribute to decide.
        "setSelected" => {
            let id = node(0)?;
            let selected = match arguments.get(1) {
                Some(JsValue::Boolean(selected)) => Some(*selected),
                _ => None,
            };
            if let Some(element) = window.document.element_mut(id) {
                element.checked = selected;
            }
            JsValue::Undefined
        }
        "selectedOptions" => node_list(window.document.selected_options(node(0)?)),
        // HTML §4.10.21.5 the reset algorithm of a control: back to its defaults.
        "resetControl" => {
            if let Some(element) = window.document.element_mut(node(0)?) {
                element.value = None;
                element.checked = None;
            }
            JsValue::Undefined
        }
        "revision" => JsValue::Number(window.document.revision() as f64),
        // The script elements among a node and its descendants, if the node
        // is in the document: the ones to run when it has been inserted.
        "scripts" => {
            let root = node(0)?;
            let document = &window.document;
            let connected = document.is_inclusive_ancestor(Document::ROOT, root);
            let scripts = std::iter::once(root).chain(document.descendants(root)).filter(|node| {
                connected && document.element(*node).is_some_and(|e| e.is_html("script"))
            });
            node_list(scripts)
        }
        "innerText" => {
            let id = node(0)?;
            if !window.document.is_inclusive_ancestor(Document::ROOT, id) {
                return Ok(JsValue::Null);
            }
            let key = window.styles_key();
            let cached: &TextCache = match &window.rendered_text {
                Some(previous) if previous.key == key => previous.as_ref(),
                _ => {
                    let author = author_styles(window, &mut Vec::new());
                    let styles = window.styles(&author);
                    let text = a11y::RenderedText::for_document(&window.document, &styles);
                    window.rendered_text.insert(Box::new(TextCache { key, styles, text }))
                }
            };
            cached
                .text
                .inner_text(&window.document, &cached.styles, id)
                .map_or(JsValue::Null, JsValue::String)
        }
        // The border box of an element in the layout, as "x,y,width,height",
        // or "" if it has none.
        "rect" => {
            let id = node(0)?;
            let (styles, rects) = window.laid_out_now();
            // The boxes of the element, one for each line of an inline element.
            let boxes = rects.boxes(&window.document, &styles, id);
            // In the viewport: the document may be scrolled under it.
            let (left, top) = match rects.is_fixed(&window.document, id) {
                true => (0.0, 0.0),
                false => window.scroll,
            };
            let texts: Vec<String> = boxes
                .iter()
                .map(|(x, y, w, h)| format!("{},{},{w},{h}", x - left, y - top))
                .collect();
            JsValue::String(texts.join(";"))
        }
        // What `navigator` says the browser is, one value on each line:
        // the User-Agent string, `navigator.platform`, the platform, the
        // architecture and the bitness of the client hints, whether it is
        // mobile, and the brands as "brand<tab>major".
        "userAgent" => {
            let mut lines = vec![
                user_agent::user_agent(),
                user_agent::NAVIGATOR_PLATFORM.to_owned(),
                user_agent::PLATFORM.to_owned(),
                user_agent::ARCHITECTURE.to_owned(),
                user_agent::BITNESS.to_owned(),
                user_agent::MOBILE.to_string(),
            ];
            lines.extend(
                user_agent::brands().iter().map(|(brand, major)| format!("{brand}\t{major}")),
            );
            JsValue::String(lines.join("\n"))
        }
        // The advance width of a text that a canvas measures, by the same
        // approximation as the layout: text, font size, bold, serif, monospace.
        "textWidth" => {
            let size = match arguments.get(1) {
                Some(JsValue::Number(size)) => *size as f32,
                _ => 0.0,
            };
            JsValue::Number(f64::from(layout::text_advance(
                string(0)?,
                size,
                flag(2),
                flag(3),
                flag(4),
            )))
        }
        // The resolved value of a property of an element, or "".
        "computed" => {
            let id = node(0)?;
            let (styles, rects) = window.laid_out_now();
            let size = rects.area(&window.document, id).map(|rect| (rect.width, rect.height));
            let property = string(1)?;
            let value = styles.get(id).and_then(|style| style::resolved(style, property, size));
            JsValue::String(value.unwrap_or_default())
        }
        // HTML §4.12.1.1: an external script that a script has inserted.
        "loadScript" => {
            let script = node(0)?;
            let source =
                element(&window.document, script)?.attribute("src").unwrap_or("").to_owned();
            window.inserted_scripts.push((script, source));
            JsValue::Undefined
        }
        "rules" => JsValue::String(css::rule_texts(&string(0)?.replace('\0', "�")).join("\0")),
        // What the prelude found when it tested the patterns of the inputs.
        "patternMismatches" => {
            let mut failing: Box<[usize]> =
                string(0)?.split(',').filter_map(|id| id.parse().ok()).collect();
            failing.sort_unstable();
            if window.document.pattern_mismatch != failing {
                window.document.pattern_mismatch = failing;
                window.document.invalidate_styles();
            }
            JsValue::Undefined
        }
        "validity" => JsValue::String(form::validity(&window.document, node(0)?).flags()),
        "customValidity" => {
            let id = node(0)?;
            if arguments.len() > 1 {
                let message = string(1)?;
                if message.is_empty() {
                    window.document.custom_errors.remove(&id);
                } else {
                    window.document.custom_errors.insert(id, message.to_owned());
                }
                window.document.invalidate_styles();
            }
            JsValue::String(window.document.custom_errors.get(&id).cloned().unwrap_or_default())
        }
        "write" => {
            window.written.push_str(string(0)?);
            JsValue::Undefined
        }
        "attributeNames" => {
            let names: Vec<String> = element(&window.document, node(0)?)?
                .attributes
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            JsValue::String(names.join(" "))
        }
        "query" => {
            let (root, all) = (node(0)?, flag(2));
            let selectors = parse_selectors(string(1)?)?;
            // Looked up once: finding the target of the fragment walks the document.
            let state = window.state();
            let matches =
                window.document.descendants(root).into_iter().skip(1).filter(|candidate| {
                    selectors
                        .iter()
                        .any(|selector| selector.matches(&window.document, state, *candidate))
                });
            if all { node_list(matches) } else { node_list(matches.take(1)) }
        }
        "matches" => {
            let selectors = parse_selectors(string(1)?)?;
            let id = node(0)?;
            JsValue::Boolean(
                selectors
                    .iter()
                    .any(|selector| selector.matches(&window.document, window.state(), id)),
            )
        }
        "windowNames" => {
            let mut names = String::new();
            for id in window.document.elements() {
                if let Some(element) = window.document.element(id) {
                    for name in window_names(element) {
                        if !name.contains('\0') {
                            names.push_str(name);
                            names.push('\0');
                        }
                    }
                }
            }
            JsValue::String(names)
        }
        "namedItems" => {
            let name = string(0)?;
            node_list(window.document.elements().into_iter().filter(|id| {
                window.document.element(*id).is_some_and(|e| window_names(e).any(|n| n == name))
            }))
        }
        "getElementById" => optional_node(window.document.element_by_id(string(0)?)),
        "innerHTML" => JsValue::String(html::serialize::inner(&window.document, node(0)?)),
        "outerHTML" => JsValue::String(html::serialize::outer(&window.document, node(0)?)),
        "setInnerHTML" => {
            // A template is given new template contents.
            let (id, markup) = (window.document.content_or_self(node(0)?), string(1)?);
            let (fragment, body) = html::parse_body_fragment(markup);
            for child in window.document.node(id).children.clone() {
                window.document.detach(child);
            }
            for child in &fragment.node(body).children {
                let copy = window.document.import(&fragment, *child, true);
                window.document.insert_before(id, copy, None);
            }
            JsValue::Undefined
        }
        // CSSOM: the rules of the sheet of a `style` or `link` element are now
        // these (null: what the element says again).
        "setSheetRules" => {
            let id = node(0)?;
            match arguments.get(1) {
                Some(JsValue::String(rules)) => {
                    trace_sheet("set", rules, arguments.get(2));
                    window.sheet_rules.insert(id, rules.clone())
                }
                _ => window.sheet_rules.remove(&id),
            };
            window.document.sheets_changed();
            JsValue::Undefined
        }
        // One more rule at the end of such a sheet: scripts add rules one at
        // a time, and the rules before it are as the engine was told.
        "appendSheetRules" => {
            let rule = string(1)?;
            trace_sheet("append", rule, arguments.get(2));
            let rules = window.sheet_rules.entry(node(0)?).or_default();
            if !rules.is_empty() {
                rules.push('\n');
            }
            rules.push_str(rule);
            window.document.sheets_changed();
            JsValue::Undefined
        }
        "customDefined" => {
            window.custom_names.insert(string(0)?.to_owned());
            JsValue::Undefined
        }
        "adoptSheets" => {
            window.adopted_rules = string(0)?.to_owned();
            window.document.sheets_changed();
            JsValue::Undefined
        }
        // The text of the style sheet a `link` element refers to, once it is there.
        "linkedSheet" => {
            let element = element(&window.document, node(0)?)?;
            let rel = element.attribute("rel").unwrap_or("").to_ascii_lowercase();
            let base = window.url.as_ref().map(|url| url.href.as_str());
            let target = match (element.attribute("href"), base) {
                (Some(href), Some(base))
                    if rel.split_ascii_whitespace().any(|t| t == "stylesheet") =>
                {
                    url::parse(base, None)
                        .and_then(|base| url::parse_fetchable(href, Some(&base)))
                        .ok()
                }
                _ => None,
            };
            match target
                .and_then(|target| window.stylesheets.get(&target.href).map(|s| (target, s)))
            {
                Some((target, Stylesheet::Loaded(text))) => {
                    JsValue::String(format!("{}\n{text}", target.href))
                }
                _ => JsValue::Null,
            }
        }
        // HTML §10.2.6.3 `new Worker(url)`: the number the page knows it by.
        "workerCreate" => {
            window.workers.made += 1;
            let worker = (window.workers.made, string(0)?.to_owned(), string(1)?.to_owned());
            window.workers.started.push(worker);
            window.wake_at(Instant::now());
            JsValue::Number(f64::from(window.workers.made))
        }
        "workerPost" | "workerEnd" => {
            let number = match arguments.first() {
                Some(JsValue::Number(number)) => *number as u32,
                _ => return Err(format!("host {operation}: argument 0 must be a number")),
            };
            match operation.as_str() {
                "workerPost" => window.workers.posted.push((number, string(1)?.to_owned())),
                _ => window.workers.ended.push(number),
            }
            window.wake_at(Instant::now());
            JsValue::Undefined
        }
        // In a worker: a message for its owner, or an exception to report there.
        "workerSay" => {
            window.workers.said.push((flag(0), string(1)?.to_owned()));
            window.wake_at(Instant::now());
            JsValue::Undefined
        }
        "workerClose" => {
            window.workers.closed = true;
            window.wake_at(Instant::now());
            JsValue::Undefined
        }
        "messagePending" => {
            window.message_pending = true;
            JsValue::Undefined
        }
        "setTimer" => {
            let delay = match arguments.first() {
                Some(JsValue::Number(ms)) if *ms >= 0.0 => Duration::from_millis(*ms as u64),
                _ => Duration::ZERO,
            };
            window.wake_at(Instant::now() + delay);
            JsValue::Undefined
        }
        // A form is submitted, by the element that is argument 1 if any.
        "submit" => {
            let submission = form::submit(window, node(0)?, optional(1)?);
            if submission.is_some() {
                window.follow = submission;
            }
            JsValue::Undefined
        }
        // The URL a script gave, made absolute against the document's.
        // `new URL(input, base)`: the serialized URL, or null if it is not one.
        "url" => {
            let base = match arguments.get(1) {
                Some(JsValue::String(base)) => match url::parse(base, None) {
                    Ok(base) => Some(base),
                    Err(_) => return Ok(JsValue::Null),
                },
                _ => None,
            };
            match url::parse(string(0)?, base.as_ref()) {
                Ok(url) => JsValue::String(url.href),
                Err(_) => JsValue::Null,
            }
        }
        "resolve" => match url::parse(string(0)?, window.url.as_ref()) {
            Ok(url) => JsValue::String(url.href),
            Err(_) => return Err(format!("TypeError: Failed to parse URL from {}", string(0)?)),
        },
        // `fetch`: the event loop sends the request and reports back with
        // `__kasumi.fetched`.
        "fetch" => {
            let id = match arguments.first() {
                Some(JsValue::Number(id)) => *id as u64,
                _ => return Err("host fetch: argument 0 must be a number".into()),
            };
            let url = string(2)?;
            let url = url::parse(url, None)
                .map_err(|_| format!("TypeError: Failed to parse URL from {url}"))?;
            let headers = string(3)?
                .lines()
                .filter_map(|line| line.split_once(": "))
                .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
                .collect();
            // The body is a binary string: one character for each byte.
            let body = match arguments.get(4) {
                Some(JsValue::String(body)) => Some(binary(body)),
                _ => None,
            };
            let mode = match string(5)? {
                "no-cors" => Mode::NoCors,
                "same-origin" => Mode::SameOrigin,
                _ => Mode::Cors,
            };
            let credentials = match string(6)? {
                "omit" => Credentials::Omit,
                "include" => Credentials::Include,
                _ => Credentials::SameOrigin,
            };
            let redirect = match arguments.get(7) {
                Some(JsValue::String(mode)) if mode == "error" => Redirect::Error,
                Some(JsValue::String(mode)) if mode == "manual" => Redirect::Manual,
                _ => Redirect::Follow,
            };
            window.requests.push(ScriptRequest {
                id,
                method: string(1)?.to_owned(),
                url,
                headers,
                body,
                mode,
                credentials,
                redirect,
            });
            JsValue::Undefined
        }
        "abortFetch" => {
            if let Some(JsValue::Number(id)) = arguments.first() {
                window.aborted.push(*id as u64);
            }
            JsValue::Undefined
        }
        // `__kasumi.later`: the promise of a helper call has settled.
        "answer" => {
            let token = string(0)?.parse().map_err(|_| "TypeError: not a token".to_owned())?;
            let answer = match arguments.get(2) {
                Some(JsValue::String(reason)) => Err(reason.clone()),
                _ => Ok(string(1)?.to_owned()),
            };
            window.answers.push((token, answer));
            JsValue::Undefined
        }
        "accessible" => {
            // The nodes of the accessibility tree with this role and name
            // (null: any) that are among the start nodes and their descendants.
            let starts: Vec<NodeId> = string(0)?
                .split(',')
                .filter_map(|id| id.parse().ok())
                .map(NodeId::from_index)
                .filter(|id| window.document.contains(*id))
                .collect();
            let text = |index: usize| match arguments.get(index) {
                Some(JsValue::String(text)) => Some(text.as_str()),
                _ => None,
            };
            let (role, name) = (text(1), text(2));
            // Style sheets that have not arrived yet contribute nothing.
            let author = author_styles(window, &mut Vec::new());
            let styles = window.styles(&author);
            let tree = a11y::build(&window.document, &styles, window.focus(), window.modal());
            let mut found = Vec::new();
            tree.visit(&mut |node| {
                let Some(source) = node.source else { return };
                if role.is_none_or(|role| role == node.role)
                    && name.is_none_or(|name| Some(name) == node.name.as_deref())
                    && starts
                        .iter()
                        .any(|start| window.document.is_inclusive_ancestor(*start, source))
                {
                    found.push(source);
                }
            });
            node_list(found)
        }
        "rendered" => {
            // Of these elements, the ones that generate a box and are visible.
            let author = author_styles(window, &mut Vec::new());
            let styles = window.styles(&author);
            let shown = |id: &NodeId| {
                let mut node = Some(*id);
                while let Some(current) =
                    node.filter(|node| window.document.element(*node).is_some())
                {
                    if styles.get(current).is_none_or(|style| style.display == style::Display::None)
                    {
                        return false;
                    }
                    node = window.document.node(current).parent;
                }
                styles.get(*id).is_some_and(|style| style.visible)
            };
            let candidates = string(0)?
                .split(',')
                .filter_map(|id| id.parse().ok())
                .map(NodeId::from_index)
                .filter(|id| window.document.contains(*id));
            node_list(candidates.filter(shown))
        }
        "clipboard" => {
            let Some(clipboard) = &mut window.clipboard else { return Ok(JsValue::Null) };
            if let Some(JsValue::String(text)) = arguments.first() {
                clipboard.0 = text.as_str().into();
                JsValue::Undefined
            } else {
                JsValue::String(clipboard.0.to_string())
            }
        }
        "keyboardFocus" => {
            window.keyboard_focus = flag(0);
            JsValue::Undefined
        }
        "focused" => optional_node(window.focus()),
        "focus" => {
            window.focused = optional(0)?;
            JsValue::Undefined
        }
        // `showModal()` and what ends it: the modal dialog on top, if any.
        "modal" => {
            window.modal = optional(0)?;
            JsValue::Undefined
        }
        "navigate" => {
            // A link was followed or `location` was set (HTML §7.4.2.2
            // "navigate"): to a fragment of the document at once, to another
            // document when the event loop gets to it. URLs that cannot be
            // fetched lead nowhere.
            let (reference, replace) = (string(0)?, flag(1));
            if url::parse(reference, window.url.as_ref()).is_err() {
                return Err(format!("SyntaxError: '{reference}' is not a valid URL."));
            }
            if let Ok(target) = url::parse_fetchable(reference, window.url.as_ref()) {
                if window.is_fragment_of_document(&target) {
                    window.go_to_fragment(target, replace);
                } else {
                    let user = window.user_active;
                    window.follow = Some(Submission { url: target, post: None, replace, user });
                }
            }
            JsValue::Undefined
        }
        "setState" => {
            let state = match arguments.first() {
                Some(JsValue::String(state)) => Some(state.clone()),
                _ => None,
            };
            let reference = match arguments.get(1) {
                Some(JsValue::String(reference)) => Some(reference.as_str()),
                _ => None,
            };
            window.set_state(state, reference, flag(2))?;
            JsValue::Undefined
        }
        // `document.cookie`. A document without a URL has no cookies.
        "cookie" => JsValue::String(match &window.url {
            Some(url) => {
                window.jar.borrow_mut().for_script(url, window.cookie_context(), cookie::now())
            }
            None => String::new(),
        }),
        "setCookie" => {
            if let Some(url) = &window.url {
                let context = window.cookie_context();
                window.jar.borrow_mut().receive(url, string(0)?, false, context, cookie::now());
            }
            JsValue::Undefined
        }
        // Where the document is scrolled to, and how far it reaches: "x,y".
        "scroll" => JsValue::String(format!("{},{}", window.scroll.0, window.scroll.1)),
        "scrollSize" => {
            let (_, rects) = window.laid_out_now();
            let viewport = (crate::VIEWPORT.0 as f32, crate::VIEWPORT.1 as f32);
            let (width, height) = layout::extent(&rects, viewport);
            JsValue::String(format!("{width},{height}"))
        }
        "scrollTo" => {
            let number = |index: usize| match arguments.get(index) {
                Some(JsValue::Number(value)) if value.is_finite() => *value as f32,
                _ => 0.0,
            };
            window.scroll_to(number(0), number(1));
            JsValue::Undefined
        }
        "scrollIntoView" => {
            let alignment = |index: usize| {
                Alignment::parse(string(index)?)
                    .ok_or_else(|| "TypeError: not an alignment".to_owned())
            };
            window.scroll_into_view(node(0)?, alignment(1)?, alignment(2)?);
            JsValue::Undefined
        }
        "observeParser" => {
            window.observe_parser = flag(0);
            JsValue::Undefined
        }
        "parserAdditions" => {
            // Node zero (the document) cannot be a sibling.
            let records = window.document.insertions.take().unwrap_or_default();
            node_list(records.into_iter().flat_map(|r| {
                [
                    r.parent,
                    r.child,
                    r.previous.unwrap_or(Document::ROOT),
                    r.next.unwrap_or(Document::ROOT),
                ]
            }))
        }
        // Whether the document has targets of an observer of the layout. Saying
        // so again asks for a check: there is a new target.
        "observing" => {
            window.observing = flag(0);
            window.observed = None;
            JsValue::Undefined
        }
        // Web storage (HTML §12.2). The first argument says which area:
        // true for `sessionStorage`.
        "storageLength" | "storageKey" | "storageGet" | "storageSet" | "storageRemove"
        | "storageClear" => {
            let owner = storage::Owner {
                url: window.url.as_ref(),
                top_context: &window.top_context,
                realm: window.realm,
            };
            let mut store = window.storage.borrow_mut();
            let session = flag(0);
            let text = |value: Option<&str>| match value {
                Some(value) => JsValue::String(value.to_owned()),
                None => JsValue::Null,
            };
            match operation.as_str() {
                "storageLength" => JsValue::Number(store.length(&owner, session)? as f64),
                "storageKey" => match arguments.get(1) {
                    Some(JsValue::Number(index)) if *index >= 0.0 => {
                        text(store.key(&owner, session, *index as usize)?)
                    }
                    _ => JsValue::Null,
                },
                "storageGet" => text(store.get(&owner, session, string(1)?)?),
                "storageSet" => {
                    store.set(&owner, session, string(1)?, string(2)?)?;
                    JsValue::Undefined
                }
                "storageRemove" => {
                    store.remove(&owner, session, string(1)?)?;
                    JsValue::Undefined
                }
                _ => {
                    store.clear(&owner, session)?;
                    JsValue::Undefined
                }
            }
        }
        // Text to UTF-8, as a binary string, and back. Decoding is that of
        // Encoding §10.1.1: what is not UTF-8 becomes U+FFFD or, when the
        // second argument says so, an error. Unless the third says to keep
        // it, a byte order mark at the start is dropped.
        "trustworthy" => JsValue::Boolean(window.url.as_ref().is_some_and(site::is_trustworthy)),
        "randomBytes" => {
            let Some(JsValue::Number(size)) = arguments.first() else {
                return Err("TypeError: expected a byte length".into());
            };
            if !(0.0..=65536.0).contains(size) {
                return Err("QuotaExceededError: too many random bytes".into());
            }
            let mut bytes = vec![0; *size as usize];
            kasumi_tls::random_bytes(&mut bytes)
                .map_err(|_| "OperationError: OS randomness unavailable".to_owned())?;
            JsValue::String(bytes.into_iter().map(char::from).collect())
        }
        "utf8Encode" => JsValue::String(string(0)?.bytes().map(char::from).collect()),
        "utf8Decode" => {
            let bytes = binary(string(0)?);
            let bytes = match flag(2) {
                true => &bytes[..],
                false => bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes),
            };
            match std::str::from_utf8(bytes) {
                Ok(text) => JsValue::String(text.to_owned()),
                Err(_) if flag(1) => {
                    return Err("TypeError: The encoded data was not valid.".into());
                }
                Err(_) => JsValue::String(String::from_utf8_lossy(bytes).into_owned()),
            }
        }
        // What the form would send, as a JSON array of names and values in turn.
        "formEntries" => {
            let entries = form::entry_list(&window.document, node(0)?, optional(1)?);
            let mut json = String::from("[");
            for text in entries.iter().flat_map(|(name, value)| [name, value]) {
                if json.len() > 1 {
                    json.push(',');
                }
                json.push('"');
                for c in text.chars() {
                    match c {
                        '"' | '\\' => json.extend(['\\', c]),
                        c if c < ' ' => json.push_str(&format!("\\u{:04x}", c as u32)),
                        c => json.push(c),
                    }
                }
                json.push('"');
            }
            json.push(']');
            JsValue::String(json)
        }
        "manualScroll" => {
            if !arguments.is_empty() {
                window.history.manual = flag(0);
            }
            JsValue::Boolean(window.history.manual)
        }
        "historyLength" => JsValue::Number(window.history.length as f64),
        "historyState" => window.history.state.clone().map_or(JsValue::Null, JsValue::String),
        "go" => {
            let delta = match arguments.first() {
                Some(JsValue::Number(delta)) => *delta as i64,
                _ => 0,
            };
            window.moves.push(Move::Go(delta));
            JsValue::Undefined
        }
        "location" => JsValue::String(window.href()),
        "mediaMatches" => JsValue::Boolean(css::media_matches(string(0)?)),
        "log" => {
            eprintln!("kasumi: console.{}: {}", string(0)?, string(1)?);
            JsValue::Undefined
        }
        _ => return Err(format!("host: unknown operation {operation}")),
    })
}

fn parse_selectors(source: &str) -> Result<Vec<Selector>, String> {
    let selectors: Option<Vec<Selector>> =
        css::split_top_level(source, ',').into_iter().map(Selector::parse).collect();
    selectors
        .filter(|selectors| !selectors.is_empty())
        .ok_or_else(|| format!("SyntaxError: '{source}' is not a valid selector"))
}

fn text_content(document: &Document, id: NodeId) -> String {
    document
        .descendants(id)
        .into_iter()
        .filter_map(|node| match &document.node(node).data {
            NodeData::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// DOM §4.9 getAttribute: the name is lowercased for HTML elements only, so
/// that `viewBox` can be read from an SVG element.
fn attribute_name(element: &Element, name: &str) -> String {
    match element.namespace {
        Namespace::Html => name.to_ascii_lowercase(),
        _ => name.to_owned(),
    }
}
