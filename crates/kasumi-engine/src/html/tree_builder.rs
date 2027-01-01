//! Tree construction (HTML Standard §13.2.6).
//!
//! The insertion modes are folded into one set of rules: "in head" while no body
//! content has been seen, then "in body" with the table modes handled inline.

use super::foreign;
use super::tokenizer::{Token, Tokenizer};
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use std::collections::HashSet;

/// §13.1.2 Void elements: never have content or an end tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Elements that belong in `head` (§13.2.6.4.4 The "in head" insertion mode).
const HEAD_CONTENT: &[&str] =
    &["base", "link", "meta", "noscript", "script", "style", "template", "title"];

/// Start tags that close an open `p` element (§13.2.6.4.7, "in body").
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "ul",
];

/// §13.2.4.2 "special" elements (the HTML ones). They stop the searches that
/// close implied end tags and unmatched end tags, and anchor the adoption agency.
const SPECIAL: &[&str] = &[
    "address",
    "area",
    "article",
    "aside",
    "base",
    "blockquote",
    "body",
    "br",
    "button",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "iframe",
    "img",
    "input",
    "li",
    "link",
    "main",
    "menu",
    "meta",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "select",
    "summary",
    "table",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// §13.2.4.3 Formatting elements, tracked in the list of active formatting elements.
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

/// Elements that end "button scope" (§13.2.4.2), which bounds the search for a `p` to close.
const BUTTON_SCOPE: &[&str] = &["button", "caption", "table", "td", "th", "marquee", "object"];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
const TABLE_SECTIONS: &[&str] = &["tbody", "thead", "tfoot"];

/// The current nodes of the table insertion modes: what is inserted there
/// and is not part of a table is foster parented (§13.2.6.1).
const TABLE_CONTEXT: &[&str] = &["table", "tbody", "thead", "tfoot", "tr"];

/// Elements the table insertion modes insert in place (§13.2.6.4.9 "in table").
const TABLE_CONTENT: &[&str] = &[
    "caption", "col", "colgroup", "form", "script", "style", "tbody", "td", "template", "tfoot",
    "th", "thead", "tr",
];

/// What "generate implied end tags" closes (§13.2.6.3).
const IMPLIED_END: &[&str] =
    &["dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc"];

/// Elements that end the default scope (§13.2.4.2 "has an element in scope").
const SCOPE: &[&str] =
    &["applet", "caption", "html", "table", "td", "th", "marquee", "object", "template"];

/// An entry of the list of active formatting elements (§13.2.4.3).
#[derive(Clone, Copy, PartialEq)]
enum Formatting {
    /// Inserted when entering a table cell or caption.
    Marker,
    Element(NodeId),
}

struct Builder {
    document: Document,
    html: NodeId,
    head: NodeId,
    /// Created when the first body content appears.
    body: Option<NodeId>,
    /// The stack of open elements below `body`, innermost last.
    open: Vec<NodeId>,
    formatting: Vec<Formatting>,
    /// An open element inside `head` (title, style, script), if any.
    open_in_head: Option<NodeId>,
    /// Set after `<pre>` and `<textarea>`: a newline right after the start tag is dropped.
    skip_newline: bool,
    /// A script element whose end tag was just seen: the parser pauses to run it.
    script_ready: Option<NodeId>,
    /// The names scripts have defined as custom elements.
    custom: HashSet<String>,
    /// A custom element that was just inserted: the parser pauses for its
    /// constructor and callbacks to run before what is in it is parsed.
    custom_ready: Option<NodeId>,
}

/// Why the parser stopped before the end of its input.
pub(crate) enum Paused {
    /// A script element is complete, and started on this line.
    Script(NodeId, i32),
    /// A custom element was inserted (HTML §13.2.6.1 "create an element for the token").
    Custom(NodeId),
}

/// An HTML parser that pauses at every `</script>`, so that the script can run
/// against the tree as built so far (§13.2.6.4.4, "an end tag whose tag name is script").
pub(crate) struct Parser {
    tokens: Tokenizer,
    /// A token read ahead.
    peeked: Option<Token>,
    builder: Builder,
}

impl Parser {
    pub fn new(source: &str) -> Self {
        Self::with_body(source, false)
    }

    /// `in_body`: start as if `<body>` had been seen, as fragment parsing does.
    fn with_body(source: &str, in_body: bool) -> Self {
        let mut document = Document::new();
        let mut tokens = Tokenizer::new(source);
        let mut peeked = tokens.next();
        if matches!(peeked, Some(Token::Doctype)) {
            peeked = None;
            document.append(Document::ROOT, NodeData::Doctype);
        }
        // §13.2.6.4.2-3: the html and head elements exist even when their tags are omitted.
        let html = document.append(Document::ROOT, element("html", Vec::new()));
        let head = document.append(html, element("head", Vec::new()));
        let mut builder = Builder {
            document,
            html,
            head,
            body: None,
            open: Vec::new(),
            formatting: Vec::new(),
            open_in_head: None,
            skip_newline: false,
            script_ready: None,
            custom: HashSet::new(),
            custom_ready: None,
        };
        if in_body {
            builder.body();
        }
        Parser { tokens, peeked, builder }
    }

    /// The names of the custom elements scripts have defined so far.
    pub fn define(&mut self, names: &HashSet<String>) {
        if self.builder.custom.len() != names.len() {
            self.builder.custom = names.clone();
        }
    }

    /// Parses until a script element is complete or a custom element was
    /// inserted and returns it, or until the end of the input and returns `None`.
    pub fn run(&mut self) -> Option<Paused> {
        let mut line = 1;
        loop {
            // The tokenizer reads markup differently inside SVG and MathML.
            self.tokens.foreign = self.builder.current_is_foreign();
            let Some(token) = self.peeked.take().or_else(|| self.tokens.next()) else { break };
            if matches!(&token, Token::StartTag { name, .. } if name == "script") {
                line = self.tokens.line();
            }
            self.builder.process(token);
            if let Some(script) = self.builder.script_ready.take() {
                return Some(Paused::Script(script, line));
            }
            if let Some(element) = self.builder.custom_ready.take() {
                return Some(Paused::Custom(element));
            }
        }
        self.builder.body();
        None
    }

    /// What a script has written with `document.write`: it is parsed next,
    /// before the rest of the input.
    pub fn write(&mut self, text: &str) {
        self.tokens.insert(text);
    }

    /// The document under construction. It may be swapped out while a script runs.
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.builder.document
    }

    pub fn finish(self) -> Document {
        self.builder.document
    }
}

/// Parses `source` as the children of a body element and returns the document
/// holding them, with its body (a simplification of §13.4 fragment parsing).
pub(crate) fn parse_body_fragment(source: &str) -> (Document, NodeId) {
    let mut parser = Parser::with_body(source, true);
    while parser.run().is_some() {}
    let body = parser.builder.body();
    (parser.finish(), body)
}

fn element(name: &str, attributes: Vec<(String, String)>) -> NodeData {
    NodeData::Element(Element::new(name.to_owned(), attributes))
}

impl Builder {
    fn body(&mut self) -> NodeId {
        *self
            .body
            .get_or_insert_with(|| self.document.append(self.html, element("body", Vec::new())))
    }

    /// The current node (§13.2.4.3).
    fn current(&mut self) -> NodeId {
        match self.open.last() {
            Some(node) => *node,
            None => self.body(),
        }
    }

    /// The name of an HTML element. Empty for SVG and MathML elements, so that
    /// rules about HTML elements never apply to their namesakes (`a`, `title`).
    fn name(&self, node: NodeId) -> &str {
        match self.document.element(node) {
            Some(element) if element.namespace == Namespace::Html => element.name.as_str(),
            _ => "",
        }
    }

    fn current_is_foreign(&self) -> bool {
        self.open
            .last()
            .and_then(|node| self.document.element(*node))
            .is_some_and(|element| element.namespace != Namespace::Html)
    }

    /// Whether `node` ends every scope: the foreign elements among the scope
    /// markers of §13.2.4.2, and `template`.
    fn is_scope_boundary(&self, node: NodeId) -> bool {
        self.document.element(node).is_some_and(|element| {
            foreign::is_html_integration_point(element)
                || foreign::is_text_integration_point(element)
                || element.is_html("template")
        })
    }

    /// §13.2.4.2 "has an element in scope".
    fn in_scope(&self, name: &str) -> bool {
        for node in self.open.iter().rev() {
            if self.name(*node) == name {
                return true;
            }
            if SCOPE.contains(&self.name(*node)) || self.is_scope_boundary(*node) {
                return false;
            }
        }
        false
    }

    /// §13.2.6.3 "generate implied end tags", except for `except`.
    fn generate_implied_end_tags(&mut self, except: &str) {
        while let Some(node) = self.open.last() {
            let name = self.name(*node);
            if !IMPLIED_END.contains(&name) || name == except {
                break;
            }
            self.open.pop();
        }
    }

    /// §13.2.6.1 "the appropriate place for inserting a node": the parent, and
    /// the child to insert before (`None` for the end). `table_content` says
    /// that the node may stay inside a table; otherwise, when the current node
    /// is a table part, the place is before the table (foster parenting).
    fn place(&mut self, table_content: bool) -> (NodeId, Option<NodeId>) {
        let target = self.current();
        if table_content || !TABLE_CONTEXT.contains(&self.name(target)) {
            return (self.document.content_or_self(target), None);
        }
        let last = |builder: &Builder, name: &str| {
            builder.open.iter().rposition(|node| builder.name(*node) == name)
        };
        let Some(table) = last(self, "table") else {
            return (target, None);
        };
        if let Some(template) = last(self, "template")
            && template > table
        {
            return (self.document.content_or_self(self.open[template]), None);
        }
        match self.document.node(self.open[table]).parent {
            Some(parent) => (parent, Some(self.open[table])),
            None if table > 0 => (self.open[table - 1], None),
            None => (self.body(), None),
        }
    }

    fn current_is(&self, names: &[&str]) -> bool {
        self.open.last().is_some_and(|node| names.contains(&self.name(*node)))
    }

    fn insert(&mut self, name: &str, attributes: Vec<(String, String)>) -> NodeId {
        let hidden_input = name == "input"
            && attributes
                .iter()
                .any(|(key, value)| key == "type" && value.eq_ignore_ascii_case("hidden"));
        let (parent, before) = self.place(TABLE_CONTENT.contains(&name) || hidden_input);
        let node = self.document.insert_new(parent, before, element(name, attributes));
        if !VOID.contains(&name) {
            self.open.push(node);
        }
        if self.custom.contains(name) {
            self.custom_ready = Some(node);
        }
        node
    }

    /// §13.2.6.1 "insert a foreign element".
    fn insert_foreign(
        &mut self,
        name: &str,
        attributes: Vec<(String, String)>,
        namespace: Namespace,
        self_closing: bool,
    ) {
        let (parent, before) = self.place(false);
        let element = foreign::element(name, attributes, namespace);
        let node = self.document.insert_new(parent, before, NodeData::Element(element));
        if !self_closing {
            self.open.push(node);
        }
    }

    /// "in body", a start tag "html" or "body": add only the attributes that are missing.
    fn add_attributes(&mut self, target: NodeId, attributes: Vec<(String, String)>) {
        let Some(element) = self.document.element_mut(target) else {
            return;
        };
        for (name, value) in attributes {
            if element.attribute(&name).is_none() {
                element.attributes.push((name, value));
            }
        }
    }

    /// §13.2.6 "tree construction dispatcher": whether `token` is processed
    /// by the rules for foreign content rather than the HTML ones.
    fn is_for_foreign_content(&self, token: &Token) -> bool {
        let Some(current) = self.open.last().and_then(|node| self.document.element(*node)) else {
            return false;
        };
        if current.namespace == Namespace::Html {
            return false;
        }
        let start_tag = match token {
            Token::StartTag { name, .. } => Some(name.as_str()),
            _ => None,
        };
        let text = matches!(token, Token::Text(_));
        if foreign::is_text_integration_point(current)
            && (text || start_tag.is_some_and(|name| !["mglyph", "malignmark"].contains(&name)))
        {
            return false;
        }
        if current.namespace == Namespace::MathMl
            && current.name == "annotation-xml"
            && start_tag == Some("svg")
        {
            return false;
        }
        if foreign::is_html_integration_point(current) && (text || start_tag.is_some()) {
            return false;
        }
        true
    }

    /// Pops the foreign elements a token breaks out of
    /// (§13.2.6.5, a start tag whose tag name is one of "b", "big", …).
    fn break_out_of_foreign_content(&mut self) {
        while let Some(element) = self.open.last().and_then(|node| self.document.element(*node)) {
            if element.namespace == Namespace::Html
                || foreign::is_text_integration_point(element)
                || foreign::is_html_integration_point(element)
            {
                break;
            }
            self.open.pop();
        }
    }

    /// §13.2.6.5 The rules for parsing tokens in foreign content.
    fn foreign_content(&mut self, token: Token) {
        match token {
            Token::Doctype => {}
            Token::Comment(data) => {
                let parent = self.current();
                self.document.append(parent, NodeData::Comment(data));
            }
            Token::Text(text) => {
                let parent = self.current();
                self.document.append_text(parent, &text);
            }
            Token::StartTag { name, attributes, self_closing } => {
                if foreign::breaks_out(&name, &attributes) {
                    self.break_out_of_foreign_content();
                    return self.start_tag(name, attributes, self_closing);
                }
                let namespace = self
                    .open
                    .last()
                    .and_then(|node| self.document.element(*node))
                    .map_or(Namespace::Html, |element| element.namespace);
                self.insert_foreign(&name, attributes, namespace, self_closing);
            }
            Token::EndTag { name } => {
                if name == "br" || name == "p" {
                    self.break_out_of_foreign_content();
                    return self.end_tag(&name);
                }
                for index in (0..self.open.len()).rev() {
                    let Some(element) = self.document.element(self.open[index]) else { return };
                    // The first node that is an HTML element handles the tag.
                    if element.namespace == Namespace::Html {
                        return self.end_tag(&name);
                    }
                    if element.name.eq_ignore_ascii_case(&name) {
                        self.open.truncate(index);
                        return;
                    }
                }
            }
        }
    }

    fn process(&mut self, token: Token) {
        if self.is_for_foreign_content(&token) {
            return self.foreign_content(token);
        }
        let skip_newline = std::mem::take(&mut self.skip_newline);
        match token {
            Token::Doctype => {}
            Token::Comment(data) => {
                let parent = match (self.open_in_head, self.body) {
                    (Some(node), _) => node,
                    _ if !self.open.is_empty() => self.place(true).0,
                    (None, None) => self.head,
                    (None, Some(_)) => self.current(),
                };
                self.document.append(parent, NodeData::Comment(data));
            }
            Token::Text(text) => {
                let text =
                    if skip_newline { text.strip_prefix('\n').unwrap_or(&text) } else { &text };
                self.text(text);
            }
            Token::StartTag { name, attributes, self_closing } => {
                self.start_tag(name, attributes, self_closing);
            }
            Token::EndTag { name } => self.end_tag(&name),
        }
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(node) = self.open_in_head {
            self.document.append_text(node, text);
            return;
        }
        let whitespace = text.chars().all(|c| c.is_ascii_whitespace());
        // Whitespace before the body does not start it.
        if self.body.is_none() && self.open.is_empty() && whitespace {
            return;
        }
        // §13.2.6.4.10 "in table text": whitespace stays in the table, other
        // text is foster parented.
        if whitespace && self.current_is(TABLE_CONTEXT) {
            let parent = self.current();
            return self.document.append_text(parent, text);
        }
        self.reconstruct_formatting();
        let (parent, before) = self.place(false);
        self.document.insert_text(parent, before, text);
    }

    fn start_tag(&mut self, name: String, attributes: Vec<(String, String)>, self_closing: bool) {
        let name = name.as_str();
        let in_template = self.open.iter().any(|node| self.name(*node) == "template");
        match name {
            // §13.2.6.4.7: ignored while a template is open.
            "html" | "head" | "body" if in_template => return,
            "html" => return self.add_attributes(self.html, attributes),
            "head" if self.body.is_none() => return,
            "body" => {
                let body = self.body();
                return self.add_attributes(body, attributes);
            }
            // §13.2.6.4.4 "in head", a start tag whose tag name is "template".
            // The contents are parsed into a fragment of their own.
            "template" => {
                self.open_in_head = None;
                let node = if self.body.is_none() && self.open.is_empty() {
                    self.document.append(self.head, element(name, attributes))
                } else {
                    let (parent, before) = self.place(true);
                    self.document.insert_new(parent, before, element(name, attributes))
                };
                let content = self.document.create(NodeData::Fragment);
                if let Some(template) = self.document.element_mut(node) {
                    template.content = Some(content);
                }
                self.open.push(node);
                self.formatting.push(Formatting::Marker);
                return;
            }
            _ => {}
        }
        if self.body.is_none() && self.open.is_empty() && HEAD_CONTENT.contains(&name) {
            let node = self.document.append(self.head, element(name, attributes));
            if !VOID.contains(&name) {
                self.open_in_head = Some(node);
            }
            return;
        }
        self.open_in_head = None;

        if CLOSES_P.contains(&name) {
            self.close_p();
        }
        match name {
            "li" => self.close_item(&["li"]),
            "dd" | "dt" => self.close_item(&["dd", "dt"]),
            // A heading cannot be nested directly in another heading.
            _ if HEADINGS.contains(&name) && self.current_is(HEADINGS) => {
                self.open.pop();
            }
            // Inside a select, a new option or group ends the ones before it.
            "option" if self.in_scope("select") => self.generate_implied_end_tags("optgroup"),
            "optgroup" | "hr" if self.in_scope("select") => self.generate_implied_end_tags(""),
            "option" | "optgroup" => {
                if self.current_is(&["option"]) {
                    self.open.pop();
                }
            }
            // A select cannot contain a select or an input: they end it.
            "select" if self.in_scope("select") => {
                self.close_until(|open| open == "select", |_| false);
                return;
            }
            "input" if self.in_scope("select") => {
                self.close_until(|open| open == "select", |_| false);
            }
            // "in table", a start tag whose tag name is "table": the open table ends.
            "table" if self.current_is(TABLE_CONTEXT) => {
                self.close_until(|open| open == "table", |_| false);
            }
            // §13.2.6.4.7: the element is in the SVG or MathML namespace.
            "svg" | "math" => {
                self.reconstruct_formatting();
                let namespace = if name == "svg" { Namespace::Svg } else { Namespace::MathMl };
                return self.insert_foreign(name, attributes, namespace, self_closing);
            }
            "button" => {
                // A button cannot contain a button.
                self.close_until(|open| open == "button", |open| BUTTON_SCOPE.contains(&open));
            }
            "a" | "nobr" if self.active_formatting(name).is_some() => {
                self.adoption_agency(name);
                if let Some(index) = self.active_formatting(name)
                    && let Formatting::Element(node) = self.formatting.remove(index)
                {
                    self.open.retain(|open| *open != node);
                }
            }
            // §13.2.6.4.9-15: the table insertion modes.
            "caption" | "colgroup" | "col" => self.pop_until(&["table"]),
            _ if TABLE_SECTIONS.contains(&name) => self.pop_until(&["table"]),
            "tr" => {
                self.pop_until(&["table", "tbody", "thead", "tfoot"]);
                if self.current_is(&["table"]) {
                    self.insert("tbody", Vec::new());
                }
            }
            "td" | "th" => {
                self.pop_until(&["table", "tbody", "thead", "tfoot", "tr"]);
                if self.current_is(&["table"]) {
                    self.insert("tbody", Vec::new());
                }
                if self.current_is(TABLE_SECTIONS) {
                    self.insert("tr", Vec::new());
                }
            }
            _ => {}
        }

        // Block-level start tags do not reconstruct; everything else does.
        if !CLOSES_P.contains(&name)
            && !["li", "dd", "dt", "caption", "col", "colgroup", "tr", "td", "th"].contains(&name)
            && !TABLE_SECTIONS.contains(&name)
        {
            self.reconstruct_formatting();
        }
        let node = self.insert(name, attributes);
        if FORMATTING.contains(&name) {
            self.formatting.push(Formatting::Element(node));
        }
        match name {
            "td" | "th" | "caption" => self.formatting.push(Formatting::Marker),
            "pre" | "listing" | "textarea" => self.skip_newline = true,
            _ => {}
        }
    }

    fn end_tag(&mut self, name: &str) {
        if name == "script" {
            let in_body = self.open.iter().rev().find(|node| self.name(**node) == "script");
            self.script_ready =
                self.open_in_head.or(in_body.copied()).filter(|node| self.name(*node) == "script");
        }
        if self.open_in_head.take().is_some() || matches!(name, "head" | "body" | "html") {
            return;
        }
        match name {
            "p" => {
                if !self.close_p() {
                    // An end tag "p" with no p in button scope: act as if "<p>" came first.
                    let (parent, before) = self.place(false);
                    self.document.insert_new(parent, before, element("p", Vec::new()));
                }
            }
            "br" => self.start_tag("br".into(), Vec::new(), false),
            // §13.2.6.4.4 "in head", an end tag whose tag name is "template".
            "template" => {
                if self.close_until(|open| open == "template", |_| false) {
                    while let Some(entry) = self.formatting.pop() {
                        if entry == Formatting::Marker {
                            break;
                        }
                    }
                }
            }
            _ if HEADINGS.contains(&name) => {
                self.close_until(|open| HEADINGS.contains(&open), |open| open == "table");
            }
            _ if FORMATTING.contains(&name) => self.adoption_agency(name),
            "td" | "th" | "caption" => {
                if self.close_until(|open| open == name, |open| open == "table") {
                    // Clear the list of active formatting elements up to the last marker.
                    while let Some(entry) = self.formatting.pop() {
                        if entry == Formatting::Marker {
                            break;
                        }
                    }
                }
            }
            "table" | "tbody" | "thead" | "tfoot" | "tr" => {
                self.close_until(|open| open == name, |open| open == "table");
            }
            // Block-level end tags: implied end tags are generated, so only scope
            // boundaries stop the search.
            _ if CLOSES_P.contains(&name)
                || ["li", "dd", "dt", "button", "select"].contains(&name) =>
            {
                self.close_until(
                    |open| open == name,
                    |open| ["table", "td", "th", "caption"].contains(&open),
                );
            }
            // "in body", any other end tag: close the innermost matching element,
            // unless a special element is in the way.
            _ => {
                self.close_until(|open| open == name, |open| SPECIAL.contains(&open));
            }
        }
    }

    /// Closes the `p` element in button scope, if there is one.
    fn close_p(&mut self) -> bool {
        self.close_until(|open| open == "p", |open| BUTTON_SCOPE.contains(&open))
    }

    /// "in body", a start tag "li" / "dd" / "dt": close the previous item of the same list.
    fn close_item(&mut self, names: &[&str]) {
        self.close_until(
            |open| names.contains(&open),
            |open| SPECIAL.contains(&open) && !["address", "div", "p"].contains(&open),
        );
        self.close_p();
    }

    /// Walks the stack of open elements from the innermost one. Pops through the
    /// first element `matches` accepts and returns true; stops and returns false
    /// at the first element `barrier` accepts.
    fn close_until(
        &mut self,
        matches: impl Fn(&str) -> bool,
        barrier: impl Fn(&str) -> bool,
    ) -> bool {
        for index in (0..self.open.len()).rev() {
            let name = self.name(self.open[index]);
            if matches(name) {
                self.open.truncate(index);
                return true;
            }
            if barrier(name) || self.is_scope_boundary(self.open[index]) {
                return false;
            }
        }
        false
    }

    /// "Clear the stack back to a table context": pops until the current node is
    /// one of `names`. Does nothing if none of them is open.
    fn pop_until(&mut self, names: &[&str]) {
        // A template is a table context of its own.
        let found = self.open.iter().rposition(|node| {
            let name = self.name(*node);
            names.contains(&name) || name == "template"
        });
        if let Some(index) = found {
            self.open.truncate(index + 1);
        }
    }

    /// The index of the last active formatting element named `name` after the last marker.
    fn active_formatting(&self, name: &str) -> Option<usize> {
        for (index, entry) in self.formatting.iter().enumerate().rev() {
            match entry {
                Formatting::Marker => return None,
                Formatting::Element(node) if self.name(*node) == name => return Some(index),
                Formatting::Element(_) => {}
            }
        }
        None
    }

    fn clone_element(&mut self, node: NodeId, parent: NodeId) -> NodeId {
        self.clone_element_before(node, parent, None)
    }

    fn clone_element_before(
        &mut self,
        node: NodeId,
        parent: NodeId,
        before: Option<NodeId>,
    ) -> NodeId {
        let data = self.document.element(node).cloned().map(NodeData::Element);
        let data = data.unwrap_or(NodeData::Comment(String::new()));
        self.document.insert_new(parent, before, data)
    }

    /// §13.2.4.3 Reconstruct the active formatting elements: reopen the ones
    /// that were closed implicitly, e.g. by the end of a paragraph.
    fn reconstruct_formatting(&mut self) {
        let is_open = |builder: &Builder, entry: &Formatting| match entry {
            Formatting::Marker => true,
            Formatting::Element(node) => builder.open.contains(node),
        };
        let mut first = self.formatting.len();
        while first > 0 && !is_open(self, &self.formatting[first - 1]) {
            first -= 1;
        }
        for index in first..self.formatting.len() {
            let Formatting::Element(node) = self.formatting[index] else {
                continue;
            };
            let (parent, before) = self.place(false);
            let clone = self.clone_element_before(node, parent, before);
            self.open.push(clone);
            self.formatting[index] = Formatting::Element(clone);
        }
    }

    /// §13.2.6.4.7 The adoption agency algorithm, for an end tag of a formatting
    /// element that is not the current node: repairs misnested formatting.
    fn adoption_agency(&mut self, subject: &str) {
        if self.current_is(&[subject])
            && !self.formatting.contains(&Formatting::Element(self.open[self.open.len() - 1]))
        {
            self.open.pop();
            return;
        }
        for _ in 0..8 {
            let Some(list_index) = self.active_formatting(subject) else {
                // No such formatting element: treat as any other end tag.
                self.close_until(|open| open == subject, |open| SPECIAL.contains(&open));
                return;
            };
            let Formatting::Element(formatting_element) = self.formatting[list_index] else {
                return;
            };
            let Some(stack_index) = self.open.iter().position(|node| *node == formatting_element)
            else {
                self.formatting.remove(list_index);
                return;
            };
            // The furthest block: the topmost special element below the formatting element.
            let Some(mut block_index) = (stack_index + 1..self.open.len())
                .find(|i| SPECIAL.contains(&self.name(self.open[*i])))
            else {
                self.open.truncate(stack_index);
                self.formatting.remove(list_index);
                return;
            };
            let furthest_block = self.open[block_index];
            let common_ancestor = match stack_index {
                0 => self.body(),
                _ => self.open[stack_index - 1],
            };

            let mut bookmark = list_index;
            let mut last_node = furthest_block;
            let mut index = block_index;
            let mut inner = 0;
            loop {
                inner += 1;
                index -= 1;
                let node = self.open[index];
                if node == formatting_element {
                    break;
                }
                let entry = self.formatting.iter().position(|e| *e == Formatting::Element(node));
                let entry = match entry {
                    Some(entry) if inner > 3 => {
                        self.formatting.remove(entry);
                        if entry < bookmark {
                            bookmark -= 1;
                        }
                        None
                    }
                    other => other,
                };
                let Some(entry) = entry else {
                    self.open.remove(index);
                    block_index -= 1;
                    continue;
                };
                let clone = self.clone_element(node, common_ancestor);
                self.formatting[entry] = Formatting::Element(clone);
                self.open[index] = clone;
                if last_node == furthest_block {
                    bookmark = entry + 1;
                }
                self.document.reparent(last_node, clone);
                last_node = clone;
            }
            self.document.reparent(last_node, common_ancestor);

            let clone = self.clone_element(formatting_element, furthest_block);
            // The clone was appended after the block's children; move them into it.
            self.document.reparent(clone, common_ancestor);
            self.document.move_children(furthest_block, clone);
            self.document.reparent(clone, furthest_block);

            let old =
                self.formatting.iter().position(|e| *e == Formatting::Element(formatting_element));
            if let Some(old) = old {
                self.formatting.remove(old);
                if old < bookmark {
                    bookmark -= 1;
                }
            }
            self.formatting.insert(bookmark.min(self.formatting.len()), Formatting::Element(clone));
            self.open.remove(stack_index);
            self.open.insert(block_index, clone);
        }
    }
}
