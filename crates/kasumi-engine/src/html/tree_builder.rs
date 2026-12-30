//! Tree construction (HTML Standard §13.2.6), reduced to the insertion modes
//! "before head", "in head", "in body" and "after body".

use super::tokenizer::Token;
use crate::dom::{Document, Element, NodeData, NodeId};

/// §13.1.2 Void elements: never have content or an end tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Elements that belong in `head` (§13.2.6.4.4 The "in head" insertion mode).
const HEAD_CONTENT: &[&str] = &[
    "base", "link", "meta", "noscript", "script", "style", "template", "title",
];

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

/// §13.2.4.2 "special" elements (the HTML ones this builder knows about). They
/// stop the searches that close implied end tags and unmatched end tags.
const SPECIAL: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "button",
    "caption",
    "center",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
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
    "li",
    "main",
    "menu",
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
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// Elements that end "button scope" (§13.2.4.2), which bounds the search for a `p` to close.
const BUTTON_SCOPE: &[&str] = &[
    "button", "caption", "table", "td", "th", "marquee", "object",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

struct Builder {
    document: Document,
    html: NodeId,
    head: NodeId,
    /// Created when the first body content appears.
    body: Option<NodeId>,
    /// The stack of open elements below `body`, innermost last.
    open: Vec<NodeId>,
    /// An open element inside `head` (title, style, script), if any.
    open_in_head: Option<NodeId>,
}

pub(crate) fn build(tokens: impl Iterator<Item = Token>) -> Document {
    let mut document = Document::new();
    let mut tokens = tokens.peekable();
    if matches!(tokens.peek(), Some(Token::Doctype)) {
        tokens.next();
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
        open_in_head: None,
    };
    for token in tokens {
        builder.process(token);
    }
    builder.body();
    builder.document
}

fn element(name: &str, attributes: Vec<(String, String)>) -> NodeData {
    NodeData::Element(Element {
        name: name.to_owned(),
        attributes,
    })
}

impl Builder {
    fn body(&mut self) -> NodeId {
        *self
            .body
            .get_or_insert_with(|| self.document.append(self.html, element("body", Vec::new())))
    }

    /// Where new nodes go: the current node (§13.2.4.3).
    fn current(&mut self) -> NodeId {
        match self.open.last() {
            Some(node) => *node,
            None => self.body(),
        }
    }

    fn current_is(&self, name: &str) -> bool {
        self.open
            .last()
            .is_some_and(|node| self.document.is_element(*node, name))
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

    fn process(&mut self, token: Token) {
        match token {
            Token::Doctype => {}
            Token::Comment(data) => {
                let parent = match (self.open_in_head, self.body) {
                    (Some(node), _) => node,
                    (None, None) => self.head,
                    (None, Some(_)) => self.current(),
                };
                self.document.append(parent, NodeData::Comment(data));
            }
            Token::Text(text) => self.text(&text),
            Token::StartTag { name, attributes } => self.start_tag(name, attributes),
            Token::EndTag { name } => self.end_tag(&name),
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(node) = self.open_in_head {
            self.document.append_text(node, text);
            return;
        }
        // Whitespace before the body does not start it.
        if self.body.is_none() && text.chars().all(|c| c.is_ascii_whitespace()) {
            return;
        }
        let parent = self.current();
        self.document.append_text(parent, text);
    }

    fn start_tag(&mut self, name: String, attributes: Vec<(String, String)>) {
        match name.as_str() {
            "html" => return self.add_attributes(self.html, attributes),
            "head" if self.body.is_none() => return,
            "body" => {
                let body = self.body();
                return self.add_attributes(body, attributes);
            }
            _ => {}
        }
        if self.body.is_none() && HEAD_CONTENT.contains(&name.as_str()) {
            let node = self.document.append(self.head, element(&name, attributes));
            if !VOID.contains(&name.as_str()) {
                self.open_in_head = Some(node);
            }
            return;
        }
        self.open_in_head = None;

        if CLOSES_P.contains(&name.as_str()) {
            self.close_p();
        }
        match name.as_str() {
            "li" => self.close_item(&["li"]),
            "dd" | "dt" => self.close_item(&["dd", "dt"]),
            // A heading cannot be nested directly in another heading.
            heading if HEADINGS.contains(&heading) => {
                if self.open.last().is_some_and(|node| {
                    self.document
                        .element(*node)
                        .is_some_and(|e| HEADINGS.contains(&e.name.as_str()))
                }) {
                    self.open.pop();
                }
            }
            "option" if self.current_is("option") => {
                self.open.pop();
            }
            _ => {}
        }

        let parent = self.current();
        let node = self.document.append(parent, element(&name, attributes));
        if !VOID.contains(&name.as_str()) {
            self.open.push(node);
        }
    }

    fn end_tag(&mut self, name: &str) {
        if self.open_in_head.take().is_some() || matches!(name, "head" | "body" | "html") {
            return;
        }
        if name == "p" {
            if !self.close_p() {
                // An end tag "p" with no p in button scope: act as if "<p>" came first.
                let parent = self.current();
                self.document.append(parent, element("p", Vec::new()));
            }
            return;
        }
        // "in body", any other end tag: close the innermost matching element,
        // unless a special element is in the way.
        self.close_until(|open| open == name, |open| SPECIAL.contains(&open));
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
            let Some(open) = self.document.element(self.open[index]) else {
                continue;
            };
            if matches(&open.name) {
                self.open.truncate(index);
                return true;
            }
            if barrier(&open.name) {
                return false;
            }
        }
        false
    }
}
