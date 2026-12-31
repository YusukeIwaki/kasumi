//! The accessible name of an element, as Playwright computes it (its
//! `getElementAccessibleName`, after AccName 1.2 and HTML-AAM), with the
//! elements whose content the name was taken from.

use std::collections::HashSet;

use super::aria::{Page, input_type, is_space};
use crate::css::PseudoElement;
use crate::dom::{NodeData, NodeId};
use crate::style::{Display, Piece};

/// A text and the elements it came from.
#[derive(Default)]
pub(super) struct Name {
    pub text: String,
    pub elements: Vec<NodeId>,
}

impl Name {
    fn of(text: &str, element: NodeId) -> Name {
        let elements = if text.is_empty() { Vec::new() } else { vec![element] };
        Name { text: text.to_owned(), elements }
    }

    fn join(parts: Vec<Name>, separator: &str) -> Name {
        let mut joined = Name::default();
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                joined.text.push_str(separator);
            }
            joined.text.push_str(&part.text);
            joined.elements.extend(part.elements);
        }
        joined
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// Followed from elsewhere: a label, `aria-labelledby`.
    Outside,
    /// The element that is being named.
    Itself,
    Descendant,
}

/// How the traversal got to an element. The flags that are set say, too,
/// whether what was followed is itself hidden.
#[derive(Clone, Copy)]
struct Path {
    labelled_by: Option<bool>,
    label: Option<bool>,
    native: Option<bool>,
    target: Target,
}

const PROHIBITED: &[&str] = &[
    "caption",
    "code",
    "definition",
    "deletion",
    "emphasis",
    "generic",
    "insertion",
    "mark",
    "paragraph",
    "presentation",
    "strong",
    "subscript",
    "suggestion",
    "superscript",
    "term",
    "time",
];

const FROM_CONTENT: &[&str] = &[
    "button",
    "cell",
    "checkbox",
    "columnheader",
    "gridcell",
    "heading",
    "link",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "row",
    "rowheader",
    "switch",
    "tab",
    "tooltip",
    "treeitem",
];

const FROM_CONTENT_INSIDE: &[&str] = &[
    "",
    "caption",
    "code",
    "contentinfo",
    "definition",
    "deletion",
    "emphasis",
    "insertion",
    "list",
    "listitem",
    "mark",
    "none",
    "paragraph",
    "presentation",
    "region",
    "row",
    "rowgroup",
    "section",
    "strong",
    "subscript",
    "superscript",
    "table",
    "term",
    "time",
];

/// Trims a text and makes one space of each run of white space, but keeps
/// the no-break spaces inside it.
fn flat(text: &str) -> String {
    let chunks = text.split('\u{a0}').map(|chunk| {
        let mut flat = String::new();
        let visible = chunk.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{ad}'));
        for c in visible {
            match is_space(c) {
                true if flat.ends_with(' ') => {}
                true => flat.push(' '),
                false => flat.push(c),
            }
        }
        flat
    });
    chunks.collect::<Vec<_>>().join("\u{a0}").trim_matches(is_space).to_owned()
}

fn is_blank(text: &str) -> bool {
    text.trim_matches(is_space).is_empty()
}

/// The name of an element and what it was made of.
pub(super) fn of(page: &Page, id: NodeId) -> Name {
    if PROHIBITED.contains(&page.role(id).unwrap_or("")) {
        return Name::default();
    }
    let path = Path { labelled_by: None, label: None, native: None, target: Target::Itself };
    let name = alternative(page, id, path, &mut HashSet::new());
    Name { text: flat(&name.text), elements: name.elements }
}

/// The text of the content of a pseudo-element, if it is only strings.
pub(super) fn generated(page: &Page, id: NodeId, pseudo: PseudoElement) -> Option<String> {
    let generated = page.styles.generated(id, pseudo)?;
    if !generated.plain || generated.style.display == Display::None || !generated.style.visible {
        return None;
    }
    let text: String = generated
        .pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    // A pseudo-element that is not inline stands apart from the text around it.
    Some(if generated.style.display == Display::Inline { text } else { format!(" {text} ") })
}

/// The labels of a form control, in tree order (HTML §4.10.4).
fn labels(page: &Page, id: NodeId) -> Vec<NodeId> {
    let labelable = |node: NodeId| match page.tag(node) {
        "button" | "meter" | "output" | "progress" | "select" | "textarea" => true,
        "input" => page.element(node).is_some_and(|input| input_type(input) != "hidden"),
        _ => false,
    };
    if !labelable(id) {
        return Vec::new();
    }
    let document = page.document;
    let labels = page.labels.iter().copied();
    labels
        .filter(|label| match page.attribute(*label, "for") {
            // The first element with the id is the one that is meant.
            Some(target) => {
                page.attribute(id, "id") == Some(target)
                    && document.element_by_id(target) == Some(id)
            }
            None => {
                let mut inside = document.descendants(*label).into_iter().skip(1);
                inside.find(|node| labelable(*node)) == Some(id)
            }
        })
        .collect()
}

fn from_labels(page: &Page, labels: Vec<NodeId>, seen: &mut HashSet<usize>) -> Name {
    let names = labels.into_iter().map(|label| {
        let path = Path {
            label: Some(page.is_hidden(label)),
            native: None,
            labelled_by: None,
            target: Target::Outside,
        };
        alternative(page, label, path, seen)
    });
    Name::join(names.filter(|name| !name.text.is_empty()).collect(), " ")
}

/// What a control shows as its value.
pub(super) fn value(page: &Page, id: NodeId) -> String {
    let Some(element) = page.element(id) else { return String::new() };
    match (page.tag(id), input_type(element)) {
        ("textarea", _) => element.value.clone().unwrap_or_else(|| page.text_content(id)),
        ("input", "range") => {
            let value = crate::a11y::range_value(element);
            if value.fract() == 0.0 { format!("{}", value as i64) } else { format!("{value}") }
        }
        ("input", "color") => {
            let color = element.current_value().and_then(crate::style::parse_color);
            let color = color.unwrap_or(crate::style::Color::BLACK);
            format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
        }
        // HTML §4.10.5.1: what is not valid for the type is no value.
        ("input", kind @ ("date" | "time" | "datetime-local" | "month" | "week")) => {
            crate::a11y::sanitized(kind, element).unwrap_or("").to_owned()
        }
        ("input", "number") => {
            let value = element.current_value().unwrap_or("");
            if value.trim().parse::<f64>().is_ok() { value.to_owned() } else { String::new() }
        }
        _ => element.current_value().unwrap_or("").to_owned(),
    }
}

/// The elements in `id`, and in what it owns, that pass `test`.
fn query(page: &Page, id: NodeId, test: &dyn Fn(NodeId) -> bool) -> Vec<NodeId> {
    let document = page.document;
    let inside = |root: NodeId| document.descendants(root).into_iter().skip(1);
    let mut found: Vec<NodeId> = inside(id).filter(|node| test(*node)).collect();
    for owned in page.id_refs(id, "aria-owns") {
        found.extend(std::iter::once(owned).chain(inside(owned)).filter(|node| test(*node)));
    }
    found
}

fn alternative(page: &Page, id: NodeId, path: Path, seen: &mut HashSet<usize>) -> Name {
    if seen.contains(&id.index()) {
        return Name::default();
    }
    let Some(element) = page.element(id) else { return Name::default() };
    let inside = Path {
        target: if path.target == Target::Itself { Target::Descendant } else { path.target },
        ..path
    };
    // What is hidden has no part in a name, unless it is what was pointed at.
    let through_hidden = [path.labelled_by, path.native, path.label].contains(&Some(true));
    let ignored = matches!(page.tag(id), "style" | "script" | "noscript" | "template");
    if ignored || (!through_hidden && page.is_hidden(id)) {
        seen.insert(id.index());
        return Name::default();
    }

    let has_labelled_by = element.attribute("aria-labelledby").is_some();
    let labelled_by = Some(page.id_refs(id, "aria-labelledby")).filter(|refs| !refs.is_empty());
    let labelled_by = labelled_by.filter(|_| has_labelled_by);
    if path.labelled_by.is_none() {
        let names = labelled_by.iter().flatten().map(|target| {
            let path = Path {
                labelled_by: Some(page.is_hidden(*target)),
                label: None,
                native: None,
                target: Target::Outside,
            };
            alternative(page, *target, path, seen)
        });
        let name = Name::join(names.collect(), " ");
        if !name.text.is_empty() {
            return name;
        }
    }

    let role = page.role(id).unwrap_or("");
    let tag = page.tag(id);
    let kind = input_type(element);
    let attribute = |name: &str| element.attribute(name).unwrap_or("");

    // A control inside what names something stands for its value.
    let embedded =
        path.label.is_some() || path.labelled_by.is_some() || path.target == Target::Descendant;
    let own_labelled_by = labelled_by.as_ref().is_some_and(|refs| refs.contains(&id));
    if embedded && !own_labelled_by {
        match role {
            "textbox" | "searchbox" => {
                seen.insert(id.index());
                return match tag {
                    "input" | "textarea" => Name::of(&value(page, id), id),
                    _ => Name::of(&page.text_content(id), id),
                };
            }
            "combobox" | "listbox" => {
                seen.insert(id.index());
                let selected = if tag == "select" {
                    let mut selected = page.document.selected_options(id);
                    if selected.is_empty() {
                        let mut options = page.document.descendants(id).into_iter();
                        selected.extend(options.find(|node| page.tag(*node) == "option"));
                    }
                    selected
                } else {
                    let listbox = match role {
                        "combobox" => query(page, id, &|node| page.role(node) == Some("listbox"))
                            .first()
                            .copied(),
                        _ => Some(id),
                    };
                    listbox.map_or(Vec::new(), |listbox| {
                        query(page, listbox, &|node| {
                            page.attribute(node, "aria-selected") == Some("true")
                                && page.role(node) == Some("option")
                        })
                    })
                };
                if selected.is_empty() && tag == "input" {
                    return Name::of(&value(page, id), id);
                }
                let names =
                    selected.into_iter().map(|option| alternative(page, option, inside, seen));
                return Name::join(names.collect(), " ");
            }
            "progressbar" | "scrollbar" | "slider" | "spinbutton" | "meter" => {
                seen.insert(id.index());
                let stated = ["aria-valuetext", "aria-valuenow", "value"];
                let stated = stated.iter().find_map(|name| element.attribute(name));
                return Name::of(stated.unwrap_or(""), id);
            }
            "menu" => {
                seen.insert(id.index());
                return Name::default();
            }
            _ => {}
        }
    }

    let label = attribute("aria-label");
    if !is_blank(label) {
        seen.insert(id.index());
        return Name::of(label, id);
    }

    if !matches!(role, "presentation" | "none") {
        let first_nonblank = |names: &[&str]| {
            names.iter().map(|name| attribute(name)).find(|text| !is_blank(text)).unwrap_or("")
        };
        let own_labels = |seen: &mut HashSet<usize>| {
            let labels = labels(page, id);
            (!labels.is_empty()).then(|| from_labels(page, labels, seen))
        };
        // The child that names its parent: a legend, a caption.
        let child = |name: &str, seen: &mut HashSet<usize>, by_reference: bool| {
            let child = page.child_elements(id).find(|child| page.tag(*child) == name)?;
            let hidden = Some(page.is_hidden(child));
            let path = match by_reference {
                true => Path { labelled_by: hidden, ..inside },
                false => Path { native: hidden, ..inside },
            };
            Some(alternative(page, child, path, seen))
        };
        match (tag, kind) {
            ("input", "button" | "submit" | "reset") => {
                seen.insert(id.index());
                let value = value(page, id);
                return match kind {
                    _ if !is_blank(&value) => Name::of(&value, id),
                    "submit" => Name::of("Submit", id),
                    "reset" => Name::of("Reset", id),
                    _ => Name::of(attribute("title"), id),
                };
            }
            ("input", "file" | "image") => {
                seen.insert(id.index());
                if path.labelled_by.is_none()
                    && let Some(name) = own_labels(seen)
                {
                    return name;
                }
                return match kind {
                    "file" => Name::of("Choose File", id),
                    _ => match first_nonblank(&["alt", "title"]) {
                        "" => Name::of("Submit", id),
                        text => Name::of(text, id),
                    },
                };
            }
            ("button", _) if labelled_by.is_none() => {
                seen.insert(id.index());
                if let Some(name) = own_labels(seen) {
                    return name;
                }
            }
            ("output", _) if labelled_by.is_none() => {
                seen.insert(id.index());
                return own_labels(seen).unwrap_or_else(|| Name::of(attribute("title"), id));
            }
            ("textarea" | "select" | "input" | "meter" | "progress", _)
                if labelled_by.is_none() =>
            {
                seen.insert(id.index());
                if let Some(name) = own_labels(seen) {
                    return name;
                }
                let with_placeholder = tag == "textarea"
                    || (tag == "input"
                        && matches!(
                            kind,
                            "text" | "password" | "number" | "search" | "tel" | "email" | "url"
                        ));
                let title = attribute("title");
                return match with_placeholder && title.is_empty() {
                    true => Name::of(attribute("placeholder"), id),
                    false => Name::of(title, id),
                };
            }
            ("fieldset" | "figure", _) if labelled_by.is_none() => {
                seen.insert(id.index());
                let naming = if tag == "fieldset" { "legend" } else { "figcaption" };
                return child(naming, seen, false)
                    .unwrap_or_else(|| Name::of(attribute("title"), id));
            }
            ("img" | "area", _) => {
                seen.insert(id.index());
                return match first_nonblank(&["alt"]) {
                    "" => Name::of(attribute("title"), id),
                    alt => Name::of(alt, id),
                };
            }
            ("table", _) => {
                seen.insert(id.index());
                if let Some(name) = child("caption", seen, false) {
                    return name;
                }
                let summary = attribute("summary");
                if !summary.is_empty() {
                    return Name::of(summary, id);
                }
            }
            _ => {}
        }
        let in_svg = element.namespace == crate::dom::Namespace::Svg;
        if in_svg {
            seen.insert(id.index());
            let title = page.child_elements(id).find(|child| {
                page.tag(*child) == "title"
                    && page.element(*child).is_some_and(|e| e.namespace == element.namespace)
            });
            if title.is_some()
                && let Some(name) = child("title", seen, true)
            {
                return name;
            }
            let title = attribute("xlink:title");
            if tag == "a" && !is_blank(title) {
                return Name::of(title, id);
            }
        }
    }

    let summary = tag == "summary" && !matches!(role, "presentation" | "none");
    let from_content = FROM_CONTENT.contains(&role)
        || (path.target == Target::Descendant && FROM_CONTENT_INSIDE.contains(&role))
        || summary
        || path.labelled_by.is_some()
        || path.label.is_some()
        || path.native.is_some();
    if from_content {
        seen.insert(id.index());
        let mut name = content(page, id, inside, seen);
        let empty = match path.target {
            Target::Itself => is_blank(&name.text),
            _ => name.text.is_empty(),
        };
        if !empty {
            name.elements.push(id);
            return name;
        }
    }

    seen.insert(id.index());
    if !matches!(role, "presentation" | "none") || matches!(tag, "iframe" | "frame") {
        let title = attribute("title");
        if !is_blank(title) {
            return Name::of(title, id);
        }
    }
    Name::default()
}

/// The text of what is in an element, each part by its own text alternative.
fn content(page: &Page, id: NodeId, path: Path, seen: &mut HashSet<usize>) -> Name {
    let mut name = Name::default();
    let mut visit = |name: &mut Name, node: NodeId| match &page.document.node(node).data {
        NodeData::Element(_) => {
            let part = alternative(page, node, path, seen);
            name.elements.extend(part.elements);
            // What is not inline stands apart from the text around it.
            if !page.is_inline(node) || page.tag(node) == "br" {
                name.text.push(' ');
                name.text.push_str(&part.text);
                name.text.push(' ');
            } else {
                name.text.push_str(&part.text);
            }
        }
        NodeData::Text(text) => name.text.push_str(text),
        _ => {}
    };
    name.text.push_str(&generated(page, id, PseudoElement::Before).unwrap_or_default());
    for child in &page.document.node(id).children {
        visit(&mut name, *child);
    }
    for owned in page.id_refs(id, "aria-owns") {
        visit(&mut name, owned);
    }
    name.text.push_str(&generated(page, id, PseudoElement::After).unwrap_or_default());
    name
}
