//! Builds the accessibility tree of a document, as Chromium would expose it.
//!
//! Roles are Chromium's internal role names. The mapping follows HTML-AAM and
//! Core-AAM where they agree with Chromium, and Chromium where they differ.

mod controls;
pub(crate) use controls::{input_type, is_date_like, range_value, sanitized};
mod mathml;
mod name;
mod roles;
mod svg;
mod text;
pub(crate) use text::RenderedText;

use std::collections::HashMap;

use crate::css::PseudoElement;
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::style::{Display, Inner, ListStyle, Piece, Styles};

/// One node of the accessibility tree. Ignored nodes are not represented.
#[derive(Debug, Clone, PartialEq)]
pub struct AxNode {
    pub role: &'static str,
    pub name: Option<String>,
    pub value: Option<String>,
    pub properties: Vec<(&'static str, AxProperty)>,
    pub children: Vec<AxNode>,
    /// The element this node stands for. `None` for the root, for text and
    /// for nodes that are made up (list markers, the popup of a select).
    pub(crate) source: Option<NodeId>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxProperty {
    Bool(bool),
    Number(i64),
    Text(&'static str),
}

impl AxNode {
    fn new(role: &'static str) -> Self {
        AxNode {
            role,
            name: None,
            value: None,
            properties: Vec::new(),
            children: Vec::new(),
            source: None,
        }
    }

    /// Calls `visitor` with this node and its descendants, in tree order.
    pub(crate) fn visit(&self, visitor: &mut impl FnMut(&AxNode)) {
        visitor(self);
        for child in &self.children {
            child.visit(visitor);
        }
    }

    fn named(role: &'static str, name: impl Into<String>) -> Self {
        AxNode { name: Some(name.into()), ..AxNode::new(role) }
    }

    fn set(&mut self, property: &'static str) {
        self.properties.push((property, AxProperty::Bool(true)));
    }
}

/// `focused`: the element that has the focus, if one has. `modal`: the modal
/// dialog on top, if one is open.
pub(crate) fn build(
    document: &Document,
    styles: &Styles,
    focused: Option<NodeId>,
    modal: Option<NodeId>,
) -> AxNode {
    let html = document.child_element(Document::ROOT, "html");
    let title = html
        .and_then(|html| document.child_element(html, "head"))
        .and_then(|head| document.child_element(head, "title"))
        .map(|title| text::collapse(&text_content(document, title)).trim().to_owned());

    let mut root = AxNode::new("RootWebArea");
    root.name = title.filter(|title| !title.is_empty());
    // Chromium marks the document as focused, also while an element in it
    // has the focus. While an iframe has it, the focus is in the document
    // the iframe shows, and neither this document nor the iframe is marked.
    let in_frame =
        focused.and_then(|id| document.element(id)).is_some_and(|element| element.name == "iframe");
    let focused = focused.filter(|_| !in_frame);
    if !in_frame {
        root.set("focused");
    }

    if let Some(body) = html.and_then(|html| document.child_element(html, "body")) {
        let text = text::render(document, styles, body);
        let (owner, owned) = ownership(document);
        let builder = Builder { document, styles, text, focused, modal, owner, owned };
        let context = Context { inert: modal.is_some(), ..Context::default() };
        root.children = builder.node(body, &context);
    }
    root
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

#[derive(Clone, Copy, PartialEq, Default)]
enum Table {
    #[default]
    None,
    Data,
    /// A table used for layout: its parts are exposed without table semantics.
    Layout,
}

/// What a node inherits from its ancestors in the accessibility tree.
#[derive(Clone, Copy, Default)]
struct Context {
    /// The number of enclosing lists.
    list_depth: i64,
    table: Table,
    /// HTML §6.8: the inherited contenteditable mode, as exposed by CDP.
    editable: Option<&'static str>,
    /// Inside a disabled fieldset.
    disabled: bool,
    /// Whether the fieldset around is itself inside a disabled one: what
    /// holds for the controls in its first legend.
    disabled_outside: bool,
    /// Inside a label that only repeats the name of its checkbox or radio button.
    suppress_text: bool,
    /// In the fallback content of a canvas: it has no boxes, so white space
    /// is not left out for being next to one.
    fallback: bool,
    /// Where in a formula the node is, which decides what becomes of its text.
    math: mathml::Text,
    /// Outside the modal dialog: inert (HTML §6.3.1), so not in the tree.
    inert: bool,
}

struct Builder<'a> {
    document: &'a Document,
    styles: &'a Styles,
    text: text::RenderedText,
    focused: Option<NodeId>,
    /// The modal dialog on top: the only part of the document in the tree.
    modal: Option<NodeId>,
    /// `aria-owns`: the element that owns an element, by [`NodeId::index`].
    owner: HashMap<usize, NodeId>,
    /// `aria-owns`: what an element owns, in the order it lists them.
    owned: HashMap<usize, Vec<NodeId>>,
}

/// The valid `aria-owns` relations of the document (ARIA §6.6.24): an owned
/// element becomes the last child of its owner. An element has one owner,
/// and cannot own what contains it.
fn ownership(document: &Document) -> (HashMap<usize, NodeId>, HashMap<usize, Vec<NodeId>>) {
    let mut owner: HashMap<usize, NodeId> = HashMap::new();
    let mut owned: HashMap<usize, Vec<NodeId>> = HashMap::new();
    for node in document.elements() {
        let Some(element) = document.element(node) else { continue };
        let Some(ids) = element.attribute("aria-owns") else { continue };
        // Controls that make their own children own nothing.
        if matches!(element.name.as_str(), "input" | "textarea" | "select" | "img") {
            continue;
        }
        for target in ids.split_ascii_whitespace().filter_map(|id| document.element_by_id(id)) {
            // Does the target contain the owner, as the tree is after the
            // relations found so far?
            let mut ancestor = Some(node);
            let mut contains = false;
            while let Some(current) = ancestor {
                contains |= current == target;
                ancestor = owner
                    .get(&current.index())
                    .copied()
                    .or_else(|| document.parent_element(current));
            }
            if !contains && !owner.contains_key(&target.index()) {
                owner.insert(target.index(), node);
                owned.entry(node.index()).or_default().push(target);
            }
        }
    }
    (owner, owned)
}

impl Builder<'_> {
    pub(super) fn display(&self, id: NodeId) -> Display {
        self.styles.get(id).map_or(Display::None, |style| style.display)
    }

    /// The display of the element's box, after its parent has had its say:
    /// the children of a flex or grid container are blockified (CSS Display §2.7).
    pub(super) fn box_display(&self, id: NodeId) -> Display {
        let display = self.display(id);
        let mut parent = self.document.parent_element(id);
        while let Some(node) = parent.filter(|node| self.display(*node) == Display::Contents) {
            parent = self.document.parent_element(node);
        }
        // The container may itself be inline-level (inline-flex, inline-grid).
        let container = parent
            .and_then(|parent| self.styles.get(parent))
            .is_some_and(|style| matches!(style.inner, Inner::Flex | Inner::Grid));
        if container && display.is_inline_level() { Display::Block } else { display }
    }

    /// Whether the element is a block container whose content is all inline-level.
    pub(super) fn has_inline_children(&self, id: NodeId) -> bool {
        fn scan(builder: &Builder, id: NodeId, found: &mut bool) -> bool {
            for pseudo in [PseudoElement::Before, PseudoElement::After] {
                // A pseudo-element without content makes no difference here.
                let generated = builder.styles.generated(id, pseudo);
                match generated.filter(|g| !g.pieces.is_empty()).map(|g| g.style.display) {
                    None | Some(Display::None) => {}
                    Some(display) if display.is_inline_level() => *found = true,
                    Some(_) => return false,
                }
            }
            for child in &builder.document.node(id).children {
                match &builder.document.node(*child).data {
                    NodeData::Text(_) => *found |= builder.text.get(*child).is_some(),
                    NodeData::Element(_) => match builder.display(*child) {
                        Display::None => {}
                        Display::Contents => {
                            if !scan(builder, *child, found) {
                                return false;
                            }
                        }
                        display if display.is_inline_level() => *found = true,
                        _ => return false,
                    },
                    _ => {}
                }
            }
            true
        }
        let mut found = false;
        matches!(self.box_display(id), Display::Block | Display::ListItem | Display::InlineBlock)
            && scan(self, id, &mut found)
            && found
    }

    fn children(&self, id: NodeId, context: &Context) -> Vec<AxNode> {
        let mut nodes = self.generated(id, PseudoElement::Before, context);
        let own = self.document.node(id).children.iter();
        let own = own.filter(|child| !self.owner.contains_key(&child.index()));
        nodes.extend(own.flat_map(|child| self.node(*child, context)));
        nodes.extend(self.generated(id, PseudoElement::After, context));
        for owned in self.owned.get(&id.index()).into_iter().flatten() {
            // What is inside something that is not displayed has no box.
            let mut ancestor = self.document.parent_element(*owned);
            let mut displayed = true;
            while let Some(node) = ancestor {
                displayed &= self.display(node) != Display::None
                    && !self.document.element(node).is_some_and(|e| e.attribute("inert").is_some());
                ancestor = self.document.parent_element(node);
            }
            if displayed {
                nodes.extend(self.node(*owned, context));
            }
        }
        nodes
    }

    /// The nodes for the content of `::before` or `::after`: a text for each
    /// piece of text, and an image for each image.
    fn generated(&self, id: NodeId, pseudo: PseudoElement, context: &Context) -> Vec<AxNode> {
        let Some(generated) = self.styles.generated(id, pseudo) else {
            return Vec::new();
        };
        let style = &generated.style;
        if context.suppress_text || style.display == Display::None || !style.visible {
            return Vec::new();
        }
        let pieces = generated.pieces.iter().enumerate();
        pieces
            .filter_map(|(index, piece)| match piece {
                Piece::Text(_) | Piece::Counter(_) => {
                    let text = self.text.generated(id, pseudo, index)?;
                    Some(AxNode::named("StaticText", text))
                }
                Piece::Image => Some(AxNode::new("image")),
            })
            .collect()
    }

    /// The accessibility nodes for a DOM node and its subtree.
    fn node(&self, id: NodeId, context: &Context) -> Vec<AxNode> {
        let element = match &self.document.node(id).data {
            NodeData::Text(_) if context.suppress_text || context.inert => return Vec::new(),
            NodeData::Text(_) if context.math != mathml::Text::Outside => {
                return self.math_text(id, context);
            }
            NodeData::Text(_) => {
                let text = if context.fallback { self.text.get(id) } else { self.text.exposed(id) };
                let Some(text) = text else { return Vec::new() };
                let mut node = AxNode::named("StaticText", text);
                if let Some(mode) = context.editable {
                    node.properties.push(("editable", AxProperty::Text(mode)));
                }
                return vec![node];
            }
            NodeData::Element(element) => element,
            _ => return Vec::new(),
        };
        let Some(style) = self.styles.get(id) else {
            return Vec::new();
        };
        if style.display == Display::None
            || element.attribute("inert").is_some()
            || element.attribute("aria-hidden") == Some("true")
        {
            return Vec::new();
        }
        let mut context = *context;
        if context.inert {
            if self.modal == Some(id) {
                context.inert = false;
            } else if self.modal.is_some_and(|modal| self.document.is_inclusive_ancestor(id, modal))
            {
                // Chromium ignores what is inert: the dialog hangs from the root.
                let children = self.document.node(id).children.iter();
                return children.flat_map(|child| self.node(*child, &context)).collect();
            } else {
                return Vec::new();
            }
        }
        let context = &context;
        if !style.visible {
            // An invisible box is ignored, but its descendants may be visible again.
            return self.children(id, context);
        }

        match element.namespace {
            Namespace::Html => {}
            Namespace::Svg => return self.svg(id, element, context),
            Namespace::MathMl => return self.math(id, element, context),
        }

        let mut context = *context;
        if let Some(value) = element.attribute("contenteditable") {
            if value.is_empty() || value.eq_ignore_ascii_case("true") {
                context.editable = Some("richtext");
            } else if value.eq_ignore_ascii_case("plaintext-only") {
                context.editable = Some("plaintext");
            } else if value.eq_ignore_ascii_case("false") {
                context.editable = None;
            }
        }
        if element.name == "fieldset" {
            context.disabled_outside = context.disabled;
            context.disabled |= element.attribute("disabled").is_some();
        }
        // HTML §4.10.15.1: a fieldset does not disable what is in its first legend.
        let fieldset = self.document.node(id).parent;
        if element.name == "legend"
            && fieldset.is_some_and(|fieldset| {
                self.document.is_element(fieldset, "fieldset")
                    && self.document.child_element(fieldset, "legend") == Some(id)
            })
        {
            context.disabled = context.disabled_outside;
        }
        context.fallback |= element.name == "canvas";
        if element.name == "table" {
            context.table =
                if roles::is_data_table(self, id) { Table::Data } else { Table::Layout };
        }

        let native = roles::native(self, id, element, &context);
        let explicit = roles::explicit(element);
        let has_author_name = name::has_author_name(element);
        let role = match (explicit, native.role) {
            // A region without a name is not a landmark (ARIA §5.3.4).
            (Some("region"), _) if !has_author_name => Some("generic"),
            (Some(role), _) => Some(role),
            (None, role) => role,
        };
        let Some(role) = role else {
            // Transparent: the element contributes only its children.
            return self.children(id, &context);
        };

        if role == "list" {
            context.list_depth += 1;
        }
        if element.name == "label" && roles::labels_checkable(self.document, id) {
            context.suppress_text = true;
            return self.children(id, &context);
        }

        let mut node = AxNode::new(role);
        node.source = Some(id);
        node.value = native.value;
        node.children = match native.children {
            Some(mut children) => {
                // The value of a text control is shown transformed.
                if matches!(element.name.as_str(), "input" | "textarea") {
                    for child in children.iter_mut().filter(|child| child.role == "StaticText") {
                        let value = child.name.take().unwrap_or_default();
                        child.name = Some(text::transform(&value, style.text_transform, None));
                    }
                }
                children
            }
            None => self.children(id, &context),
        };
        if let Some(marker) = self.list_marker(id, style.list_style) {
            // Only a list item owns a marker; elsewhere it is just text.
            let marker_role = if role == "listitem" { "ListMarker" } else { "StaticText" };
            node.children.insert(0, AxNode::named(marker_role, marker));
        }
        if role == "LineBreak" {
            node.name = Some("\n".into());
        } else {
            node.name = name::compute(self, id, element, role);
        }
        if explicit.is_some() && node.value.is_none() {
            node.value = roles::aria_value(self, id, element, role);
        }
        // Chromium gives an editing host its text as the value, whatever its role.
        if node.value.is_none() && roles::is_editing_host(element) {
            let text = name::from_content(self, id, None).trim().to_owned();
            node.value = (!text.is_empty()).then_some(text);
        }
        roles::properties(self, id, element, role, &context, &mut node);
        if self.focused == Some(id) {
            node.set("focused");
        }
        if self.modal == Some(id) {
            node.set("modal");
        }
        vec![node]
    }

    /// The marker text of a `display: list-item` box (CSS Lists §3), if it has one.
    fn list_marker(&self, item: NodeId, list_style: ListStyle) -> Option<String> {
        if self.box_display(item) != Display::ListItem {
            return None;
        }
        // `::marker { content: ... }` replaces the marker (CSS Lists §3.1).
        if let Some(marker) = self.styles.generated(item, PseudoElement::Marker) {
            let text = marker.pieces.iter().filter_map(|piece| match piece {
                Piece::Text(text) | Piece::Counter(text) => Some(text.as_str()),
                Piece::Image => None,
            });
            return Some(text.collect());
        }
        let symbol = |symbol: &str| Some(format!("{symbol} "));
        let ordinal = || roles::list_ordinal(self, item);
        match list_style {
            ListStyle::None => None,
            ListStyle::Disc => symbol("•"),
            ListStyle::Circle => symbol("◦"),
            ListStyle::Square => symbol("■"),
            ListStyle::Decimal => Some(format!("{}. ", ordinal())),
            ListStyle::LowerAlpha => Some(format!("{}. ", roles::alphabetic(ordinal()))),
            ListStyle::UpperAlpha => {
                Some(format!("{}. ", roles::alphabetic(ordinal()).to_uppercase()))
            }
            ListStyle::LowerRoman => Some(format!("{}. ", roles::roman(ordinal()).to_lowercase())),
            ListStyle::UpperRoman => Some(format!("{}. ", roles::roman(ordinal()))),
        }
    }
}

/// The attribute as a number, formatted the way Chromium reports values:
/// through a 32-bit float.
fn format_number(text: &str) -> Option<String> {
    let number: f32 = text.trim().parse().ok()?;
    let number = f64::from(number);
    Some(if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    })
}

fn attribute_is(element: &Element, name: &str, value: &str) -> bool {
    element.attribute(name).is_some_and(|actual| actual.eq_ignore_ascii_case(value))
}
