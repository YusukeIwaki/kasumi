//! The snapshot of a page for an agent: the accessibility tree with what
//! says nothing taken out, and a ref on each element that can be acted on.
//!
//! The form is Playwright's (`ariaSnapshot` in its mode for AI), and so are
//! the rules: its output for a page in Chromium is the golden. Unlike the
//! tree of `a11y`, which is Chromium's own, this one is made by walking the
//! DOM: Playwright counts every element, and numbers the refs in that order.

mod aria;
mod distill;
mod name;
mod yaml;

use std::collections::{HashMap, HashSet};

use aria::{Page, input_type, is_space};

use crate::css::PseudoElement;
use crate::dom::{Document, Element, NodeData, NodeId};
use crate::layout;
use crate::style::Styles;

/// The snapshot of a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    children: Vec<Child>,
}

impl Snapshot {
    /// The snapshot as Playwright writes it: a YAML list, one line a node.
    pub fn to_yaml(&self) -> String {
        yaml::render(&self.children)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Child {
    Text(String),
    Node(Node),
}

/// A state that can be mixed, like that of a checkbox.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tristate {
    False,
    True,
    Mixed,
}

impl Tristate {
    fn of(state: Option<Option<bool>>) -> Tristate {
        match state {
            Some(Some(true)) => Tristate::True,
            Some(None) => Tristate::Mixed,
            _ => Tristate::False,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Node {
    role: &'static str,
    name: String,
    /// What an agent names the element by. Only an element that can be
    /// pointed at has one.
    reference: Option<String>,
    children: Vec<Child>,
    checked: Tristate,
    pressed: Tristate,
    disabled: bool,
    expanded: bool,
    selected: bool,
    /// The element has the focus.
    active: bool,
    /// `true`, `grammar` or `spelling`.
    invalid: Option<String>,
    level: u32,
    /// The element is hidden from assistive technology, but can be seen.
    aria_hidden: bool,
    url: Option<String>,
    placeholder: Option<String>,
    /// The cursor over the element is a pointer.
    pointer: bool,
    /// The refs of the elements in it that its name was taken from.
    named_by: Vec<String>,
}

impl Node {
    fn new(role: &'static str) -> Node {
        Node {
            role,
            name: String::new(),
            reference: None,
            children: Vec::new(),
            checked: Tristate::False,
            pressed: Tristate::False,
            disabled: false,
            expanded: false,
            selected: false,
            active: false,
            invalid: None,
            level: 0,
            aria_hidden: false,
            url: None,
            placeholder: None,
            pointer: false,
            named_by: Vec::new(),
        }
    }

    /// Whether the node has something that is written on a line of its own.
    fn has_properties(&self) -> bool {
        self.url.is_some() || self.placeholder.is_some() || self.aria_hidden
    }
}

/// The refs a document has given out. An element keeps its ref from one
/// snapshot to the next for as long as its role and name stay the same.
#[derive(Default)]
pub(crate) struct Refs {
    last: u32,
    given: HashMap<usize, (&'static str, String, u32)>,
}

/// Trims a text and makes one space of each run of white space.
fn normalize(text: &str) -> String {
    let mut normal = String::new();
    let visible = text.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{ad}'));
    for c in visible {
        match is_space(c) {
            true if normal.ends_with(' ') => {}
            true => normal.push(' '),
            false => normal.push(c),
        }
    }
    normal.trim_matches(' ').to_owned()
}

struct Builder<'a> {
    page: Page<'a>,
    /// The element that has the focus: the body, when nothing else has.
    active: Option<NodeId>,
    refs: &'a mut Refs,
    visited: HashSet<usize>,
    /// The ref of each element that has one in this snapshot.
    given: HashMap<usize, String>,
}

/// Takes the snapshot of a document. `rects` is its layout: only what has
/// a box to point at gets a ref.
pub(crate) fn take(
    document: &Document,
    styles: &Styles,
    rects: &[layout::Rect],
    focused: Option<NodeId>,
    refs: &mut Refs,
) -> Snapshot {
    let html = document.child_element(Document::ROOT, "html");
    let Some(body) = html.and_then(|html| document.child_element(html, "body")) else {
        return Snapshot { children: Vec::new() };
    };
    let mut builder = Builder {
        page: Page::new(document, styles, rects),
        active: focused.or(Some(body)),
        refs,
        visited: HashSet::new(),
        given: HashMap::new(),
    };
    let mut root = Node::new("fragment");
    builder.visit(&mut root, body, true);
    distill::run(&mut root);
    Snapshot { children: root.children }
}

impl Builder<'_> {
    /// Adds a DOM node and what is in it to `parent`.
    fn visit(&mut self, parent: &mut Node, id: NodeId, parent_visible: bool) {
        if !self.visited.insert(id.index()) {
            return;
        }
        let element = match &self.page.document.node(id).data {
            NodeData::Text(text) => {
                if parent_visible && parent.role != "textbox" && !text.is_empty() {
                    parent.children.push(Child::Text(text.clone()));
                }
                return;
            }
            NodeData::Element(element) => element,
            _ => return,
        };
        // What is hidden from assistive technology but can be seen is kept:
        // an agent sees the page as a sighted user does.
        let visible = !self.page.is_hidden(id) || self.page.box_of(id).0;
        let owned = self.page.id_refs(id, "aria-owns");
        let Some((mut node, sources)) = visible.then(|| self.node(id, element)).flatten() else {
            // Nothing stands for the element: what is in it is its parent's.
            self.fill(parent, id, element, &owned, visible);
            return;
        };
        node.aria_hidden =
            element.attribute("aria-hidden").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        if let Some(reference) = &node.reference {
            self.given.insert(id.index(), reference.clone());
        }
        self.fill(&mut node, id, element, &owned, visible);
        // The elements the name was taken from have their refs by now.
        if node.reference.is_some() {
            for source in sources {
                let reference = self.given.get(&source.index());
                if let Some(reference) = reference.filter(|r| Some(*r) != node.reference.as_ref())
                    && !node.named_by.contains(reference)
                {
                    node.named_by.push(reference.clone());
                }
            }
        }
        parent.children.push(Child::Node(node));
    }

    /// Adds what is in an element to `node`, which stands for the element
    /// or, if nothing does, for what it is in.
    fn fill(
        &mut self,
        node: &mut Node,
        id: NodeId,
        element: &Element,
        owned: &[NodeId],
        visible: bool,
    ) {
        // What is not inline stands apart from the text around it.
        let block = !self.page.is_inline(id) || element.name == "br";
        let space = |node: &mut Node| {
            if block {
                node.children.push(Child::Text(" ".into()));
            }
        };
        let generated = |builder: &Builder, node: &mut Node, pseudo: PseudoElement| {
            let text = name::generated(&builder.page, id, pseudo);
            if let Some(text) = text.filter(|text| !text.is_empty()) {
                node.children.push(Child::Text(text));
            }
        };
        space(node);
        generated(self, node, PseudoElement::Before);
        for child in &self.page.document.node(id).children {
            self.visit(node, *child, visible);
        }
        for child in owned {
            self.visit(node, *child, visible);
        }
        generated(self, node, PseudoElement::After);
        space(node);
        if node.role == "link"
            && let Some(url) = element.attribute("href")
        {
            // The content of a data URL says nothing and can be long.
            let cut = url.find(',').filter(|_| url.starts_with("data:"));
            node.url = Some(cut.map_or(url.to_owned(), |comma| format!("{}…", &url[..=comma])));
        }
        if node.role == "textbox"
            && let Some(placeholder) = element.attribute("placeholder")
            && placeholder != node.name
        {
            node.placeholder = Some(placeholder.to_owned());
        }
    }

    /// The node that stands for an element, if one does.
    /// With it, the elements its name was taken from.
    fn node(&mut self, id: NodeId, element: &Element) -> Option<(Node, Vec<NodeId>)> {
        let page = &self.page;
        let (box_visible, inline) = page.box_of(id);
        let frame = matches!(element.name.as_str(), "iframe" | "frame");
        let role = if frame { "iframe" } else { page.role(id).unwrap_or("generic") };
        if matches!(role, "presentation" | "none") {
            return None;
        }
        let mut node = Node::new(role);
        let mut sources = Vec::new();
        node.active = self.active == Some(id);
        node.pointer = page.style(id).is_some_and(|style| style.cursor_pointer);
        let receives = frame || page.style(id).is_none_or(|style| style.pointer_events);
        if !frame {
            // A span around a text is the text.
            let children = &page.document.node(id).children;
            let only_text = children.len() == 1
                && matches!(page.document.node(children[0]).data, NodeData::Text(_));
            if role == "generic" && inline && only_text {
                return None;
            }
            let name = name::of(page, id);
            node.name = normalize(&name.text);
            sources = name.elements;
            node.checked = Tristate::of(page.checked(id));
            node.pressed = Tristate::of(page.pressed(id));
            node.disabled = page.is_disabled(id);
            node.expanded = page.expanded(id);
            node.selected = page.selected(id);
            node.invalid = page.invalid(id).map(str::to_owned);
            node.level = page.level(id);
            let control = match element.name.as_str() {
                "textarea" => element.is_html("textarea"),
                "input" => {
                    element.is_html("input")
                        && !matches!(input_type(element), "checkbox" | "radio" | "file")
                }
                _ => false,
            };
            if control {
                node.children.push(Child::Text(name::value(page, id)));
            }
        }
        // Only what can be pointed at gets a ref.
        if box_visible && receives {
            let known = self.refs.given.get(&id.index());
            let number =
                match known.filter(|(role, name, _)| *role == node.role && *name == node.name) {
                    Some((_, _, number)) => *number,
                    None => {
                        self.refs.last += 1;
                        self.refs
                            .given
                            .insert(id.index(), (node.role, node.name.clone(), self.refs.last));
                        self.refs.last
                    }
                };
            node.reference = Some(format!("e{number}"));
        }
        Some((node, sources))
    }
}
