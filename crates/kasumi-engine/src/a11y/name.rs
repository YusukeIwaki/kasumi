//! Accessible name computation (AccName 1.2 §4.3), as Chromium implements it.

use super::text::collapse;
use super::{Builder, text_content};
use crate::css::PseudoElement;
use crate::dom::{Element, NodeData, NodeId};
use crate::style::{Display, Piece};

/// Roles whose name comes from their content when no author name is given (ARIA §5.2.8.5).
const NAME_FROM_CONTENT: &[&str] = &[
    "button",
    "link",
    "heading",
    "tab",
    "checkbox",
    "radio",
    "switch",
    "option",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "cell",
    "gridcell",
    "columnheader",
    "rowheader",
    "LayoutTableCell",
    "term",
    "DisclosureTriangle",
    "treeitem",
    "tooltip",
];

/// Elements a `label` can be associated with (HTML §4.10.2).
const LABELABLE: &[&str] =
    &["button", "input", "meter", "output", "progress", "select", "textarea"];

pub(super) fn is_labelable(element: &Element) -> bool {
    LABELABLE.contains(&element.name.as_str()) && element.attribute("type") != Some("hidden")
}

/// A name that comes from an attribute, as Chromium reports it: runs of white
/// space become one space, and the ends are not trimmed. A value of white
/// space alone becomes two spaces (one for each end).
fn from_attribute(value: &str) -> String {
    match collapse(value).as_str() {
        " " => "  ".to_owned(),
        collapsed => collapsed.to_owned(),
    }
}

fn non_empty(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

/// Whether the author named the element with `aria-label` or `aria-labelledby`.
pub(super) fn has_author_name(element: &Element) -> bool {
    element.attribute("aria-label").is_some_and(|label| !label.trim().is_empty())
        || element.attribute("aria-labelledby").is_some()
}

pub(super) fn compute(
    builder: &Builder,
    id: NodeId,
    element: &Element,
    role: &str,
) -> Option<String> {
    let document = builder.document;
    // Chromium names a video that cannot be played after that, whatever its label.
    if element.is_html("video") {
        return Some("Unable to play media.".into());
    }
    // 2B: aria-labelledby, which may reference hidden content.
    if let Some(ids) = element.attribute("aria-labelledby") {
        let parts: Vec<String> = ids
            .split_ascii_whitespace()
            .filter_map(|reference| document.element_by_id(reference))
            .map(|target| match builder.display(target) {
                Display::None => collapse(&text_content(document, target)).trim().to_owned(),
                _ => from_content(builder, target, None).trim().to_owned(),
            })
            .filter(|part| !part.is_empty())
            .collect();
        if !parts.is_empty() {
            return Some(parts.join(" "));
        }
    }
    // 2D: aria-label. Chromium collapses its white space but does not trim it.
    if let Some(label) = element.attribute("aria-label").filter(|label| !label.trim().is_empty()) {
        return Some(collapse(label));
    }
    // 2E: the host language's own labelling.
    let attribute = match element.name.as_str() {
        "img" => element.attribute("alt").map(from_attribute),
        "input" => match element.attribute("type").map(str::to_ascii_lowercase).as_deref() {
            Some(kind @ ("submit" | "reset" | "button")) => {
                let default = match kind {
                    "submit" => "Submit",
                    "reset" => "Reset",
                    _ => "",
                };
                Some(from_attribute(element.attribute("value").unwrap_or(default)))
            }
            Some("image") => element.attribute("alt").map(from_attribute),
            Some("file") => Some(match element.attribute("multiple") {
                Some(_) => "Choose Files".to_owned(),
                None => "Choose File".to_owned(),
            }),
            _ => None,
        },
        _ => None,
    };
    if let Some(name) = attribute.filter(|name| !name.is_empty()) {
        return Some(name);
    }
    let native = match element.name.as_str() {
        "fieldset" => {
            document.child_element(id, "legend").map(|legend| from_content(builder, legend, None))
        }
        "table" => document
            .child_element(id, "caption")
            .map(|caption| from_content(builder, caption, None)),
        _ => None,
    };
    // Chromium keeps the space between the text of a legend and a control
    // that ends it.
    let trimmed = |name: String| match element.name.as_str() {
        "fieldset" => name.trim_start().to_owned(),
        _ => name.trim().to_owned(),
    };
    if let Some(name) = native.map(trimmed).and_then(non_empty) {
        return Some(name);
    }
    if is_labelable(element) {
        let labels = labels_of(builder, id, element);
        if !labels.is_empty() {
            let texts: Vec<String> = labels
                .into_iter()
                .map(|label| collapse(&from_content(builder, label, Some(id))).trim().to_owned())
                .filter(|label| !label.is_empty())
                .collect();
            // Chromium stops at the labels even when they have no text: the
            // content, the title and the placeholder are not tried.
            return non_empty(texts.join(" "));
        }
    }
    // 2F: name from content. Not for an editing host: Chromium reports its
    // content as the value.
    if NAME_FROM_CONTENT.contains(&role)
        && !super::roles::is_editing_host(element)
        && let Some(name) = non_empty(from_content(builder, id, None))
    {
        return Some(name);
    }
    // 2I: the tooltip attribute, then the placeholder.
    let fallback = element.attribute("title").filter(|_| role != "generic").or_else(|| {
        element.attribute("placeholder").filter(|_| matches!(role, "textbox" | "searchbox"))
    });
    fallback.map(from_attribute).and_then(non_empty)
}

/// The `label` elements associated with a control: those whose `for` names it,
/// and an ancestor label that does not name another control.
fn labels_of(builder: &Builder, id: NodeId, element: &Element) -> Vec<NodeId> {
    let document = builder.document;
    let own_id = element.attribute("id");
    let mut labels: Vec<NodeId> = document
        .elements()
        .into_iter()
        .filter(|node| {
            document.element(*node).is_some_and(|label| {
                label.name == "label" && own_id.is_some() && label.attribute("for") == own_id
            })
        })
        .collect();
    let mut ancestor = document.parent_element(id);
    while let Some(node) = ancestor {
        if document
            .element(node)
            .is_some_and(|label| label.name == "label" && label.attribute("for").is_none())
            && !labels.contains(&node)
        {
            labels.push(node);
        }
        ancestor = document.parent_element(node);
    }
    labels
}

/// The text alternative of the content of `id`: rendered text, plus the names
/// of embedded images. Block-level boundaries read as a space. `skip` is left
/// out, so that a control does not name itself through its label.
/// What a control inside content that names something adds to the name
/// (AccName 2C), as Chromium has it: the text a text field shows, or the
/// value of a slider. `None` for what is not such a control.
fn embedded_value(builder: &Builder, id: NodeId, element: &Element) -> Option<String> {
    if element.name == "textarea" {
        let text = element.value.clone();
        return Some(text.unwrap_or_else(|| super::text_content(builder.document, id)));
    }
    if element.name != "input" {
        return None;
    }
    let value = element.current_value().unwrap_or("");
    match super::controls::input_type(element).as_str() {
        "range" => Some(super::controls::range_value(element).to_string()),
        "password" => Some("\u{2022}".repeat(value.chars().count())),
        "text" | "search" | "url" | "tel" | "email" | "number" => Some(match value {
            "" => element.attribute("placeholder").unwrap_or("").to_owned(),
            value => value.to_owned(),
        }),
        _ => None,
    }
}

pub(super) fn from_content(builder: &Builder, id: NodeId, skip: Option<NodeId>) -> String {
    struct Accumulator {
        text: String,
        pending_space: bool,
    }
    impl Accumulator {
        fn push(&mut self, piece: &str) {
            if self.pending_space
                && !self.text.is_empty()
                && !self.text.ends_with(' ')
                && !piece.starts_with(' ')
            {
                self.text.push(' ');
            }
            self.pending_space = false;
            self.text.push_str(piece);
        }
    }
    /// AccName 2F.ii: the content of `::before` and `::after` is part of the name.
    fn generated(builder: &Builder, id: NodeId, pseudo: PseudoElement, output: &mut Accumulator) {
        let Some(generated) = builder.styles.generated(id, pseudo) else {
            return;
        };
        let display = generated.style.display;
        let block = !display.is_inline_level() && display != Display::Contents;
        output.pending_space |= block;
        for (index, piece) in generated.pieces.iter().enumerate() {
            // Chromium leaves the text of counters out of names.
            if matches!(piece, Piece::Counter(_)) {
                continue;
            }
            match builder.text.generated(id, pseudo, index) {
                // See `text::Walker::generated`: white space alone is a space.
                Some(text) if text.trim().is_empty() => output.push(" "),
                Some(text) => output.push(text),
                None => {}
            }
        }
        output.pending_space |= block;
    }
    fn collect(builder: &Builder, id: NodeId, skip: Option<NodeId>, output: &mut Accumulator) {
        generated(builder, id, PseudoElement::Before, output);
        collect_children(builder, id, skip, output);
        generated(builder, id, PseudoElement::After, output);
    }
    fn collect_children(
        builder: &Builder,
        id: NodeId,
        skip: Option<NodeId>,
        output: &mut Accumulator,
    ) {
        for child in &builder.document.node(id).children {
            let element = match &builder.document.node(*child).data {
                NodeData::Text(_) => {
                    if let Some(text) = builder.text.get(*child) {
                        output.push(text);
                    }
                    continue;
                }
                NodeData::Element(element) => element,
                _ => continue,
            };
            let display = builder.box_display(*child);
            if Some(*child) == skip
                || display == Display::None
                || element.attribute("inert").is_some()
                || element.attribute("aria-hidden") == Some("true")
            {
                continue;
            }
            let block = !display.is_inline_level() && display != Display::Contents;
            output.pending_space |= block || element.name == "br";
            if element.name == "select" {
                // AccName 2C: an embedded combobox stands for its chosen option.
                let chosen = super::roles::select(builder, *child, element).value;
                output.push(chosen.as_deref().unwrap_or(""));
            } else if let Some(label) =
                element.attribute("aria-label").filter(|label| !label.trim().is_empty())
            {
                output.push(label);
            } else if let Some(value) = embedded_value(builder, *child, element) {
                // AccName 2C: an embedded control stands for its value.
                output.push(&value);
            } else if element.name == "img" {
                output.push(&from_attribute(element.attribute("alt").unwrap_or("")));
            } else if !is_labelable(element) || element.name == "button" {
                collect(builder, *child, skip, output);
            }
            output.pending_space |= block;
        }
    }
    let mut output = Accumulator { text: String::new(), pending_space: false };
    collect(builder, id, skip, &mut output);
    output.text
}
