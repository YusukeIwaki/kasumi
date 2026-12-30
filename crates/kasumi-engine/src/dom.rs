//! The DOM tree of one document.
//!
//! Nodes live in an arena and are addressed by [`NodeId`], which stays valid for
//! the lifetime of the document. That is what JS wrappers will hold on to.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NodeId(usize);

impl NodeId {
    /// A dense index, for side tables keyed by node.
    pub fn index(self) -> usize {
        self.0
    }
}

pub(crate) enum NodeData {
    Document,
    Doctype,
    Element(Element),
    Text(String),
    Comment(#[expect(dead_code, reason = "read by the DOM bindings once they exist")] String),
}

#[derive(Clone)]
pub(crate) struct Element {
    /// Lowercase tag name.
    pub name: String,
    /// In source order; names are lowercase and unique.
    pub attributes: Vec<(String, String)>,
}

impl Element {
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }
}

pub(crate) struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

pub(crate) struct Document {
    nodes: Vec<Node>,
}

impl Document {
    pub const ROOT: NodeId = NodeId(0);

    pub fn new() -> Self {
        Document {
            nodes: vec![Node { parent: None, children: Vec::new(), data: NodeData::Document }],
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.node(id).data {
            NodeData::Element(element) => Some(element),
            _ => None,
        }
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        match &mut self.nodes[id.0].data {
            NodeData::Element(element) => Some(element),
            _ => None,
        }
    }

    /// Whether `id` is an element named `name`.
    pub fn is_element(&self, id: NodeId, name: &str) -> bool {
        self.element(id).is_some_and(|element| element.name == name)
    }

    pub fn append(&mut self, parent: NodeId, data: NodeData) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node { parent: Some(parent), children: Vec::new(), data });
        self.nodes[parent.0].children.push(id);
        id
    }

    /// Appends character data to `parent`, merging with a trailing text node.
    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        if let Some(last) = self.nodes[parent.0].children.last().copied()
            && let NodeData::Text(existing) = &mut self.nodes[last.0].data
        {
            existing.push_str(text);
            return;
        }
        self.append(parent, NodeData::Text(text.to_owned()));
    }

    /// Moves `node` to the end of `parent`'s children.
    pub fn reparent(&mut self, node: NodeId, parent: NodeId) {
        if let Some(old) = self.nodes[node.0].parent {
            self.nodes[old.0].children.retain(|child| *child != node);
        }
        self.nodes[node.0].parent = Some(parent);
        self.nodes[parent.0].children.push(node);
    }

    /// Moves every child of `from` to the end of `to`'s children.
    pub fn move_children(&mut self, from: NodeId, to: NodeId) {
        for child in std::mem::take(&mut self.nodes[from.0].children) {
            self.nodes[child.0].parent = Some(to);
            self.nodes[to.0].children.push(child);
        }
    }

    /// The first child of `parent` that is an element named `name`.
    pub fn child_element(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.node(parent).children.iter().copied().find(|child| self.is_element(*child, name))
    }

    pub fn parent_element(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent.filter(|parent| self.element(*parent).is_some())
    }

    /// The element children of the parent of `id`, in order. Empty for the root.
    pub fn element_siblings(&self, id: NodeId) -> Vec<NodeId> {
        let Some(parent) = self.node(id).parent else {
            return Vec::new();
        };
        self.node(parent)
            .children
            .iter()
            .copied()
            .filter(|child| self.element(*child).is_some())
            .collect()
    }

    /// Every element of the document, in tree order.
    pub fn elements(&self) -> Vec<NodeId> {
        self.descendants(Self::ROOT)
            .into_iter()
            .filter(|node| self.element(*node).is_some())
            .collect()
    }

    /// The first element with the given `id` attribute, in tree order.
    pub fn element_by_id(&self, id: &str) -> Option<NodeId> {
        self.elements()
            .into_iter()
            .find(|node| self.element(*node).and_then(|e| e.attribute("id")) == Some(id))
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Every node in the subtree of `id`, in tree order, including `id`.
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut result = Vec::new();
        let mut stack = vec![id];
        while let Some(node) = stack.pop() {
            result.push(node);
            stack.extend(self.node(node).children.iter().rev());
        }
        result
    }
}
