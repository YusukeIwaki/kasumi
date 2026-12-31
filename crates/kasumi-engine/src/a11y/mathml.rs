//! MathML in the accessibility tree: Chromium gives each element of a formula
//! a role of its own (MathML Core §3).

use super::{AxNode, Builder, Context, name, roles};
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};

/// What becomes of a text node, depending on where in a formula it is.
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Text {
    /// Not in a formula.
    #[default]
    Outside,
    /// Directly in an element that lays out its MathML children only
    /// (MathML Core §3.3): the text is not rendered.
    Layout,
    /// In a token element (MathML Core §3.2): the text is exposed without the
    /// white space around it.
    Token,
}

/// Chromium's role for a MathML element, and what its text is.
fn role(name: &str) -> Option<(&'static str, Text)> {
    Some(match name {
        "math" => ("MathMLMath", Text::Layout),
        "mi" => ("MathMLIdentifier", Text::Token),
        "mo" => ("MathMLOperator", Text::Token),
        "mn" => ("MathMLNumber", Text::Token),
        "mtext" => ("MathMLText", Text::Token),
        "ms" => ("MathMLStringLiteral", Text::Token),
        "mfrac" => ("MathMLFraction", Text::Layout),
        "mrow" | "mstyle" | "mpadded" | "merror" | "maction" | "semantics" | "annotation-xml" => {
            ("MathMLRow", Text::Layout)
        }
        "msub" => ("MathMLSub", Text::Layout),
        "msup" => ("MathMLSup", Text::Layout),
        "msubsup" => ("MathMLSubSup", Text::Layout),
        "msqrt" => ("MathMLSquareRoot", Text::Layout),
        "mroot" => ("MathMLRoot", Text::Layout),
        "munder" => ("MathMLUnder", Text::Layout),
        "mover" => ("MathMLOver", Text::Layout),
        "munderover" => ("MathMLUnderOver", Text::Layout),
        "mmultiscripts" => ("MathMLMultiscripts", Text::Layout),
        "mprescripts" => ("MathMLPrescriptDelimiter", Text::Layout),
        "none" => ("MathMLNoneScript", Text::Layout),
        "mtable" => ("MathMLTable", Text::Layout),
        "mtr" => ("MathMLTableRow", Text::Layout),
        "mtd" => ("MathMLTableCell", Text::Layout),
        _ => return None,
    })
}

impl Builder<'_> {
    /// The accessibility nodes for a MathML element. An element Chromium has
    /// no role for (`menclose`, `mfenced`, an unknown one) contributes its
    /// MathML children only.
    pub(super) fn math(&self, id: NodeId, element: &Element, context: &Context) -> Vec<AxNode> {
        // `mspace` is empty, and `mphantom` is invisible (MathML Core §A).
        if matches!(element.name.as_str(), "mspace" | "mphantom") {
            return Vec::new();
        }
        let native = role(&element.name);
        let mut context = *context;
        context.math = native.map_or(Text::Layout, |(_, text)| text);
        // Only the first child of these is rendered (MathML Core §A).
        let first_only = matches!(element.name.as_str(), "maction" | "semantics");
        let children: Vec<AxNode> = self
            .document
            .node(id)
            .children
            .iter()
            .filter(|child| context.math == Text::Token || self.is_math(**child))
            .take(if first_only { 1 } else { usize::MAX })
            .flat_map(|child| self.node(*child, &context))
            .collect();

        let explicit = roles::explicit(element);
        let Some(role) = explicit.or(native.map(|(role, _)| role)) else {
            return children;
        };
        let mut node = AxNode::new(role);
        node.source = Some(id);
        node.children = children;
        node.name = name::compute(self, id, element, role);
        if explicit.is_some() {
            roles::properties(self, id, element, role, &context, &mut node);
        }
        if self.focused == Some(id) {
            node.set("focused");
        }
        vec![node]
    }

    /// Outside of token elements, only MathML elements get a box: text and
    /// HTML elements are not rendered (MathML Core §3.1.3).
    fn is_math(&self, id: NodeId) -> bool {
        self.document.element(id).is_some_and(|element| element.namespace == Namespace::MathMl)
    }

    /// The node for a text node in a formula.
    pub(super) fn math_text(&self, id: NodeId, context: &Context) -> Vec<AxNode> {
        if context.math != Text::Token {
            return Vec::new();
        }
        let text = self.text.get(id).map(str::trim).filter(|text| !text.is_empty());
        text.map(|text| AxNode::named("StaticText", text)).into_iter().collect()
    }
}

/// The italic form of the text of an `mi`: `text-transform: math-auto`
/// (MathML Core §3.2.2, §C.1) applies to text that is a single character,
/// unless `mathvariant="normal"` turns it off.
pub(super) fn italic(document: &Document, parent: NodeId, text: &str) -> Option<char> {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let element = document.element(parent)?;
    if element.namespace != Namespace::MathMl
        || element.name != "mi"
        || element.attribute("mathvariant").is_some_and(|v| v.eq_ignore_ascii_case("normal"))
    {
        return None;
    }
    let only_child = document.node(parent).children.len() == 1
        && matches!(
            document.node(parent).children.first().map(|c| &document.node(*c).data),
            Some(NodeData::Text(_))
        );
    if !only_child {
        return None;
    }
    // MathML Core §C.1 "italic mappings".
    let offset = |base: char, to: u32| char::from_u32(to + (c as u32 - base as u32));
    match c {
        'h' => Some('\u{210E}'),
        'A'..='Z' => offset('A', 0x1D434),
        'a'..='z' => offset('a', 0x1D44E),
        '\u{131}' => Some('\u{1D6A4}'),
        '\u{237}' => Some('\u{1D6A5}'),
        '\u{391}'..='\u{3A1}' | '\u{3A3}'..='\u{3A9}' => offset('\u{391}', 0x1D6E2),
        '\u{3F4}' => Some('\u{1D6F3}'),
        '\u{2207}' => Some('\u{1D6FB}'),
        '\u{3B1}'..='\u{3C9}' => offset('\u{3B1}', 0x1D6FC),
        '\u{2202}' => Some('\u{1D715}'),
        '\u{3F5}' => Some('\u{1D716}'),
        '\u{3D1}' => Some('\u{1D717}'),
        '\u{3F0}' => Some('\u{1D718}'),
        '\u{3D5}' => Some('\u{1D719}'),
        '\u{3F1}' => Some('\u{1D71A}'),
        '\u{3D6}' => Some('\u{1D71B}'),
        _ => None,
    }
}
