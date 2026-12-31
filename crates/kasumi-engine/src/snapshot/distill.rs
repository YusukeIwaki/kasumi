//! Takes out of a snapshot what tells an agent nothing: wrappers around a
//! single thing, images without a name, names and texts that say twice
//! what is written next to them. The passes are Playwright's
//! (`ariaSnapshotDistiller`), in its order.

use std::collections::HashSet;

use super::{Child, Node, normalize};

/// What a pass needs to know of the nodes around the one it is at.
struct Ancestor {
    name: String,
    /// It has a ref and the cursor over it is a pointer.
    clickable: bool,
}

struct Distiller {
    ancestors: Vec<Ancestor>,
    /// The refs of nodes a name was taken from and that have not been
    /// written out: the name is then the only place that says it.
    pending: HashSet<String>,
}

enum Verdict {
    Keep,
    Remove,
    /// Its children take its place.
    Unwrap,
}

pub(super) fn run(root: &mut Node) {
    let mut distiller = Distiller { ancestors: Vec::new(), pending: HashSet::new() };
    distiller.descend(root);
    merge_texts(root);
}

fn is_leaf_generic(node: &Node) -> bool {
    node.role == "generic" && node.children.iter().all(|child| matches!(child, Child::Text(_)))
}

fn only_text(node: &Node) -> Option<&str> {
    match node.children.as_slice() {
        [Child::Text(text)] => Some(text),
        _ => None,
    }
}

/// Joins the texts that are next to each other, and drops a text that only
/// repeats the name.
fn merge_texts(node: &mut Node) {
    let mut children: Vec<Child> = Vec::new();
    let mut buffer = String::new();
    let flush = |children: &mut Vec<Child>, buffer: &mut String| {
        let text = normalize(buffer);
        if !text.is_empty() {
            children.push(Child::Text(text));
        }
        buffer.clear();
    };
    for child in std::mem::take(&mut node.children) {
        match child {
            Child::Text(text) => buffer.push_str(&text),
            child => {
                flush(&mut children, &mut buffer);
                children.push(child);
            }
        }
    }
    flush(&mut children, &mut buffer);
    node.children = children;
    if only_text(node) == Some(node.name.as_str()) {
        node.children.clear();
    }
}

impl Distiller {
    fn descend(&mut self, node: &mut Node) {
        let clickable = node.reference.is_some() && node.pointer;
        self.ancestors.push(Ancestor { name: node.name.clone(), clickable });
        let mut children = Vec::new();
        for child in std::mem::take(&mut node.children) {
            let Child::Node(mut child) = child else {
                children.push(child);
                continue;
            };
            self.enter(&child);
            // The ancestors of the child's children include the child, but
            // those of the child, for the passes below, end at `node`.
            self.descend(&mut child);
            match self.leave(&mut child) {
                Verdict::Keep => children.push(Child::Node(child)),
                Verdict::Remove => {}
                Verdict::Unwrap => children.append(&mut child.children),
            }
        }
        self.ancestors.pop();
        node.children = children;
    }

    /// Whether the node is the outermost thing to click on where it is.
    fn is_click_target(&self, node: &Node) -> bool {
        node.reference.is_some()
            && node.pointer
            && !self.ancestors.iter().any(|ancestor| ancestor.clickable)
    }

    fn enter(&mut self, node: &Node) {
        let Some(reference) = &node.reference else { return };
        self.pending.extend(node.named_by.iter().cloned());
        if !is_leaf_generic(node) {
            self.pending.remove(reference);
        }
    }

    fn leave(&mut self, node: &mut Node) -> Verdict {
        merge_texts(node);

        // An image without a name says nothing, unless it is what to click on.
        if node.role == "img"
            && node.name.is_empty()
            && node.children.is_empty()
            && !self.is_click_target(node)
        {
            return Verdict::Remove;
        }

        // A name that is all written out below it is dropped.
        if node.reference.is_some() && !node.named_by.is_empty() {
            if node.named_by.iter().all(|reference| !self.pending.contains(reference)) {
                node.name.clear();
            } else {
                for reference in &node.named_by {
                    self.pending.remove(reference);
                }
            }
        }

        // A wrapper around one wrapper around a text is that text.
        if node.role == "generic" && !node.has_properties() && node.children.len() == 1 {
            let text = match &node.children[0] {
                Child::Node(child)
                    if child.role == "generic"
                        && child.name.is_empty()
                        && !child.active
                        && !child.has_properties() =>
                {
                    only_text(child).map(str::to_owned)
                }
                _ => None,
            };
            if let Some(text) = text {
                node.children = vec![Child::Text(text)];
            }
        }

        // A wrapper that only repeats the name of what it is in is dropped.
        let parent = self.ancestors.last().map_or("", |parent| parent.name.as_str());
        if !parent.is_empty() && node.role == "generic" && !node.active && !node.has_properties() {
            let text = match node.name.is_empty() {
                true => only_text(node),
                false => node.children.is_empty().then_some(node.name.as_str()),
            };
            if text == Some(parent) {
                self.pending.extend(node.reference.clone());
                return Verdict::Remove;
            }
        }

        // A nameless wrapper around a single thing is that thing.
        let wraps = node.role == "generic"
            && node.name.is_empty()
            && node.children.len() <= 1
            && node
                .children
                .iter()
                .all(|child| matches!(child, Child::Node(child) if child.reference.is_some()));
        if wraps && !(node.children.is_empty() && self.is_click_target(node)) {
            return Verdict::Unwrap;
        }
        Verdict::Keep
    }
}
