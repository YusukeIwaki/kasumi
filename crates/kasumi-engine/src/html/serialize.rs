//! Serializing HTML fragments (HTML Standard §13.3).

use crate::dom::{Document, Namespace, NodeData, NodeId};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Elements whose text children are serialized without escaping.
const RAW_TEXT: &[&str] =
    &["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext", "noscript"];

/// The serialization of the children of `node` (`innerHTML`).
pub(crate) fn inner(document: &Document, node: NodeId) -> String {
    let mut output = String::new();
    // A template serializes its template contents.
    for child in &document.node(document.content_or_self(node)).children {
        write(document, *child, &mut output);
    }
    output
}

/// The serialization of `node` itself (`outerHTML`).
pub(crate) fn outer(document: &Document, node: NodeId) -> String {
    let mut output = String::new();
    write(document, node, &mut output);
    output
}

fn write(document: &Document, node: NodeId, output: &mut String) {
    match &document.node(node).data {
        NodeData::Element(element) => {
            output.push('<');
            output.push_str(&element.name);
            for (name, value) in &element.attributes {
                output.push(' ');
                output.push_str(name);
                output.push_str("=\"");
                escape(value, true, output);
                output.push('"');
            }
            output.push('>');
            if element.namespace == Namespace::Html && VOID.contains(&element.name.as_str()) {
                return;
            }
            output.push_str(&inner(document, node));
            output.push_str("</");
            output.push_str(&element.name);
            output.push('>');
        }
        NodeData::Text(text) => {
            let raw = document
                .node(node)
                .parent
                .and_then(|parent| document.element(parent))
                .is_some_and(|parent| {
                    parent.namespace == Namespace::Html && RAW_TEXT.contains(&parent.name.as_str())
                });
            if raw { output.push_str(text) } else { escape(text, false, output) }
        }
        NodeData::Comment(text) => {
            output.push_str("<!--");
            output.push_str(text);
            output.push_str("-->");
        }
        NodeData::Doctype => output.push_str("<!DOCTYPE html>"),
        NodeData::Document | NodeData::Fragment => output.push_str(&inner(document, node)),
    }
}

/// §13.3 Escaping a string.
fn escape(text: &str, attribute: bool, output: &mut String) {
    for c in text.chars() {
        match c {
            '&' => output.push_str("&amp;"),
            '\u{a0}' => output.push_str("&nbsp;"),
            '"' if attribute => output.push_str("&quot;"),
            '<' if !attribute => output.push_str("&lt;"),
            '>' if !attribute => output.push_str("&gt;"),
            _ => output.push(c),
        }
    }
}
