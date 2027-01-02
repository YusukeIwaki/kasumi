//! The DOM tree of one document.
//!
//! Nodes live in an arena and are addressed by [`NodeId`], which stays valid for
//! the lifetime of the document. That is what JS wrappers will hold on to.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NodeId(usize);

impl NodeId {
    /// A dense index, for side tables keyed by node.
    pub fn index(self) -> usize {
        self.0
    }

    /// The inverse of [`NodeId::index`]. Check it with [`Document::contains`]
    /// before use when it comes from outside the engine.
    pub fn from_index(index: usize) -> NodeId {
        NodeId(index)
    }
}

pub(crate) enum NodeData {
    Document,
    /// A DocumentFragment: a parentless container whose children move on insertion.
    Fragment,
    Doctype,
    Element(Element),
    Text(String),
    Comment(String),
}

/// The namespace of an element (Infra §8).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Namespace {
    #[default]
    Html,
    Svg,
    MathMl,
}

impl Namespace {
    pub fn uri(self) -> &'static str {
        match self {
            Namespace::Html => "http://www.w3.org/1999/xhtml",
            Namespace::Svg => "http://www.w3.org/2000/svg",
            Namespace::MathMl => "http://www.w3.org/1998/Math/MathML",
        }
    }
}

pub(crate) const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";
pub(crate) const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
pub(crate) const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

#[derive(Clone)]
pub(crate) struct Element {
    /// The local name: lowercase for HTML elements, as the standards spell it
    /// for SVG ones (`foreignObject`).
    pub name: String,
    pub namespace: Namespace,
    /// The template contents of a `template` element (HTML §4.12.3): a
    /// fragment that holds what is written between its tags.
    pub content: Option<NodeId>,
    /// In source order, by qualified name. The parser makes the names
    /// lowercase and unique.
    pub attributes: Vec<(String, String)>,
    /// The namespaces of the attributes that have one (DOM §4.9.2), by
    /// qualified name: `xlink:href` in an SVG element, what a script set
    /// with `setAttributeNS`. Few elements have any, so this is a slice:
    /// smaller than a vector, and rebuilt on the rare change.
    pub attribute_namespaces: Box<[(String, String)]>,
    /// The value of a form control once a script or the user has changed it
    /// (HTML §4.10.5.4 "dirty value"). Until then the content defines it.
    pub value: Option<String>,
    /// The checkedness of a checkbox or radio button once changed, likewise.
    pub checked: Option<bool>,
}

impl Element {
    pub fn new(name: String, attributes: Vec<(String, String)>) -> Self {
        Element {
            name,
            namespace: Namespace::Html,
            content: None,
            attributes,
            attribute_namespaces: Box::default(),
            value: None,
            checked: None,
        }
    }

    /// Whether this is the HTML element named `name`.
    pub fn is_html(&self, name: &str) -> bool {
        self.namespace == Namespace::Html && self.name == name
    }

    /// The current value of an input: the changed value, else the `value` attribute.
    pub fn current_value(&self) -> Option<&str> {
        self.value.as_deref().or_else(|| self.attribute("value"))
    }

    /// The current checkedness: the changed state, else the `checked` attribute.
    pub fn is_checked(&self) -> bool {
        self.checked.unwrap_or_else(|| self.attribute("checked").is_some())
    }

    /// The selectedness of an option (HTML §4.10.10): the state a script
    /// or the user has given it, else the `selected` attribute.
    pub fn is_selected(&self) -> bool {
        self.checked.unwrap_or_else(|| self.attribute("selected").is_some())
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// The namespace of the attribute with this qualified name, if it has one.
    pub fn attribute_namespace(&self, name: &str) -> Option<&str> {
        let mut namespaces = self.attribute_namespaces.iter();
        namespaces.find(|(key, _)| key == name).map(|(_, namespace)| namespace.as_str())
    }

    /// The position of the attribute with this namespace and local name
    /// (DOM §4.9 "get an attribute by namespace and local name").
    pub fn attribute_index(&self, namespace: Option<&str>, local: &str) -> Option<usize> {
        self.attributes.iter().position(|(name, _)| match self.attribute_namespace(name) {
            None => namespace.is_none() && name == local,
            found => found == namespace && name.rsplit(':').next() == Some(local),
        })
    }

    /// Takes the attribute with this qualified name out.
    pub fn remove_attribute(&mut self, name: &str) {
        self.attributes.retain(|(key, _)| key != name);
        if self.attribute_namespace(name).is_some() {
            let mut namespaces = std::mem::take(&mut self.attribute_namespaces).into_vec();
            namespaces.retain(|(key, _)| key != name);
            self.attribute_namespaces = namespaces.into();
        }
    }

    /// Records that the attribute with this qualified name is in `namespace`.
    pub fn set_attribute_namespace(&mut self, name: &str, namespace: &str) {
        let mut namespaces = std::mem::take(&mut self.attribute_namespaces).into_vec();
        namespaces.push((name.to_owned(), namespace.to_owned()));
        self.attribute_namespaces = namespaces.into();
    }
}

pub(crate) struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

/// An insertion as it happened, before later siblings were parsed.
pub(crate) struct Insertion {
    pub parent: NodeId,
    pub child: NodeId,
    pub previous: Option<NodeId>,
    pub next: Option<NodeId>,
}

/// One change to the tree of a document, as the styles need to know of it:
/// enough to tell which elements may match other rules than before.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Change {
    /// The attributes or the state of this element (its value, its
    /// checkedness) may be different.
    Element(NodeId),
    /// The second node is now a child of the first.
    Inserted(NodeId, NodeId),
    /// The second node is no longer a child of the first.
    Removed(NodeId, NodeId),
    /// This node got its first child that is not a comment, or lost its
    /// last (`:empty`).
    Emptiness(NodeId),
    /// What this node shows by itself may be different: the data of a text,
    /// or an attribute or the state of an element that its box is made from
    /// ([`SHOWN_ATTRIBUTES`]). The styles do not depend on it; a layout does.
    Shown(NodeId),
}

/// The attributes of an element that a layout reads: the ones a box is made
/// from besides its style (the size of an image, the value of a control, the
/// span of a cell). A change to any other attribute reaches a layout through
/// the styles only. `layout.rs` reads attributes through `shown_attribute`,
/// which holds it to this list.
pub(crate) const SHOWN_ATTRIBUTES: [&str; 12] = [
    "type",
    "value",
    "placeholder",
    "width",
    "height",
    "size",
    "multiple",
    "min",
    "max",
    "checked",
    "colspan",
    "rowspan",
];

/// What has changed in a document since [`Document::take_changes`] was last
/// called.
pub(crate) struct Changes {
    /// The revision of the document when the record began.
    pub since: u64,
    /// In the order they were made. `None`: they were not recorded, because
    /// nobody has asked yet, there were too many, or something outside the
    /// tree changed ([`Document::invalidate_styles`]).
    pub list: Option<Vec<Change>>,
    /// Why there is no list, for the measuring builds.
    pub lost: &'static str,
}

/// How many changes a document records before it gives up. Whoever reads
/// them then starts afresh, which costs about as much as following so many.
const MOST_CHANGES: usize = 1024;

pub(crate) struct Document {
    /// Present only during a parser run with child-list observers.
    pub insertions: Option<Vec<Insertion>>,
    /// See [`Document::take_changes`]. Behind a cell: what is derived from
    /// the document takes them while it only reads the document.
    changes: RefCell<Changes>,
    pub custom_errors: HashMap<NodeId, String>,
    /// Patterns are evaluated by the realm with JavaScript regular expressions.
    pub pattern_mismatch: Box<[usize]>,
    nodes: Vec<Node>,
    /// Changes with every change to the document. What is derived from a
    /// document (its styles) is still valid as long as this is the same.
    revision: u64,
}

/// A number no document has had as its revision: a cache keyed by it cannot
/// take one document for another.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub const ROOT: NodeId = NodeId(0);

    pub fn new() -> Self {
        Document {
            custom_errors: HashMap::new(),
            pattern_mismatch: Box::default(),
            insertions: None,
            changes: RefCell::new(Changes { since: 0, list: None, lost: "unasked" }),
            nodes: vec![Node { parent: None, children: Vec::new(), data: NodeData::Document }],
            revision: next_revision(),
        }
    }

    /// The changes to the tree since this was last called, and starts a new
    /// record of them. A document records nothing until this is first
    /// called: a document that is being parsed has nobody to tell.
    pub fn take_changes(&self) -> Changes {
        let fresh = Changes { since: self.revision, list: Some(Vec::new()), lost: "" };
        self.changes.replace(fresh)
    }

    fn record(&mut self, change: Change) {
        let changes = self.changes.get_mut();
        let Some(list) = &mut changes.list else { return };
        // Scripts set several attributes of an element in a row, each of
        // which may be recorded as two changes.
        if list.iter().rev().take(2).any(|last| *last == change) {
            return;
        }
        if list.len() == MOST_CHANGES {
            changes.list = None;
            changes.lost = "many-changes";
        } else {
            list.push(change);
        }
    }

    /// Whether no child of `node` is anything but a comment: what `:empty` asks.
    fn is_hollow(&self, node: NodeId) -> bool {
        let children = &self.nodes[node.0].children;
        children.iter().all(|child| matches!(self.nodes[child.0].data, NodeData::Comment(_)))
    }

    /// Records that `child` has become a child of `parent`. To be called
    /// before it is put among the children.
    fn record_insertion(&mut self, parent: NodeId, child: NodeId) {
        if self.changes.get_mut().list.is_none() {
            return;
        }
        let comment = matches!(self.nodes[child.0].data, NodeData::Comment(_));
        if !comment && self.is_hollow(parent) {
            self.record(Change::Emptiness(parent));
        }
        self.record(Change::Inserted(parent, child));
    }

    /// Records that `child` is no longer a child of `parent`. To be called
    /// after it is taken from the children.
    fn record_removal(&mut self, parent: NodeId, child: NodeId) {
        if self.changes.get_mut().list.is_none() {
            return;
        }
        let comment = matches!(self.nodes[child.0].data, NodeData::Comment(_));
        if !comment && self.is_hollow(parent) {
            self.record(Change::Emptiness(parent));
        }
        self.record(Change::Removed(parent, child));
    }

    /// A number that changes whenever the document does, and that no other
    /// document has.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The style sheets of the document are no longer what they were, by
    /// other means than a change to the tree (CSSOM). Whoever computes the
    /// styles sees that in the sheets: the record of changes goes on.
    pub fn sheets_changed(&mut self) {
        self.revision = next_revision();
    }

    /// Something outside the tree that the styles depend on has changed
    /// (the validity of a control).
    pub fn invalidate_styles(&mut self) {
        self.revision = next_revision();
        let changes = self.changes.get_mut();
        if changes.list.take().is_some() {
            changes.lost = "outside-tree";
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

    /// The element, to change anything of it.
    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        self.revision = next_revision();
        self.record(Change::Element(id));
        self.record(Change::Shown(id));
        match &mut self.nodes[id.0].data {
            NodeData::Element(element) => Some(element),
            _ => None,
        }
    }

    /// The element, to change its attribute with this qualified name and
    /// nothing else of it.
    pub fn attribute_mut(&mut self, id: NodeId, name: &str) -> Option<&mut Element> {
        self.revision = next_revision();
        self.record(Change::Element(id));
        if SHOWN_ATTRIBUTES.contains(&name) {
            self.record(Change::Shown(id));
        }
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
        self.revision = next_revision();
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node { parent: Some(parent), children: Vec::new(), data });
        self.record_insertion(parent, id);
        if let Some(records) = &mut self.insertions {
            records.push(Insertion {
                parent,
                child: id,
                previous: self.nodes[parent.0].children.last().copied(),
                next: None,
            });
        }
        self.nodes[parent.0].children.push(id);
        id
    }

    /// Appends character data to `parent`, merging with a trailing text node.
    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        self.revision = next_revision();
        if let Some(last) = self.nodes[parent.0].children.last().copied()
            && let NodeData::Text(existing) = &mut self.nodes[last.0].data
        {
            existing.push_str(text);
            self.record(Change::Shown(last));
            return;
        }
        self.append(parent, NodeData::Text(text.to_owned()));
    }

    /// Inserts a new node into `parent` before `reference`, or at the end.
    pub fn insert_new(
        &mut self,
        parent: NodeId,
        reference: Option<NodeId>,
        data: NodeData,
    ) -> NodeId {
        self.revision = next_revision();
        let node = self.create(data);
        self.insert_before(parent, node, reference);
        node
    }

    /// Inserts character data into `parent` before `reference`, or at the end,
    /// merging with a text node that comes right before.
    pub fn insert_text(&mut self, parent: NodeId, reference: Option<NodeId>, text: &str) {
        self.revision = next_revision();
        let Some(reference) = reference else {
            return self.append_text(parent, text);
        };
        let siblings = &self.nodes[parent.0].children;
        let previous = siblings
            .iter()
            .position(|child| *child == reference)
            .and_then(|index| index.checked_sub(1))
            .map(|index| siblings[index]);
        if let Some(previous) = previous
            && let NodeData::Text(existing) = &mut self.nodes[previous.0].data
        {
            existing.push_str(text);
            self.record(Change::Shown(previous));
            return;
        }
        self.insert_new(parent, Some(reference), NodeData::Text(text.to_owned()));
    }

    /// Where the children of `node` are written to and read from by the
    /// parser and the serializer: the template contents for a template.
    pub fn content_or_self(&self, node: NodeId) -> NodeId {
        self.element(node).and_then(|element| element.content).unwrap_or(node)
    }

    pub fn contains(&self, id: NodeId) -> bool {
        id.0 < self.nodes.len()
    }

    /// Creates a node that is not in the tree yet.
    pub fn create(&mut self, data: NodeData) -> NodeId {
        self.revision = next_revision();
        self.nodes.push(Node { parent: None, children: Vec::new(), data });
        NodeId(self.nodes.len() - 1)
    }

    /// Removes `node` from its parent. The node and its subtree stay alive.
    pub fn detach(&mut self, node: NodeId) {
        self.revision = next_revision();
        if let Some(parent) = self.nodes[node.0].parent.take() {
            self.nodes[parent.0].children.retain(|child| *child != node);
            self.record_removal(parent, node);
        }
    }

    /// Inserts `node` into `parent` before `reference`, or at the end. A
    /// fragment contributes its children instead of itself (DOM §4.2.3).
    pub fn insert_before(&mut self, parent: NodeId, node: NodeId, reference: Option<NodeId>) {
        self.revision = next_revision();
        let moved = match self.nodes[node.0].data {
            NodeData::Fragment => std::mem::take(&mut self.nodes[node.0].children),
            _ => {
                self.detach(node);
                vec![node]
            }
        };
        let siblings = &self.nodes[parent.0].children;
        let index = reference
            .and_then(|r| siblings.iter().position(|child| *child == r))
            .unwrap_or(siblings.len());
        for (offset, child) in moved.into_iter().enumerate() {
            self.nodes[child.0].parent = Some(parent);
            self.record_insertion(parent, child);
            if let Some(records) = &mut self.insertions {
                let siblings = &self.nodes[parent.0].children;
                let at = index + offset;
                records.push(Insertion {
                    parent,
                    child,
                    previous: siblings[..at].last().copied(),
                    next: siblings.get(at).copied(),
                });
            }
            self.nodes[parent.0].children.insert(index + offset, child);
        }
    }

    /// Whether `ancestor` is `node` or one of its ancestors.
    pub fn is_inclusive_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.nodes[id.0].parent;
        }
        false
    }

    /// Replaces the data of a text or a comment node. Nothing that styles
    /// look at depends on it.
    pub fn set_data(&mut self, id: NodeId, text: String) {
        self.revision = next_revision();
        match &mut self.nodes[id.0].data {
            NodeData::Text(data) => {
                *data = text;
                self.record(Change::Shown(id));
            }
            NodeData::Comment(data) => *data = text,
            _ => {}
        }
    }

    fn copy_data(data: &NodeData) -> NodeData {
        match data {
            NodeData::Document | NodeData::Fragment => NodeData::Fragment,
            NodeData::Doctype => NodeData::Doctype,
            NodeData::Element(element) => NodeData::Element(element.clone()),
            NodeData::Text(text) => NodeData::Text(text.clone()),
            NodeData::Comment(text) => NodeData::Comment(text.clone()),
        }
    }

    /// Copies `node` of another document into this one, with its subtree if
    /// `deep`. The copy is not in the tree.
    pub fn import(&mut self, source: &Document, node: NodeId, deep: bool) -> NodeId {
        self.revision = next_revision();
        let copy = self.create(Self::copy_data(&source.node(node).data));
        // HTML §4.12.3: the contents of a template are copied only by a deep copy.
        if let Some(content) = source.element(node).and_then(|element| element.content) {
            let content = match deep {
                true => self.import(source, content, true),
                false => self.create(NodeData::Fragment),
            };
            if let Some(element) = self.element_mut(copy) {
                element.content = Some(content);
            }
        }
        if deep {
            for child in &source.node(node).children {
                let child = self.import(source, *child, true);
                self.nodes[child.0].parent = Some(copy);
                self.nodes[copy.0].children.push(child);
            }
        }
        copy
    }

    /// DOM §4.4 Clone a node. The copy is not in the tree.
    pub fn clone_subtree(&mut self, node: NodeId, deep: bool) -> NodeId {
        self.revision = next_revision();
        let copy = self.create(Self::copy_data(&self.nodes[node.0].data));
        if let Some(content) = self.element(node).and_then(|element| element.content) {
            let content = match deep {
                true => self.clone_subtree(content, true),
                false => self.create(NodeData::Fragment),
            };
            if let Some(element) = self.element_mut(copy) {
                element.content = Some(content);
            }
        }
        if deep {
            for child in self.nodes[node.0].children.clone() {
                let child = self.clone_subtree(child, true);
                self.nodes[child.0].parent = Some(copy);
                self.nodes[copy.0].children.push(child);
            }
        }
        copy
    }

    /// Moves `node` to the end of `parent`'s children.
    pub fn reparent(&mut self, node: NodeId, parent: NodeId) {
        self.revision = next_revision();
        if let Some(old) = self.nodes[node.0].parent {
            self.nodes[old.0].children.retain(|child| *child != node);
            self.record_removal(old, node);
        }
        self.nodes[node.0].parent = Some(parent);
        self.record_insertion(parent, node);
        self.nodes[parent.0].children.push(node);
    }

    /// Moves every child of `from` to the end of `to`'s children.
    pub fn move_children(&mut self, from: NodeId, to: NodeId) {
        self.revision = next_revision();
        for child in std::mem::take(&mut self.nodes[from.0].children) {
            self.record_removal(from, child);
            self.nodes[child.0].parent = Some(to);
            self.record_insertion(to, child);
            self.nodes[to.0].children.push(child);
        }
    }

    /// The first child of `parent` that is an element named `name`.
    /// The options of a select that are selected (HTML §4.10.7). A list box
    /// has the ones that say so. A drop-down has one: the last that says so,
    /// or the first option as long as nothing has changed the selection.
    pub fn selected_options(&self, select: NodeId) -> Vec<NodeId> {
        let options: Vec<NodeId> = self
            .descendants(select)
            .into_iter()
            .filter(|node| self.is_element(*node, "option"))
            .collect();
        let is =
            |option: &NodeId, test: fn(&Element) -> bool| self.element(*option).is_some_and(test);
        let mut selected =
            options.iter().copied().filter(|option| is(option, Element::is_selected));
        let list_box = self.element(select).is_some_and(|select| {
            let rows = select.attribute("size").and_then(|size| size.trim().parse::<u32>().ok());
            select.attribute("multiple").is_some() || rows.is_some_and(|rows| rows > 1)
        });
        if list_box {
            return selected.collect();
        }
        let untouched = !options.iter().any(|option| is(option, |option| option.checked.is_some()));
        let first = options.first().copied().filter(|_| untouched);
        selected.next_back().or(first).into_iter().collect()
    }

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
