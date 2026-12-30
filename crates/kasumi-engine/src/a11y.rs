//! Builds the accessibility tree of a document, as Chromium would expose it.
//!
//! Roles are Chromium's internal role names. Until style and layout exist, what
//! is rendered and how whitespace collapses is derived from the element names.

use crate::dom::{Document, NodeData, NodeId};

/// One node of the accessibility tree. Ignored nodes are not represented.
#[derive(Debug, Clone, PartialEq)]
pub struct AxNode {
    pub role: &'static str,
    pub name: Option<String>,
    pub value: Option<String>,
    pub properties: Vec<(&'static str, AxProperty)>,
    pub children: Vec<AxNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxProperty {
    Bool(bool),
    Number(i64),
}

impl AxNode {
    fn new(role: &'static str) -> Self {
        AxNode {
            role,
            name: None,
            value: None,
            properties: Vec::new(),
            children: Vec::new(),
        }
    }

    fn named(role: &'static str, name: impl Into<String>) -> Self {
        AxNode {
            name: Some(name.into()),
            ..AxNode::new(role)
        }
    }
}

/// Elements that generate no boxes (`display: none` in the UA style sheet, HTML §15.3.1).
const NOT_RENDERED: &[&str] = &[
    "area", "base", "datalist", "head", "link", "meta", "noembed", "noframes", "noscript", "param",
    "rp", "script", "style", "template", "title",
];

/// Elements that start a new line of text: block-level boxes in the UA style
/// sheet (HTML §15.3), plus the inline-level ones that are their own formatting context.
const BREAKS_TEXT: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "button",
    "center",
    "dd",
    "details",
    "dialog",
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
    "hr",
    "html",
    "legend",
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

pub(crate) fn build(document: &Document) -> AxNode {
    let html = document.child_element(Document::ROOT, "html");
    let title = html
        .and_then(|html| document.child_element(html, "head"))
        .and_then(|head| document.child_element(head, "title"))
        .map(|title| collapse(&text_content(document, title)).trim().to_owned());

    let mut root = AxNode::new("RootWebArea");
    root.name = title.filter(|title| !title.is_empty());
    // With no focused element, the document itself has focus.
    root.properties.push(("focused", AxProperty::Bool(true)));

    if let Some(body) = html.and_then(|html| document.child_element(html, "body")) {
        let builder = Builder {
            document,
            text: rendered_text(document, body),
        };
        root.children = builder.node(body, 0);
    }
    root
}

struct Builder<'a> {
    document: &'a Document,
    /// The rendered text of each text node, after whitespace collapsing.
    text: Vec<(NodeId, String)>,
}

impl Builder<'_> {
    fn rendered(&self, id: NodeId) -> Option<&str> {
        self.text
            .iter()
            .find(|(node, _)| *node == id)
            .map(|(_, text)| text.as_str())
    }

    /// The accessibility nodes for a DOM node. `list_depth` counts enclosing lists.
    fn node(&self, id: NodeId, list_depth: i64) -> Vec<AxNode> {
        let element = match &self.document.node(id).data {
            NodeData::Text(_) => {
                return self
                    .rendered(id)
                    .map(|text| AxNode::named("StaticText", text))
                    .into_iter()
                    .collect();
            }
            NodeData::Element(element) => element,
            _ => return Vec::new(),
        };
        let name = element.name.as_str();
        if NOT_RENDERED.contains(&name) {
            return Vec::new();
        }

        let is_list = matches!(name, "ul" | "ol");
        let child_depth = list_depth + i64::from(is_list);
        let mut children: Vec<AxNode> = self
            .document
            .node(id)
            .children
            .iter()
            .flat_map(|child| self.node(*child, child_depth))
            .collect();

        // HTML-AAM §4 element role mappings, in Chromium's vocabulary.
        let mut node = match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let mut heading = AxNode::named("heading", self.name_from_content(id));
                heading.properties.push((
                    "level",
                    AxProperty::Number(i64::from(name.as_bytes()[1] - b'0')),
                ));
                heading
            }
            "p" => AxNode::new("paragraph"),
            "a" if element.attribute("href").is_some() => {
                AxNode::named("link", self.name_from_content(id))
            }
            "button" => AxNode::named("button", self.name_from_content(id)),
            "strong" => AxNode::new("strong"),
            "ul" | "ol" => AxNode::new("list"),
            "li" => {
                let mut item = AxNode::new("listitem");
                item.properties
                    .push(("level", AxProperty::Number(list_depth.max(1))));
                if let Some(marker) = self.list_marker(id, list_depth) {
                    children.insert(0, AxNode::named("ListMarker", marker));
                }
                item
            }
            "br" => AxNode::named("LineBreak", "\n"),
            _ => AxNode::new("generic"),
        };
        node.children = children;
        vec![node]
    }

    /// The marker text of a list item (CSS Lists §3: `disc`, `circle`, `square`, `decimal`).
    fn list_marker(&self, item: NodeId, list_depth: i64) -> Option<String> {
        let list = self.document.node(item).parent?;
        match self.document.element(list)?.name.as_str() {
            "ul" => Some(
                match list_depth {
                    ..=1 => "• ",
                    2 => "◦ ",
                    _ => "▪ ",
                }
                .to_owned(),
            ),
            "ol" => {
                let siblings = &self.document.node(list).children;
                let position = siblings
                    .iter()
                    .filter(|sibling| self.document.is_element(**sibling, "li"))
                    .position(|sibling| *sibling == item)?;
                Some(format!("{}. ", position + 1))
            }
            _ => None,
        }
    }

    /// AccName §4.3.2 step 2F (name from content), for text descendants only.
    fn name_from_content(&self, id: NodeId) -> String {
        let name: String = self
            .document
            .descendants(id)
            .into_iter()
            .filter_map(|node| self.rendered(node))
            .collect();
        name.trim().to_owned()
    }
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

/// CSS Text §4.1.1, phase I for `white-space: normal`: runs of white space become one space.
fn collapse(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for c in text.chars() {
        let space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
        if !space {
            output.push(c);
        } else if !output.ends_with(' ') {
            output.push(' ');
        }
    }
    output
}

/// Collapses white space across the text nodes under `root` (CSS Text §4.1.1-2):
/// a space is dropped after another space and at the start and end of a line.
/// Lines are approximated as the runs of text between [`BREAKS_TEXT`] elements.
/// Text nodes that end up empty are omitted.
fn rendered_text(document: &Document, root: NodeId) -> Vec<(NodeId, String)> {
    fn end_line(output: &mut Vec<(NodeId, String)>, line_start: &mut usize) {
        // Trailing spaces hang at the end of the line and are removed.
        while output.len() > *line_start {
            let last = output.len() - 1;
            if output[last].1.ends_with(' ') {
                output[last].1.pop();
            }
            if !output[last].1.is_empty() {
                break;
            }
            output.pop();
        }
        *line_start = output.len();
    }

    fn visit(
        document: &Document,
        id: NodeId,
        output: &mut Vec<(NodeId, String)>,
        line_start: &mut usize,
    ) {
        match &document.node(id).data {
            NodeData::Text(text) => {
                let mut text = collapse(text);
                let after_space = output[*line_start..]
                    .last()
                    .is_none_or(|(_, previous)| previous.ends_with(' '));
                if after_space && text.starts_with(' ') {
                    text.remove(0);
                }
                if !text.is_empty() {
                    output.push((id, text));
                }
            }
            NodeData::Element(element) => {
                let name = element.name.as_str();
                if NOT_RENDERED.contains(&name) {
                    return;
                }
                let breaks = BREAKS_TEXT.contains(&name) || name == "br";
                if breaks {
                    end_line(output, line_start);
                }
                for child in &document.node(id).children {
                    visit(document, *child, output, line_start);
                }
                if breaks {
                    end_line(output, line_start);
                }
            }
            _ => {}
        }
    }

    let mut output = Vec::new();
    let mut line_start = 0;
    visit(document, root, &mut output, &mut line_start);
    end_line(&mut output, &mut line_start);
    output
}
