//! Inline SVG in the accessibility tree (SVG-AAM, as Chromium implements it).

use super::{AxNode, Builder, Context, name, roles, text, text_content};
use crate::dom::{Element, Namespace, NodeData, NodeId};

impl Builder<'_> {
    /// The accessibility nodes for an SVG element. An outermost `svg` is an
    /// image when nothing inside it is exposed, and a container otherwise.
    /// Inside it, text, links, the HTML content of `foreignObject`, and what
    /// has a role or a name are exposed.
    pub(super) fn svg(&self, id: NodeId, element: &Element, context: &Context) -> Vec<AxNode> {
        let in_svg = self
            .document
            .parent_element(id)
            .and_then(|parent| self.document.element(parent))
            .is_some_and(|parent| parent.namespace == Namespace::Svg);
        let explicit = roles::explicit(element);
        let exposed = |role: &'static str, children: Vec<AxNode>| {
            let mut node = AxNode::new(role);
            node.source = Some(id);
            node.name = self.svg_name(id, element, role);
            node.children = children;
            if self.focused == Some(id) {
                node.set("focused");
            }
            vec![node]
        };
        let named = || self.svg_name(id, element, "generic").is_some();
        match element.name.as_str() {
            "svg" if !in_svg => {
                // A decorative graphic is left out with all that is in it.
                let decorative = element.attribute("role").is_some_and(|role| {
                    matches!(role.trim().to_ascii_lowercase().as_str(), "presentation" | "none")
                });
                if decorative {
                    return Vec::new();
                }
                let children = self.svg_children(id, context);
                let role = match explicit {
                    Some(role) => role,
                    None if children.is_empty() => "image",
                    None => "SvgRoot",
                };
                exposed(role, children)
            }
            "foreignObject" => self.children(id, context),
            "text" | "tspan" | "textPath" => self.svg_text(id, context),
            "title" | "desc" | "style" | "script" | "metadata" => Vec::new(),
            "a" if element.attribute("href").is_some() => {
                exposed(explicit.unwrap_or("link"), self.svg_children(id, context))
            }
            // Containers are groups when they have a role or a name.
            "g" | "svg" => match explicit {
                Some(role) => exposed(role, self.svg_children(id, context)),
                None if named() => exposed("group", self.svg_children(id, context)),
                None => self.svg_children(id, context),
            },
            "use" => {
                let reference = element.attribute("href").or(element.attribute("xlink:href"));
                let target = reference
                    .and_then(|reference| reference.strip_prefix('#'))
                    .and_then(|target| self.document.element_by_id(target))
                    .filter(|target| !self.document.is_inclusive_ancestor(*target, id));
                match target.and_then(|target| Some((target, self.document.element(target)?))) {
                    Some((target, element)) if element.namespace == Namespace::Svg => {
                        self.svg(target, element, context)
                    }
                    _ => Vec::new(),
                }
            }
            "defs" | "symbol" => self.svg_children(id, context),
            // Shapes and images are exposed when they have a role or a name.
            "rect" | "circle" | "ellipse" | "line" | "path" | "polygon" | "polyline" | "image" => {
                match explicit {
                    Some(role) => exposed(role, Vec::new()),
                    None if named() && element.name == "image" => exposed("image", Vec::new()),
                    None if named() => exposed("graphics-symbol", Vec::new()),
                    None => Vec::new(),
                }
            }
            _ => self.svg_children(id, context),
        }
    }

    /// The name of an SVG element: what ARIA gives it, else its `title` child.
    fn svg_name(&self, id: NodeId, element: &Element, role: &str) -> Option<String> {
        name::compute(self, id, element, role).or_else(|| {
            let title = self.document.node(id).children.iter().find(|child| {
                self.document.element(**child).is_some_and(|child| child.name == "title")
            })?;
            let text = text::collapse(&text_content(self.document, *title)).trim().to_owned();
            (!text.is_empty()).then_some(text)
        })
    }

    /// The text of a `text` element and the spans in it: a node for each text node.
    fn svg_text(&self, id: NodeId, context: &Context) -> Vec<AxNode> {
        let mut nodes = Vec::new();
        for child in &self.document.node(id).children {
            match &self.document.node(*child).data {
                NodeData::Text(_) => {
                    nodes.extend(
                        self.text.get(*child).map(|text| AxNode::named("StaticText", text)),
                    );
                }
                NodeData::Element(element) if element.namespace == Namespace::Svg => {
                    nodes.extend(self.node(*child, context));
                }
                _ => {}
            }
        }
        nodes
    }

    /// The nodes for the element children of an SVG element: text outside of
    /// a `text` element is not rendered.
    pub(super) fn svg_children(&self, id: NodeId, context: &Context) -> Vec<AxNode> {
        self.document
            .node(id)
            .children
            .iter()
            .filter(|child| self.document.element(**child).is_some())
            .flat_map(|child| self.node(*child, context))
            .collect()
    }
}
