//! Builds the accessibility tree of a document, as Chromium would expose it.
//!
//! Roles are Chromium's internal role names. The mapping follows HTML-AAM and
//! Core-AAM where they agree with Chromium, and Chromium where they differ.

mod mathml;
mod name;
mod roles;
mod text;

use crate::css::PseudoElement;
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::style::{Display, ListStyle, Piece, Styles};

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

/// `focused`: the element that has the focus, if one has.
pub(crate) fn build(document: &Document, styles: &Styles, focused: Option<NodeId>) -> AxNode {
    let html = document.child_element(Document::ROOT, "html");
    let title = html
        .and_then(|html| document.child_element(html, "head"))
        .and_then(|head| document.child_element(head, "title"))
        .map(|title| text::collapse(&text_content(document, title)).trim().to_owned());

    let mut root = AxNode::new("RootWebArea");
    root.name = title.filter(|title| !title.is_empty());
    // Chromium marks the document as focused, also while an element in it has the focus.
    root.set("focused");

    if let Some(body) = html.and_then(|html| document.child_element(html, "body")) {
        let text = text::render(document, styles, body);
        let builder = Builder { document, styles, text, focused };
        root.children = builder.node(body, &Context::default());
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
    /// Inside a disabled fieldset.
    disabled: bool,
    /// Inside a label that only repeats the name of its checkbox or radio button.
    suppress_text: bool,
    /// Where in a formula the node is, which decides what becomes of its text.
    math: mathml::Text,
}

struct Builder<'a> {
    document: &'a Document,
    styles: &'a Styles,
    text: text::RenderedText,
    focused: Option<NodeId>,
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
        match parent.map(|parent| self.display(parent)) {
            Some(Display::Flex) if display.is_inline_level() => Display::Block,
            _ => display,
        }
    }

    /// Whether the element is a block container whose content is all inline-level.
    pub(super) fn has_inline_children(&self, id: NodeId) -> bool {
        fn scan(builder: &Builder, id: NodeId, found: &mut bool) -> bool {
            for pseudo in [PseudoElement::Before, PseudoElement::After] {
                match builder.styles.generated(id, pseudo).map(|generated| generated.style.display)
                {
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
        nodes.extend(self.document.node(id).children.iter().flat_map(|c| self.node(*c, context)));
        nodes.extend(self.generated(id, PseudoElement::After, context));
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
                Piece::Text(_) => {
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
            NodeData::Text(_) if context.suppress_text => return Vec::new(),
            NodeData::Text(_) if context.math != mathml::Text::Outside => {
                return self.math_text(id, context);
            }
            NodeData::Text(_) => {
                return self
                    .text
                    .exposed(id)
                    .map(|text| AxNode::named("StaticText", text))
                    .into_iter()
                    .collect();
            }
            NodeData::Element(element) => element,
            _ => return Vec::new(),
        };
        let Some(style) = self.styles.get(id) else {
            return Vec::new();
        };
        if style.display == Display::None || element.attribute("aria-hidden") == Some("true") {
            return Vec::new();
        }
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
        context.disabled |= element.name == "fieldset" && element.attribute("disabled").is_some();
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
        roles::properties(self, id, element, role, &context, &mut node);
        if self.focused == Some(id) {
            node.set("focused");
        }
        vec![node]
    }

    /// The accessibility nodes for an SVG element. An outermost `svg` is an
    /// image when nothing inside it is exposed, and a container otherwise.
    /// Inside it, only text and the HTML content of `foreignObject` are exposed.
    fn svg(&self, id: NodeId, element: &Element, context: &Context) -> Vec<AxNode> {
        let in_svg = self
            .document
            .parent_element(id)
            .and_then(|parent| self.document.element(parent))
            .is_some_and(|parent| parent.namespace == Namespace::Svg);
        match element.name.as_str() {
            "svg" if !in_svg => {
                let children = self.svg_children(id, context);
                let role = match roles::explicit(element) {
                    Some(role) => role,
                    None if children.is_empty() => "image",
                    None => "SvgRoot",
                };
                let mut node = AxNode::new(role);
                node.source = Some(id);
                node.children = children;
                node.name = name::compute(self, id, element, role);
                vec![node]
            }
            "foreignObject" => self.children(id, context),
            "text" => {
                let text = text::collapse(&text_content(self.document, id)).trim().to_owned();
                if text.is_empty() { Vec::new() } else { vec![AxNode::named("StaticText", text)] }
            }
            "title" | "desc" | "style" | "script" | "defs" | "metadata" => Vec::new(),
            _ => self.svg_children(id, context),
        }
    }

    /// The nodes for the element children of an SVG element: text outside of
    /// a `text` element is not rendered.
    fn svg_children(&self, id: NodeId, context: &Context) -> Vec<AxNode> {
        self.document
            .node(id)
            .children
            .iter()
            .filter(|child| self.document.element(**child).is_some())
            .flat_map(|child| self.node(*child, context))
            .collect()
    }

    /// The marker text of a `display: list-item` box (CSS Lists §3), if it has one.
    fn list_marker(&self, item: NodeId, list_style: ListStyle) -> Option<String> {
        if self.box_display(item) != Display::ListItem {
            return None;
        }
        // `::marker { content: ... }` replaces the marker (CSS Lists §3.1).
        if let Some(marker) = self.styles.generated(item, PseudoElement::Marker) {
            let text = marker.pieces.iter().filter_map(|piece| match piece {
                Piece::Text(text) => Some(text.as_str()),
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
