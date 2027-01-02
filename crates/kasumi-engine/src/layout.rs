//! Layout: turns the styled DOM into a tree of boxes ([`FragmentTree`]),
//! and that into a display list of filled rectangles.
//!
//! This is deliberately coarse. Screenshots are compared with Chromium at a
//! quarter of the size and blurred, so only where things are and how dark
//! they are matters. Text is not drawn as glyphs: each word becomes a bar
//! whose width comes from average character widths.
//!
//! Implemented: block and inline flow with margin collapsing (CSS 2 §8-10),
//! floats in a simplified form, relative, absolute and fixed positioning,
//! flex containers (CSS Flexbox) and automatic table layout (CSS 2 §17).

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;

use crate::css::PseudoElement;
use crate::dom::{Document, Element, NodeData, NodeId, SHOWN_ATTRIBUTES};
use crate::style::{
    Align, BOTTOM, Color, Display, Float, Inner, LEFT, ListStyle, Position, RIGHT, Size, Style,
    Styles, TOP, TextAlign, Track, VerticalAlign,
};

#[derive(Clone)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: Color,
    /// Set on the invisible rectangles that record where an element is: its
    /// box, or one of its words. They answer what is at a point.
    pub area: Option<NodeId>,
    /// Of the area of a word: the text it is a word of. `area` is the
    /// element that text is in.
    pub text: Option<NodeId>,
    /// Corner radii in pixels: top left, top right, bottom right, bottom left.
    pub radius: [f32; 4],
    /// Not zero: only a line this wide along the edge is filled, as a border
    /// that follows rounded corners.
    pub ring: f32,
    /// Of a `position: fixed` box or what is in it: placed in the viewport,
    /// and not moved when the document scrolls.
    pub fixed: bool,
    /// In a display list, the stacking layer the rectangle is in: an index
    /// into the layers of the list, plus one, or zero. In a [`FragmentTree`],
    /// the positioned inline box of its node that the rectangle is in: an
    /// index into the inline layers of the node, plus one, or zero.
    layer: u32,
}

impl Rect {
    const BLANK: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
        color: Color::TRANSPARENT,
        area: None,
        text: None,
        radius: [0.0; 4],
        ring: 0.0,
        fixed: false,
        layer: 0,
    };

    /// Records that `node` occupies this area.
    fn area(node: NodeId, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect { x, y, width, height, area: Some(node), ..Rect::BLANK }
    }
}

/// The element at a point of the viewport, which the document has been
/// scrolled by `scroll` in: of those that occupy it, the one laid out last,
/// which is the one painted on top. What a box with `overflow: hidden` cuts
/// off is not there (CSS Overflow 3 §3).
pub(crate) fn hit(
    rects: &[Rect],
    document: &Document,
    styles: &Styles,
    x: f32,
    y: f32,
    scroll: (f32, f32),
) -> Option<NodeId> {
    let inside = |rect: &Rect| {
        let (x, y) = if rect.fixed { (x, y) } else { (x + scroll.0, y + scroll.1) };
        x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
    };
    // Whether the node is not there for the pointer, or a box around it cuts
    // the point off. A box cuts off what
    // it is the containing block of, or an ancestor of that: not an
    // absolutely positioned box whose containing block is further out.
    let cut_off = |node: NodeId| {
        // `pointer-events: none`: the pointer goes through to what is under it.
        if styles.get(node).is_some_and(|style| !style.pointer_events) {
            return true;
        }
        let mut position = styles.get(node).map_or(Position::Static, |style| style.position);
        let mut ancestor = document.parent_element(node);
        while let Some(id) = ancestor {
            let Some(style) = styles.get(id) else { break };
            let contains = match position {
                Position::Fixed => false,
                Position::Absolute => style.position != Position::Static,
                _ => true,
            };
            if contains {
                if style.hides
                    && style.display != Display::Inline
                    && let Some(area) = rects.iter().find(|rect| rect.area == Some(id))
                    && !inside(area)
                {
                    return true;
                }
                position = style.position;
            }
            ancestor = document.parent_element(id);
        }
        false
    };
    rects
        .iter()
        .rev()
        .filter(|rect| inside(rect))
        .filter_map(|rect| rect.area)
        .find(|node| !cut_off(*node))
}

/// How far the document reaches: the right and bottom edges of what scrolls
/// with it, and at least the viewport (CSSOM View §6 scrolling area).
pub(crate) fn extent(rects: &[Rect], viewport: (f32, f32)) -> (f32, f32) {
    let scrolling = || rects.iter().filter(|rect| !rect.fixed);
    let right = scrolling().map(|rect| rect.x + rect.width).fold(viewport.0, f32::max);
    let bottom = scrolling().map(|rect| rect.y + rect.height).fold(viewport.1, f32::max);
    (right, bottom)
}

/// The work of looking the areas of elements up, for the measuring builds:
/// how many lookups there were on this thread since it was last asked, and
/// how many rectangles and nodes they went over.
#[cfg(any(debug_assertions, feature = "style-trace"))]
pub(crate) mod work {
    use std::cell::Cell;

    thread_local! {
        static WORK: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    }

    pub(crate) fn lookup() {
        WORK.with(|work| work.set((work.get().0 + 1, work.get().1)));
    }

    pub(crate) fn steps(steps: usize) {
        WORK.with(|work| work.set((work.get().0, work.get().1 + steps as u64)));
    }

    pub(crate) fn take() -> (u64, u64) {
        WORK.with(|work| work.replace((0, 0)))
    }
}

#[cfg(not(any(debug_assertions, feature = "style-trace")))]
pub(crate) mod work {
    pub(crate) fn lookup() {}

    pub(crate) fn steps(_: usize) {}

    pub(crate) fn take() -> (u64, u64) {
        (0, 0)
    }
}

/// The layout of a document: its rectangles, back to front, and where the
/// rectangles of each element are among them.
pub(crate) struct DisplayList {
    rects: Vec<Rect>,
    /// Made when the box of an element is first asked for: a document
    /// that nothing asks about has none.
    index: OnceCell<Index>,
}

/// Where the areas of each node are in a display list. Scripts and observers
/// ask for boxes one element at a time, so an answer must not take going
/// over all the rectangles.
struct Index {
    /// For each node, the first rectangle that is an area of it or of one of
    /// its descendants, and the first of those that is not empty. `NONE` if
    /// there is none.
    first: Box<[u32]>,
    first_sized: Box<[u32]>,
    /// The rectangles that are areas, grouped by the node they are an area
    /// of and in the order of the list within a group: those of node `n`
    /// are `areas[starts[n]..starts[n + 1]]`.
    starts: Box<[u32]>,
    areas: Box<[u32]>,
}

const NONE: u32 = u32::MAX;

impl Index {
    fn new(rects: &[Rect], document: &Document) -> Index {
        let nodes = document.len();
        let area = |rect: &Rect| rect.area.map(NodeId::index).filter(|node| *node < nodes);
        let mut first = vec![NONE; nodes];
        let mut first_sized = vec![NONE; nodes];
        let mut starts = vec![0u32; nodes + 1];
        for (at, rect) in rects.iter().enumerate() {
            let Some(node) = area(rect) else { continue };
            starts[node + 1] += 1;
            // The rectangles come in order, so a node that has its first one
            // has had it from an earlier rectangle, and so have its ancestors.
            let mark = |first: &mut [u32]| {
                let mut current = Some(NodeId::from_index(node));
                while let Some(id) = current.filter(|id| first[id.index()] == NONE) {
                    work::steps(1);
                    first[id.index()] = at as u32;
                    current = document.node(id).parent;
                }
            };
            mark(&mut first);
            if rect.width > 0.0 && rect.height > 0.0 {
                mark(&mut first_sized);
            }
        }
        for node in 0..nodes {
            starts[node + 1] += starts[node];
        }
        let mut next = starts.clone();
        let mut areas = vec![0u32; starts[nodes] as usize];
        for (at, rect) in rects.iter().enumerate() {
            if let Some(node) = area(rect) {
                areas[next[node] as usize] = at as u32;
                next[node] += 1;
            }
        }
        work::steps(rects.len() + nodes);
        Index {
            first: first.into(),
            first_sized: first_sized.into(),
            starts: starts.into(),
            areas: areas.into(),
        }
    }

    /// The rectangles that are areas of the node itself, in the order of the list.
    fn own(&self, node: NodeId) -> &[u32] {
        match node.index() + 1 < self.starts.len() {
            true => {
                let (from, to) = (self.starts[node.index()], self.starts[node.index() + 1]);
                &self.areas[from as usize..to as usize]
            }
            false => &[],
        }
    }
}

impl std::ops::Deref for DisplayList {
    type Target = [Rect];

    fn deref(&self) -> &[Rect] {
        &self.rects
    }
}

impl DisplayList {
    pub(crate) fn new(rects: Vec<Rect>) -> DisplayList {
        DisplayList { rects, index: OnceCell::new() }
    }

    /// `document` is the one that was laid out, as it was then.
    fn index(&self, document: &Document) -> &Index {
        work::lookup();
        self.index.get_or_init(|| Index::new(&self.rects, document))
    }

    fn at(&self, at: Option<&u32>) -> Option<&Rect> {
        at.filter(|at| **at != NONE).map(|at| &self.rects[*at as usize])
    }

    /// The box of the element itself: the first rectangle that is its area.
    pub(crate) fn area(&self, document: &Document, element: NodeId) -> Option<&Rect> {
        self.at(self.index(document).own(element).first())
    }

    /// Whether the box of the element is fixed in the viewport: whether the
    /// first rectangle of the element or of what is in it is.
    pub(crate) fn is_fixed(&self, document: &Document, element: NodeId) -> bool {
        let first = self.index(document).first.get(element.index());
        self.at(first).is_some_and(|rect| rect.fixed)
    }

    /// The boxes of an element (CSSOM View §6 `getClientRects`): its box, or for
    /// an inline element, or a text, one box for each line it has words or boxes on.
    pub(crate) fn boxes(
        &self,
        document: &Document,
        styles: &Styles,
        element: NodeId,
    ) -> Vec<(f32, f32, f32, f32)> {
        let text = matches!(document.node(element).data, NodeData::Text(_));
        let inline = styles.get(element).is_some_and(|style| style.display == Display::Inline);
        if !inline && !text {
            let area = self.area(document, element);
            return area
                .map(|rect| (rect.x, rect.y, rect.width, rect.height))
                .into_iter()
                .collect();
        }
        let index = self.index(document);
        let sized = |at: &&u32| self.rects[**at as usize].width > 0.0;
        let mut inside: Vec<u32> = match (text, document.node(element).parent) {
            // The words of a text are areas of the element the text is in.
            (true, Some(parent)) => {
                let own = |at: &&u32| self.rects[**at as usize].text == Some(element);
                work::steps(index.own(parent).len());
                index.own(parent).iter().filter(own).filter(sized).copied().collect()
            }
            (true, None) => Vec::new(),
            // The areas of the element and of what is in it, in the order of the list.
            (false, _) => {
                let mut inside = Vec::new();
                let mut stack = vec![element];
                while let Some(node) = stack.pop() {
                    work::steps(1 + index.own(node).len());
                    inside.extend(index.own(node).iter().filter(sized));
                    stack.extend(&document.node(node).children);
                }
                inside.sort_unstable();
                inside
            }
        };
        let mut lines: Vec<(f32, f32, f32, f32)> = Vec::new();
        for rect in inside.drain(..).map(|at| &self.rects[at as usize]) {
            // What overlaps a line vertically is on it.
            let line = lines
                .iter_mut()
                .find(|line| rect.y < line.1 + line.3 - 0.5 && line.1 < rect.y + rect.height - 0.5);
            match line {
                Some(line) => {
                    let right = (line.0 + line.2).max(rect.x + rect.width);
                    let bottom = (line.1 + line.3).max(rect.y + rect.height);
                    (line.0, line.1) = (line.0.min(rect.x), line.1.min(rect.y));
                    (line.2, line.3) = (right - line.0, bottom - line.1);
                }
                None => lines.push((rect.x, rect.y, rect.width, rect.height)),
            }
        }
        lines.sort_by(|a, b| a.1.total_cmp(&b.1));
        lines
    }

    /// Where the element is: its box, or for an inline element its first word or
    /// box. `(x, y, width, height)`; `None` if the element is not laid out.
    pub(crate) fn first_area(
        &self,
        document: &Document,
        element: NodeId,
    ) -> Option<(f32, f32, f32, f32)> {
        let first = self.index(document).first_sized.get(element.index());
        self.at(first).map(|rect| (rect.x, rect.y, rect.width, rect.height))
    }
}

/// [`DisplayList::first_area`] for rectangles that are asked about once.
pub(crate) fn first_area(
    rects: &[Rect],
    document: &Document,
    element: NodeId,
) -> Option<(f32, f32, f32, f32)> {
    rects
        .iter()
        .find(|rect| {
            rect.width > 0.0
                && rect.height > 0.0
                && rect.area.is_some_and(|node| document.is_inclusive_ancestor(element, node))
        })
        .map(|rect| (rect.x, rect.y, rect.width, rect.height))
}

/// `line-height: normal` as a multiple of the font size, for common fonts.
const NORMAL_LINE_HEIGHT: f32 = 1.15;

const ACCENT: Color = Color { r: 0, g: 117, b: 255, a: 255 };
const CONTROL_GRAY: Color = Color { r: 118, g: 118, b: 118, a: 255 };
const TRACK: Color = Color { r: 225, g: 225, b: 225, a: 255 };

/// A vertical margin, which collapses with the margins that adjoin it (CSS 2
/// §8.3.1): what is left is the largest of the positive ones, less the
/// largest of the negative ones.
#[derive(Clone, Copy, Default)]
struct Margin {
    positive: f32,
    /// How far the most negative of the margins pulls, as a positive length.
    negative: f32,
}

impl Margin {
    fn of(length: f32) -> Margin {
        Margin { positive: length.max(0.0), negative: (-length).max(0.0) }
    }

    /// This margin collapsed with another.
    fn join(self, other: Margin) -> Margin {
        Margin {
            positive: self.positive.max(other.positive),
            negative: self.negative.max(other.negative),
        }
    }

    fn px(self) -> f32 {
        self.positive - self.negative
    }
}

/// Something placed in a box while the box is laid out: a rectangle in
/// the coordinates of the box, or a box. They are in painting order.
#[derive(Clone)]
enum Item {
    Rect(Rect),
    Child(Child),
}

/// A box placed in another.
#[derive(Clone, Copy)]
struct Child {
    /// The node of the box in the tree.
    node: u32,
    /// Where the origin of the box is in its parent: from the origin of
    /// the parent, or from its content origin if the box is `content`.
    dx: f32,
    dy: f32,
    /// Where the count of boxes stood when the layout of the box began,
    /// less where it stood when that of its parent began: the tree order of
    /// the layers in the box follows from the sum along the path to it.
    order: u32,
    /// The positioned inline box of the parent that the box is in, as for a
    /// rectangle in a tree, or zero.
    layer: u32,
    /// How many of the rectangles of the parent are painted before it.
    after: u32,
    /// Placed in the content box of its parent.
    content: bool,
    /// A `position: fixed` box: it and what is in it stay in the viewport.
    fixed: bool,
}

/// A box that is ordered as one among its siblings, with what is in it
/// (CSS 2 Appendix E): a positioned box, or a translucent one.
#[derive(Clone, Copy)]
struct Stacking {
    z: i32,
    /// A stacking context: the layers inside belong to it.
    context: bool,
}

/// The same of a positioned inline box, which has no node of its own: its
/// words and boxes are among those of the lines it is on.
#[derive(Clone, Copy)]
struct InlineLayer {
    /// The stacking context among the inline layers of the same node that
    /// claimed it, as an index plus one, or zero.
    parent: u32,
    z: i32,
    context: bool,
    /// As [`Child::order`], from where the layout of the node began.
    order: u32,
}

/// A node of a [`FragmentTree`]: a box, or an anonymous one (the lines of a
/// run of inline content, the viewport).
#[derive(Clone, Copy)]
struct BoxNode {
    /// Its own rectangles, `rects[first..first + count]` of the tree, and
    /// the boxes placed in it, `children[first..first + count]`. Each child
    /// says where it comes among the rectangles.
    rects: (u32, u32),
    children: (u32, u32),
    /// The rectangles in it and in the boxes in it.
    total: u32,
    /// Where its content box starts, for the children placed in that.
    origin: (f32, f32),
    /// What few boxes have: an index into `effects`, plus one, or zero.
    effects: u32,
}

/// What a box does to all that is in it.
#[derive(Clone, Copy)]
struct Effects {
    /// How far `position: relative` moves it.
    shift: Option<(f32, f32)>,
    /// Below one: everything in it is that translucent.
    opacity: f32,
    stacking: Option<Stacking>,
    /// Its inline layers: `inline_layers[layers.0..layers.0 + layers.1]`.
    layers: (u32, u32),
}

impl Effects {
    const NONE: Effects = Effects { shift: None, opacity: 1.0, stacking: None, layers: (0, 0) };
}

/// The layout of a document as a tree: each box holds its own rectangles
/// and the boxes placed in it, each relative to its own origin, so that a
/// subtree says the same wherever it is placed. Nothing in a node depends on
/// what is around the box: where a box is, which layer claims it, whether it
/// is fixed and where it comes in tree order are all said by the `Child`
/// that places it, and worked out by [`FragmentTree::flatten`].
///
/// The nodes, their rectangles and their children are in arenas, addressed
/// by index. A node is added when its box is done, after the nodes of the
/// boxes in it, and its rectangles and its children are contiguous. Boxes
/// that were laid out to be measured and dropped leave their nodes behind:
/// nothing refers to them.
#[derive(Default)]
pub(crate) struct FragmentTree {
    nodes: Vec<BoxNode>,
    rects: Vec<Rect>,
    children: Vec<Child>,
    effects: Vec<Effects>,
    inline_layers: Vec<InlineLayer>,
    /// The viewport, if anything is in it.
    root: Option<u32>,
}

thread_local! {
    /// The arenas of the last tree that was done with, for the next layout
    /// on this thread to fill: a layout makes one tree, flattens it and
    /// drops it, and allocating arenas of megabytes each time costs more
    /// than the layout of a small change (and the system allocator of macOS
    /// is slow to give such blocks back).
    static SPARE: RefCell<FragmentTree> = RefCell::default();
}

/// The most rectangles an arena may have room for and still be kept for the
/// next layout: some 10 MB. The tree of a larger document is freed.
const SPARE_RECTS: usize = 1 << 17;

impl FragmentTree {
    /// An empty tree, with the arenas of the last one that was recycled.
    fn spare() -> FragmentTree {
        SPARE.with(RefCell::take)
    }

    /// Gives the arenas of a tree that is done with to the next layout.
    fn recycle(mut self) {
        if self.rects.capacity() <= SPARE_RECTS {
            self.nodes.clear();
            self.rects.clear();
            self.children.clear();
            self.effects.clear();
            self.inline_layers.clear();
            self.root = None;
            SPARE.with(|spare| spare.replace(self));
        }
    }

    /// Where the next node starts in the arenas: what to tell `push` and `close`.
    fn open(&self) -> (usize, usize) {
        (self.rects.len(), self.children.len())
    }

    /// Adds an item to the node that was opened at `start`.
    fn push(&mut self, start: (usize, usize), item: Item) {
        match item {
            Item::Rect(rect) => self.rects.push(rect),
            Item::Child(child) => {
                let after = (self.rects.len() - start.0) as u32;
                self.children.push(Child { after, ..child });
            }
        }
    }

    /// Makes a node of what was added since `start`, for a box whose
    /// layout began at `order`, and returns its index. A box with nothing
    /// in it gets no node.
    fn close(
        &mut self,
        start: (usize, usize),
        order: usize,
        origin: (f32, f32),
        effects: Option<Effects>,
    ) -> Option<u32> {
        let rects = self.rects.len() - start.0;
        let children = self.children.len() - start.1;
        if rects + children == 0 {
            return None;
        }
        let mut total = rects as u32;
        for child in &mut self.children[start.1..] {
            total += self.nodes[child.node as usize].total;
            child.order -= order as u32;
        }
        let effects = effects.map_or(0, |effects| {
            self.effects.push(effects);
            self.effects.len() as u32
        });
        self.nodes.push(BoxNode {
            rects: (start.0 as u32, rects as u32),
            children: (start.1 as u32, children as u32),
            total,
            origin,
            effects,
        });
        Some(self.nodes.len() as u32 - 1)
    }

    /// Makes a node of items that are not in the tree yet.
    fn add(&mut self, items: Vec<Item>, order: usize, effects: Option<Effects>) -> Option<u32> {
        let start = self.open();
        for item in items {
            self.push(start, item);
        }
        self.close(start, order, (0.0, 0.0), effects)
    }

    /// A copy of what the root reaches, in arenas that are exactly as
    /// large, and where each node went (`NONE`: nowhere). The nodes of
    /// boxes that were laid out and dropped are not copied.
    fn pack(&self) -> (FragmentTree, Vec<u32>) {
        fn copy(tree: &FragmentTree, index: u32, out: &mut FragmentTree, map: &mut [u32]) -> u32 {
            if map[index as usize] != NONE {
                return map[index as usize];
            }
            let node = tree.nodes[index as usize];
            let range = |(first, count): (u32, u32)| first as usize..(first + count) as usize;
            // The nodes of the children first: those of a node are contiguous.
            for child in &tree.children[range(node.children)] {
                copy(tree, child.node, out, map);
            }
            let first_child = out.children.len() as u32;
            let children = tree.children[range(node.children)].iter();
            out.children
                .extend(children.map(|child| Child { node: map[child.node as usize], ..*child }));
            let first_rect = out.rects.len() as u32;
            out.rects.extend_from_slice(&tree.rects[range(node.rects)]);
            let mut effects = 0;
            if node.effects != 0 {
                let mut own = tree.effects[node.effects as usize - 1];
                let layers = out.inline_layers.len() as u32;
                out.inline_layers.extend_from_slice(&tree.inline_layers[range(own.layers)]);
                own.layers.0 = layers;
                out.effects.push(own);
                effects = out.effects.len() as u32;
            }
            out.nodes.push(BoxNode {
                rects: (first_rect, node.rects.1),
                children: (first_child, node.children.1),
                effects,
                ..node
            });
            map[index as usize] = out.nodes.len() as u32 - 1;
            out.nodes.len() as u32 - 1
        }
        // What is reachable is counted first, to allocate exactly that
        // (an arena that is shrunk afterwards may keep its block).
        let mut map = vec![NONE; self.nodes.len()];
        let mut seen = vec![false; self.nodes.len()];
        let (mut nodes, mut rects, mut children, mut effects, mut layers) = (0, 0, 0, 0, 0);
        let mut stack: Vec<u32> = self.root.into_iter().collect();
        while let Some(index) = stack.pop() {
            if std::mem::replace(&mut seen[index as usize], true) {
                continue;
            }
            let node = self.nodes[index as usize];
            nodes += 1;
            rects += node.rects.1 as usize;
            children += node.children.1 as usize;
            if node.effects != 0 {
                effects += 1;
                layers += self.effects[node.effects as usize - 1].layers.1 as usize;
            }
            let (first, count) = node.children;
            stack.extend(
                self.children[first as usize..(first + count) as usize].iter().map(|c| c.node),
            );
        }
        let mut out = FragmentTree::default();
        out.nodes.reserve_exact(nodes);
        out.rects.reserve_exact(rects);
        out.children.reserve_exact(children);
        out.effects.reserve_exact(effects);
        out.inline_layers.reserve_exact(layers);
        out.root = self.root.map(|root| copy(self, root, &mut out, &mut map));
        (out, map)
    }

    /// The rectangles of the document, back to front: the display list.
    ///
    /// A rectangle is moved by each box around it in turn, from the
    /// innermost out, and faded likewise. (Adding the offsets up on the way
    /// down would be less work, and would round differently.)
    pub(crate) fn flatten(&self) -> Vec<Rect> {
        let Some(root) = self.root else { return Vec::new() };
        let mut flat = Flat {
            tree: self,
            rects: Vec::with_capacity(self.nodes[root as usize].total as usize),
            layers: Vec::new(),
            moves: Vec::new(),
            fades: Vec::new(),
        };
        flat.node(root, 0, 0, 0, false);
        stack(&mut flat.rects, &flat.layers);
        flat.rects
    }
}

/// A group of rectangles that is ordered as one among its siblings: what a
/// [`Stacking`] or an [`InlineLayer`] comes to in a display list.
struct Layer {
    /// The enclosing stacking context, as an index plus one.
    parent: Option<u32>,
    z: i32,
    /// Tree order, which decides between equal `z`.
    order: usize,
}

struct Flat<'a> {
    tree: &'a FragmentTree,
    rects: Vec<Rect>,
    layers: Vec<Layer>,
    /// How the boxes around the current one move what is in them, and how
    /// translucent they make it: outermost first.
    moves: Vec<(f32, f32)>,
    fades: Vec<f32>,
}

impl Flat<'_> {
    /// Adds the rectangles of a node. `order`: where the count of boxes
    /// stood when its layout began. `layer` and `context`: the layer and the
    /// stacking context around it, as indexes plus one, or zero.
    fn node(&mut self, index: u32, order: usize, mut layer: u32, mut context: u32, fixed: bool) {
        let tree = self.tree;
        let node = tree.nodes[index as usize];
        let effects = match node.effects {
            0 => Effects::NONE,
            index => tree.effects[index as usize - 1],
        };
        let (moved, faded) = (self.moves.len(), self.fades.len());
        self.moves.extend(effects.shift);
        if effects.opacity < 1.0 {
            self.fades.push(effects.opacity);
        }
        let within = |context: u32| (context != 0).then_some(context);
        if let Some(stacking) = effects.stacking {
            self.layers.push(Layer { parent: within(context), z: stacking.z, order });
            layer = self.layers.len() as u32;
            if stacking.context {
                context = layer;
            }
        }
        // The inline layers of the node follow, so that the layer `local`
        // of them is `base + local`.
        let base = self.layers.len() as u32;
        let (first, count) = effects.layers;
        let inline = &tree.inline_layers[first as usize..(first + count) as usize];
        for local in inline {
            self.layers.push(Layer {
                parent: if local.parent != 0 { Some(base + local.parent) } else { within(context) },
                z: local.z,
                order: order + local.order as usize,
            });
        }
        let rects = &tree.rects[node.rects.0 as usize..(node.rects.0 + node.rects.1) as usize];
        let children =
            &tree.children[node.children.0 as usize..(node.children.0 + node.children.1) as usize];
        let mut painted = 0;
        for child in children {
            self.own(&rects[painted..child.after as usize], base, layer, fixed);
            painted = child.after as usize;
            let depth = self.moves.len();
            if child.content {
                self.moves.push(node.origin);
            }
            self.moves.push((child.dx, child.dy));
            let (layer, context) = match child.layer {
                0 => (layer, context),
                local => {
                    let inside = &inline[local as usize - 1];
                    let context = match (inside.context, inside.parent) {
                        (true, _) => base + local,
                        (false, 0) => context,
                        (false, parent) => base + parent,
                    };
                    (base + local, context)
                }
            };
            let order = order + child.order as usize;
            self.node(child.node, order, layer, context, fixed || child.fixed);
            self.moves.truncate(depth);
        }
        self.own(&rects[painted..], base, layer, fixed);
        self.moves.truncate(moved);
        self.fades.truncate(faded);
    }

    /// Adds rectangles of the current node: in the layer `layer`, or in the
    /// inline layer of the node they name, the first of which is `base + 1`.
    fn own(&mut self, rects: &[Rect], base: u32, layer: u32, fixed: bool) {
        for rect in rects {
            let mut rect = rect.clone();
            for (dx, dy) in self.moves.iter().rev() {
                rect.x += dx;
                rect.y += dy;
            }
            // Each rectangle is made translucent on its own: overlaps inside
            // a box come out a little darker than a faded group would.
            for opacity in self.fades.iter().rev() {
                rect.color.a = (f32::from(rect.color.a) * opacity) as u8;
            }
            rect.layer = if rect.layer != 0 { base + rect.layer } else { layer };
            rect.fixed = fixed;
            self.rects.push(rect);
        }
    }
}

/// Puts the rectangles in painting order (CSS 2 Appendix E, simplified):
/// within a stacking context, layers with a negative `z-index`, then what
/// is in the flow, then the other layers by `z-index` and tree order.
fn stack(rects: &mut [Rect], layers: &[Layer]) {
    if layers.is_empty() {
        return;
    }
    // The path of each layer from the root: (z, order) of its ancestors and itself.
    let paths: Vec<Vec<(i32, usize)>> = (0..layers.len())
        .map(|index| {
            let mut path = Vec::new();
            let mut layer = Some(index as u32 + 1);
            while let Some(id) = layer {
                let current = &layers[id as usize - 1];
                path.push((current.z, current.order + 1));
                layer = current.parent;
            }
            path.reverse();
            // In-flow content sorts before the layers at z = 0.
            path.push((0, 0));
            path
        })
        .collect();
    // Every rectangle in a layer shares its key. Preserve painting order
    // within a layer, including the root's in-flow content.
    rects.sort_by_key(|rect| match rect.layer {
        0 => &[(0, 0)][..],
        id => paths[id as usize - 1].as_slice(),
    });
}

/// A laid-out box: what the box that places it needs to know of it. What is
/// painted of it is in the tree.
#[derive(Clone, Default)]
struct Fragment {
    /// Its node in the tree, if there is anything in it.
    node: Option<u32>,
    /// Where the count of boxes stood when its layout began.
    order: usize,
    /// Where the border box starts, from the left of the containing block.
    x: f32,
    /// The border-box size.
    width: f32,
    height: f32,
    /// The width the box would like if nothing constrained it, margins included.
    max_content: f32,
    /// Margins that take part in collapsing with the surroundings.
    margin_top: Margin,
    margin_bottom: Margin,
    /// From the top of the border box to the baseline of the last line in
    /// it, if it has lines (CSS 2 §10.8.1).
    baseline: Option<f32>,
    /// The floats placed in the box that it does not contain (CSS 2 §9.5: it
    /// is not a formatting context of its own), for the flow around it:
    /// their bottom edges are measured from the top of the border box, and
    /// their widths from the edges of its containing block.
    floats: Vec<FloatBox>,
}

impl Fragment {
    /// Places the box among `target`, its origin at (`dx`, `dy`).
    fn place(self, layout: &Layout, target: &mut Vec<Item>, dx: f32, dy: f32) {
        if let Some(node) = layout.solid(&self) {
            target.push(Item::Child(Child {
                node,
                dx,
                dy,
                // Its parent takes its own count off when it is done.
                order: self.order as u32,
                layer: 0,
                after: 0,
                content: false,
                fixed: false,
            }));
        }
    }
}

/// The content of a block container (`Layout::flow`), relative to its
/// content box.
#[derive(Default)]
struct Flow {
    items: Vec<Item>,
    height: f32,
    max_content: f32,
    margin_top: Margin,
    margin_bottom: Margin,
    baseline: Option<f32>,
    /// As [`Fragment::floats`], from the top of the content.
    floats: Vec<FloatBox>,
}

/// Sizes imposed on a box by its parent's layout (flex items, table cells).
#[derive(Clone, Copy, Default)]
struct Forced {
    /// Border-box width.
    width: Option<f32>,
    /// Border-box height.
    height: Option<f32>,
    /// Center the content in a forced height, as `vertical-align: middle` does in cells.
    center: bool,
}

enum Inline {
    /// `owner`: the element whose text the word is.
    Word {
        width: f32,
        font_size: f32,
        line_height: f32,
        color: Color,
        owner: Option<NodeId>,
        /// The lines of `text-decoration`: under the text, through it, how
        /// thick, and their color.
        lines: (bool, bool, f32, Color),
        /// The text the word is of, if it is a text of the document.
        text: Option<NodeId>,
        /// The inline layer of the positioned inline box the word is in, or
        /// zero, and how far `position: relative` moves it.
        layer: u32,
        offset: (f32, f32),
    },
    Space {
        width: f32,
        line_height: f32,
    },
    Box {
        fragment: Fragment,
        width: f32,
        align: VerticalAlign,
        /// As of a word.
        layer: u32,
    },
    Break,
    /// Where an inline box with something to paint or with edges starts:
    /// `width` is its left margin, border and padding.
    Start {
        width: f32,
        paint: BoxPaint,
    },
    /// Where it ends: its right padding, border and margin.
    End {
        width: f32,
    },
}

/// What is painted of an inline box (CSS 2 §9.4.2, §10.6.1): the background
/// and the borders around its content area, in each line it is on.
#[derive(Clone, Copy)]
struct BoxPaint {
    background: Color,
    /// Border widths and colors: top, right, bottom, left.
    border: [f32; 4],
    border_color: [Color; 4],
    /// Padding, likewise.
    padding: [f32; 4],
    margin_left: f32,
    radius: f32,
    font_size: f32,
    layer: u32,
    offset: (f32, f32),
}

/// A flex item as it came out of one layout, kept for the next time its
/// container asks for the same one.
struct Kept {
    fragment: Fragment,
    /// How many boxes were laid out for it.
    boxes: usize,
}

/// What the layout of a flex item depends on: the item, the width of its
/// containing block, and the border-box width and height forced on it, as
/// the bits of the numbers.
type ItemKey = (usize, u32, Option<u32>, Option<u32>);

/// A float beside which lines are shortened: (bottom edge, left inset, right inset).
type Band = (f32, f32, f32);

/// What the layout of a box depends on, besides the box and what is in it:
/// the width of its containing block and the border-box size forced on it,
/// as the bits of the numbers, and the kind of layout it is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct BoxKey {
    /// The element, or the element whose `::before` or `::after` box it is.
    node: u32,
    /// One for the box of `::before`, two for that of `::after`, and the bits below.
    flags: u8,
    available: u32,
    width: u32,
    height: u32,
}

impl BoxKey {
    /// A layout for the size alone (`measure_only`).
    const MEASURED: u8 = 4;
    /// `Forced::center`.
    const CENTERED: u8 = 8;
    /// A width, a height is forced.
    const WIDTH: u8 = 16;
    const HEIGHT: u8 = 32;
}

/// What a layout of a box came to: a [`Fragment`] without floats, and the
/// boxes that were laid out for it.
#[derive(Clone, Copy)]
struct Record {
    key: BoxKey,
    /// Its node in the tree, `NO_NODE` if there is nothing in the box, or
    /// `DROPPED` if the node is gone: nothing placed the box.
    node: u32,
    boxes: u32,
    x: f32,
    width: f32,
    height: f32,
    max_content: f32,
    margin_top: Margin,
    margin_bottom: Margin,
    /// Not a number: the box has no baseline.
    baseline: f32,
}

impl Record {
    const NO_NODE: u32 = u32::MAX;
    const DROPPED: u32 = u32::MAX - 1;
}

/// The node of a fragment from here on stands for a box that is yet to be
/// laid out: the layout was taken from a record whose node was dropped. It
/// is an index into `Memo::hollow`. See `Layout::solid`.
const HOLLOW: u32 = 1 << 31;

/// A layout that is kept to make the next one of the same document from:
/// the tree, and what each layout of a box in it came to.
pub(crate) struct Retained {
    tree: FragmentTree,
    /// In the order of their keys.
    records: Box<[Record]>,
}

impl Retained {
    /// The memory it takes, in bytes.
    fn size(&self) -> usize {
        let tree = &self.tree;
        tree.nodes.len() * std::mem::size_of::<BoxNode>()
            + tree.rects.len() * std::mem::size_of::<Rect>()
            + tree.children.len() * std::mem::size_of::<Child>()
            + tree.effects.len() * std::mem::size_of::<Effects>()
            + tree.inline_layers.len() * std::mem::size_of::<InlineLayer>()
            + self.records.len() * std::mem::size_of::<Record>()
    }
}

/// The layouts of boxes that are known while a document is laid out: those
/// of the layout before, as far as the document has not changed under them,
/// and those made so far. `Layout::layout_block` takes a layout from here if
/// the same one is asked for again.
///
/// What `lay_out` makes of a box depends on nothing but:
///
/// - the box, what is in it and the styles of both. A box with a node that
///   has changed in it (`dirty`) is not taken from the layout before.
/// - its arguments, which are the key.
/// - the floats beside it (`ambient`). A box that has any is laid out anew.
/// - where the count of boxes stands, which only says where the layers in
///   the box come in tree order: the node holds differences, and the count
///   is moved on by the boxes that were laid out for the box (see `item`).
///
/// What a box does to its surroundings is all in its `Fragment`, which is
/// what a record holds: margins that collapse, the baseline, the size. A
/// box whose floats reach out of it is not recorded.
struct Memo<'a> {
    /// The records of the layout before, and which of them this one took.
    old: &'a [Record],
    used: RefCell<Vec<bool>>,
    /// For each node of the document, whether it or a node in it has
    /// changed since the layout before.
    dirty: Vec<bool>,
    /// The records of this layout.
    fresh: RefCell<HashMap<BoxKey, Record, KeyHasher>>,
    /// The boxes whose layout was taken from a record without its node.
    hollow: RefCell<Vec<(NodeId, f32, Forced)>>,
    /// For the trace: the layouts taken from records, and the boxes laid
    /// out after all because their record had no node.
    taken: Cell<usize>,
    solidified: Cell<usize>,
}

/// Hashes a [`BoxKey`]: its numbers are mixed by multiplying, which is
/// enough for keys that differ in the node, and much less work than the
/// default for a table that every box of a layout is put into.
#[derive(Clone, Copy, Default)]
struct KeyHasher(u64);

impl std::hash::Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u32(u32::from(*byte));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u32(u32::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(value)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::BuildHasher for KeyHasher {
    type Hasher = KeyHasher;

    fn build_hasher(&self) -> KeyHasher {
        KeyHasher(0)
    }
}

impl Memo<'_> {
    fn find(&self, key: &BoxKey) -> Option<Record> {
        if let Some(record) = self.fresh.borrow().get(key) {
            return Some(*record);
        }
        if self.dirty.get(key.node as usize).copied().unwrap_or(true) {
            return None;
        }
        let at = self.old.binary_search_by(|record| record.key.cmp(key)).ok()?;
        self.used.borrow_mut()[at] = true;
        Some(self.old[at])
    }
}

struct Layout<'a> {
    document: &'a Document,
    styles: &'a Styles,
    tree: RefCell<FragmentTree>,
    /// Counts the boxes laid out, for the tree order of layers.
    sequence: Cell<usize>,
    /// Counts the times a box was laid out, for the trace: more than the
    /// boxes there are, as far as parents lay their children out again.
    passes: Cell<usize>,
    /// The floats beside the block that is laid out next, for its flow to pick up.
    ambient: RefCell<Vec<FloatBox>>,
    /// The text of the `::before` and `::after` boxes, by element and
    /// whether it is `::after`.
    generated: HashMap<(usize, bool), String>,
    /// For each node of the document, which of the two it has a box of:
    /// one for `::before`, two for `::after`. Empty if no node has any.
    pseudos: Vec<u8>,
    /// The flex items laid out inside the item that is being laid out, and
    /// the max-content widths measured of them, for `Layout::item` and
    /// `Layout::item_max_content`. They are dropped when the outermost row
    /// of flex around them is done, and with the layout at the latest.
    items: RefCell<HashMap<ItemKey, Kept>>,
    measured: RefCell<HashMap<(usize, u32), f32>>,
    /// How many flex items deep the box that is being laid out is.
    nesting: Cell<usize>,
    /// For the trace: the items taken from `items` and `measured`, and the
    /// rectangles of the items in `items` now and at most.
    reused: Cell<usize>,
    kept: Cell<(usize, usize)>,
    /// The layouts of boxes that are known, if the layout is one that is
    /// retained or made from one that was.
    memo: Option<Memo<'a>>,
}

/// What a node of the box tree stands for. `::before` and `::after` have no
/// node in the document: their boxes, and the text in them, get identifiers
/// past the end of the document.
#[derive(Clone, Copy)]
enum Origin {
    Node,
    /// The box of a pseudo-element of this element; `true` for `::after`.
    Pseudo(NodeId, bool),
    /// The text in that box.
    PseudoText(NodeId, bool),
}

/// A placed float: (is left, x, width, bottom edge), in the coordinates of
/// the flow it is in.
type FloatBox = (bool, f32, f32, f32);

/// Lays out the document for a viewport and returns what to paint, back to
/// front, and the canvas background.
pub(crate) fn layout(
    document: &Document,
    styles: &Styles,
    width: f32,
    height: f32,
) -> (Vec<Rect>, Color) {
    whole(document, styles, width, height, true)
}

/// The same, for a check of another layout against it: it leaves no line
/// in the trace.
pub(crate) fn reference(
    document: &Document,
    styles: &Styles,
    width: f32,
    height: f32,
) -> Vec<Rect> {
    whole(document, styles, width, height, false).0
}

fn whole(
    document: &Document,
    styles: &Styles,
    width: f32,
    height: f32,
    traced: bool,
) -> (Vec<Rect>, Color) {
    let started = (traced && crate::style::trace()).then(std::time::Instant::now);
    let (tree, background, counts, _) = arrange(document, styles, width, height, None, None);
    let arranged = started.map(|start| start.elapsed().as_micros());
    let rects = tree.flatten();
    if let (Some(start), Some(arranged)) = (started, arranged) {
        let (passes, reused, kept) = counts;
        eprintln!(
            "style layout us={} passes={passes} reused={reused} kept={kept} arrange_us={arranged} nodes={} rects={}",
            start.elapsed().as_micros(),
            tree.nodes.len(),
            tree.rects.len(),
        );
    }
    tree.recycle();
    (rects, background)
}

/// Lays out a document that has been laid out before, and returns its
/// rectangles and what to keep for the next time.
///
/// `before`: what the last layout of the document left, if it was one of
/// these. `stale`: the nodes that have changed since, in a way a layout may
/// see. A box that none of them is in is not laid out again if the layout
/// before laid it out with the same arguments: its node is taken as it is,
/// with all that is in it.
pub(crate) fn relayout(
    document: &Document,
    styles: &Styles,
    width: f32,
    height: f32,
    before: Option<&Retained>,
    stale: &[NodeId],
) -> (Vec<Rect>, Option<Retained>) {
    let started = crate::style::trace().then(std::time::Instant::now);
    let mut dirty = vec![false; document.len()];
    for node in stale {
        let mut current = Some(*node);
        while let Some(id) = current {
            match dirty.get_mut(id.index()) {
                Some(known) if !*known => *known = true,
                _ => break,
            }
            current = document.node(id).parent;
        }
    }
    let old = before.map_or(&[][..], |before| &before.records);
    let memo = Memo {
        old,
        used: RefCell::new(vec![false; old.len()]),
        dirty,
        fresh: RefCell::default(),
        hollow: RefCell::default(),
        taken: Cell::new(0),
        solidified: Cell::new(0),
    };
    let seed = before.map(|before| &before.tree);
    let (tree, _, counts, memo) = arrange(document, styles, width, height, Some(memo), seed);
    let arranged = started.map(|start| start.elapsed().as_micros());
    let rects = tree.flatten();
    let flattened = started.map(|start| start.elapsed().as_micros());
    let solidified = memo.as_ref().map_or(0, |memo| memo.solidified.get());
    let retained = memo.and_then(|memo| retain(&tree, memo));
    let retaining = started.map(|start| start.elapsed().as_micros());
    if let (Some(start), Some(arranged), Some(flattened), Some(retaining)) =
        (started, arranged, flattened, retaining)
    {
        let (passes, reused, kept) = counts;
        let (records, size) =
            retained.as_ref().map_or((0, 0), |retained| (retained.records.len(), retained.size()));
        eprintln!(
            "style layout us={} passes={passes} reused={reused} kept={kept} arrange_us={arranged} nodes={} rects={} flatten_us={} retain_us={} solidified={solidified} records={records} retained_bytes={size}",
            start.elapsed().as_micros(),
            tree.nodes.len(),
            tree.rects.len(),
            flattened - arranged,
            retaining - flattened,
        );
    }
    tree.recycle();
    (rects, retained)
}

/// What to keep of a layout for the next one: the part of the tree that is
/// in use, and the records of this layout and of the one before that still
/// hold. A record whose node is not in use stays without it.
fn retain(tree: &FragmentTree, memo: Memo) -> Option<Retained> {
    let (packed, map) = tree.pack();
    // The tree of a document this large is not kept, as its arenas are not.
    if packed.rects.len() > SPARE_RECTS {
        return None;
    }
    let fresh = memo.fresh.into_inner();
    let used = memo.used.into_inner();
    let moved = |mut record: Record| {
        if record.node != Record::NO_NODE && record.node != Record::DROPPED {
            record.node = match map[record.node as usize] {
                NONE => Record::DROPPED,
                node => node,
            };
        }
        record
    };
    let in_use = |record: &Record| record.node != Record::NO_NODE && record.node != Record::DROPPED;
    // What becomes of each record of the layout before. One that this
    // layout took stays, unless the box was laid out after all. One that
    // it did not take is of a box that was not asked for, as it is in a box
    // that was taken whole, or was asked for with other arguments: it stays
    // if the box has not changed. (Spare: it stays without a node.)
    #[derive(Clone, Copy, PartialEq)]
    enum Fate {
        Gone,
        Stays,
        Spare,
    }
    let fates: Vec<Fate> = memo
        .old
        .iter()
        .zip(&used)
        .map(|(record, used)| match (fresh.contains_key(&record.key), used) {
            (true, _) => Fate::Gone,
            (false, true) => Fate::Stays,
            (false, false) if memo.dirty[record.key.node as usize] => Fate::Gone,
            (false, false) if in_use(&moved(*record)) => Fate::Stays,
            (false, false) => Fate::Spare,
        })
        .collect();
    // The spare ones are of layouts that were made and dropped, to measure
    // a box: they are kept for when the box around them is laid out again,
    // but not without end. Once there are more of them than twice the
    // other records, they go: the boxes are laid out when asked for.
    let count = |fate| fates.iter().filter(|known| **known == fate).count();
    let (spare, others) = (count(Fate::Spare), count(Fate::Stays) + fresh.len());
    let crowded = spare > 2 * others + 1024;
    let mut new: Vec<Record> = fresh.values().map(|record| moved(*record)).collect();
    new.sort_unstable_by_key(|record| record.key);
    // Both are in the order of their keys, and no key is in both.
    let mut records = Vec::with_capacity(others + if crowded { 0 } else { spare });
    let mut new = new.into_iter().peekable();
    for (old, fate) in memo.old.iter().zip(fates) {
        if fate == Fate::Gone || (crowded && fate == Fate::Spare) {
            continue;
        }
        while let Some(record) = new.next_if(|record| record.key < old.key) {
            records.push(record);
        }
        records.push(moved(*old));
    }
    records.extend(new);
    Some(Retained { tree: packed, records: records.into_boxed_slice() })
}

/// Lays out the document for a viewport: the tree of its boxes, the canvas
/// background, and for the trace the boxes laid out, the items reused and
/// the most rectangles kept for reuse. `seed`: the tree the records of
/// `memo` are about, which the new tree starts as.
fn arrange<'a>(
    document: &'a Document,
    styles: &'a Styles,
    width: f32,
    height: f32,
    memo: Option<Memo<'a>>,
    seed: Option<&FragmentTree>,
) -> (FragmentTree, Color, (usize, usize, usize), Option<Memo<'a>>) {
    let mut tree = FragmentTree::spare();
    if let Some(seed) = seed {
        // The nodes of the layout before keep their numbers.
        tree.nodes.extend_from_slice(&seed.nodes);
        tree.rects.extend_from_slice(&seed.rects);
        tree.children.extend_from_slice(&seed.children);
        tree.effects.extend_from_slice(&seed.effects);
        tree.inline_layers.extend_from_slice(&seed.inline_layers);
    }
    let generated: HashMap<(usize, bool), String> = styles
        .generated_text()
        .filter_map(|(node, pseudo, text)| match pseudo {
            PseudoElement::Before => Some(((node, false), text)),
            PseudoElement::After => Some(((node, true), text)),
            PseudoElement::Marker | PseudoElement::Other => None,
        })
        .collect();
    let mut pseudos = Vec::new();
    if !generated.is_empty() {
        pseudos.resize(document.len(), 0);
        for (node, after) in generated.keys() {
            if let Some(which) = pseudos.get_mut(*node) {
                *which |= 1 << u8::from(*after);
            }
        }
    }
    let layout = Layout {
        document,
        styles,
        tree: RefCell::new(tree),
        sequence: Cell::new(0),
        passes: Cell::new(0),
        ambient: RefCell::new(Vec::new()),
        generated,
        pseudos,
        items: RefCell::new(HashMap::new()),
        measured: RefCell::new(HashMap::new()),
        nesting: Cell::new(0),
        reused: Cell::new(0),
        kept: Cell::new((0, 0)),
        memo,
    };
    let Some(html) = document.child_element(Document::ROOT, "html") else {
        return (FragmentTree::default(), Color::WHITE, (0, 0, 0), None);
    };
    let root = layout.block(html, width, Forced::default());
    let mut items = Vec::new();
    let (root_x, root_y) = (root.x, root.margin_top.px());
    root.place(&layout, &mut items, root_x, root_y);
    // The viewport is the containing block of fixed boxes, and of absolute
    // boxes without a positioned ancestor (CSS 2 §10.1).
    layout.out_of_flow(html, true, width, height, 0.0, 0.0, &mut items);
    let mut counts = (layout.passes.get(), layout.reused.get(), layout.kept.get().1);
    if let Some(memo) = &layout.memo {
        counts.1 += memo.taken.get();
    }
    let mut tree = layout.tree.into_inner();
    tree.root = tree.add(items, 0, None);

    // CSS Backgrounds §2.11.1: the root's background, or else the body's, covers the canvas.
    let background = [Some(html), document.child_element(html, "body")]
        .into_iter()
        .flatten()
        .filter_map(|node| styles.get(node))
        .map(|style| style.background)
        .find(|color| color.a > 0)
        .unwrap_or(Color::WHITE);
    (tree, background, counts, layout.memo)
}

/// An attribute of an element, for the layout to make its box from. Only
/// the ones a change of which is recorded as one the layout sees
/// ([`SHOWN_ATTRIBUTES`]): a layout is kept while none of them changes.
fn shown_attribute<'a>(element: &'a Element, name: &str) -> Option<&'a str> {
    debug_assert!(SHOWN_ATTRIBUTES.contains(&name), "{name} is not among SHOWN_ATTRIBUTES");
    element.attribute(name)
}

/// In a measuring build with `KASUMI_LAYOUT_CHECK`, compares a layout that
/// was not made from nothing with the one `whole` makes of the document as
/// it is now, says whether they are the same, and gives the latter if not.
/// `how` it was made, for the verdict: kept over a change to the document,
/// or made from the layout before. The same: every rectangle, in order.
/// Without `hues`, the hue of its color is left out: a kept layout does not
/// follow it ([`Damage::Paint`]) and nothing reads it from there. The
/// variable names a file to add the verdicts to, or `stderr`.
///
/// [`Damage::Paint`]: crate::style::Damage::Paint
pub(crate) fn check(
    made: &[Rect],
    how: &str,
    hues: bool,
    whole: impl FnOnce() -> Vec<Rect>,
) -> Option<Vec<Rect>> {
    static WHERE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if !cfg!(any(debug_assertions, feature = "style-trace")) {
        return None;
    }
    let target = WHERE.get_or_init(|| std::env::var("KASUMI_LAYOUT_CHECK").unwrap_or_default());
    if target.is_empty() {
        return None;
    }
    let whole = whole();
    let same = |a: &Rect, b: &Rect| {
        let bits = |rect: &Rect| {
            [rect.x, rect.y, rect.width, rect.height, rect.ring]
                .into_iter()
                .chain(rect.radius)
                .map(f32::to_bits)
                .collect::<Vec<u32>>()
        };
        bits(a) == bits(b)
            && (a.area, a.text, a.fixed, a.layer, a.color.a)
                == (b.area, b.text, b.fixed, b.layer, b.color.a)
            && (!hues || a.color == b.color)
    };
    let difference = match made.len() == whole.len() {
        false => Some(format!("{} rectangles, not {}", made.len(), whole.len())),
        true => made
            .iter()
            .zip(&whole)
            .position(|(made, whole)| !same(made, whole))
            .map(|at| format!("rectangle {at} of {:?}", whole[at].area)),
    };
    let verdict = match &difference {
        Some(difference) => format!("layout check differs after {how}: {difference}\n"),
        None => "layout check same\n".to_owned(),
    };
    crate::style::report(target, &verdict);
    difference.map(|_| whole)
}

/// An approximation of the advance width of `text`, in pixels. The per-class
/// averages were measured in Chromium with its default fonts.
fn text_width(text: &str, style: &Style) -> f32 {
    text_advance(text, style.font_size, style.bold, style.serif, style.monospace)
}

/// The same, for text that no element holds: what a canvas measures.
pub(crate) fn text_advance(
    text: &str,
    font_size: f32,
    bold: bool,
    serif: bool,
    monospace: bool,
) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            _ if c as u32 >= 0x2e80 => 0.914,
            _ if monospace => 0.6,
            ' ' | '\u{a0}' => 0.27,
            'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|'
            | '(' | ')' => 0.3,
            'm' | 'w' | 'M' | 'W' => 0.8,
            _ if c.is_ascii_uppercase() => 0.66,
            _ if c.is_ascii() => 0.5,
            _ => 0.55,
        })
        .sum();
    let face = if serif && !monospace { 0.86 } else { 1.0 };
    em * font_size * face * if bold { 1.06 } else { 1.0 }
}

fn is_wide(c: char) -> bool {
    c as u32 >= 0x2e80
}

fn line_height(style: &Style) -> f32 {
    style.line_height.unwrap_or(style.font_size * NORMAL_LINE_HEIGHT)
}

/// The color text is painted with: glyphs cover roughly half of their band.
fn ink(style: &Style, color: Color) -> Color {
    let alpha: u16 = if !style.visible {
        0
    } else if style.bold {
        170
    } else {
        130
    };
    Color { a: (u16::from(color.a) * alpha / 255) as u8, ..color }
}

impl Layout<'_> {
    fn origin(&self, id: NodeId) -> Origin {
        let Some(extra) = id.index().checked_sub(self.document.len()) else {
            return Origin::Node;
        };
        let element = NodeId::from_index(extra / 4);
        match extra % 4 {
            0 => Origin::Pseudo(element, false),
            1 => Origin::Pseudo(element, true),
            2 => Origin::PseudoText(element, false),
            _ => Origin::PseudoText(element, true),
        }
    }

    /// The box of `::before` or `::after` of an element, if it has one.
    fn pseudo(&self, element: NodeId, after: bool) -> Option<NodeId> {
        let bit = 1 << u8::from(after);
        let has = self.pseudos.get(element.index()).is_some_and(|which| which & bit != 0);
        has.then(|| {
            NodeId::from_index(self.document.len() + element.index() * 4 + usize::from(after))
        })
    }

    fn style(&self, id: NodeId) -> Option<&Style> {
        match self.origin(id) {
            Origin::Node => self.styles.get(id),
            Origin::Pseudo(element, after) => {
                let pseudo = if after { PseudoElement::After } else { PseudoElement::Before };
                self.styles.generated(element, pseudo).map(|generated| &generated.style)
            }
            Origin::PseudoText(..) => None,
        }
    }

    fn element(&self, id: NodeId) -> Option<&Element> {
        match self.origin(id) {
            Origin::Node => self.document.element(id),
            _ => None,
        }
    }

    /// Whether the node makes a box of its own: an element or a pseudo-element.
    fn is_box(&self, id: NodeId) -> bool {
        self.element(id).is_some() || matches!(self.origin(id), Origin::Pseudo(..))
    }

    /// The text of a text node, or of the text in a pseudo-element.
    fn text(&self, id: NodeId) -> Option<&str> {
        match self.origin(id) {
            Origin::Node => match &self.document.node(id).data {
                NodeData::Text(text) => Some(text),
                _ => None,
            },
            Origin::PseudoText(element, after) => {
                self.generated.get(&(element.index(), after)).map(String::as_str)
            }
            Origin::Pseudo(..) => None,
        }
    }

    /// The element that text or a generated box belongs to.
    fn owner(&self, id: NodeId) -> Option<NodeId> {
        match self.origin(id) {
            Origin::Node => match self.document.node(id).data {
                NodeData::Text(_) => self.document.node(id).parent,
                _ => None,
            },
            Origin::Pseudo(element, _) | Origin::PseudoText(element, _) => Some(element),
        }
    }

    /// The children in the box tree: those of the document between the
    /// boxes of `::before` and `::after`.
    fn tree_children(&self, id: NodeId) -> Vec<NodeId> {
        match self.origin(id) {
            Origin::Node => {
                let mut children = Vec::new();
                children.extend(self.pseudo(id, false));
                children.extend(&self.document.node(id).children);
                children.extend(self.pseudo(id, true));
                children
            }
            Origin::Pseudo(..) => {
                let text = NodeId::from_index(id.index() + 2);
                self.text(text).filter(|text| !text.is_empty()).map(|_| text).into_iter().collect()
            }
            Origin::PseudoText(..) => Vec::new(),
        }
    }

    /// The children that generate in-flow boxes, with `display: contents` flattened.
    fn box_children(&self, id: NodeId, output: &mut Vec<NodeId>) {
        for child in self.tree_children(id) {
            match (self.text(child), self.style(child)) {
                (Some(_), _) => output.push(child),
                (None, Some(style)) => match style.display {
                    Display::None => {}
                    _ if matches!(style.position, Position::Absolute | Position::Fixed) => {}
                    Display::Contents => self.box_children(child, output),
                    _ => output.push(child),
                },
                _ => {}
            }
        }
    }

    fn children(&self, id: NodeId) -> Vec<NodeId> {
        let mut children = Vec::new();
        self.box_children(id, &mut children);
        children
    }

    fn is_inline_level(&self, id: NodeId) -> bool {
        match self.text(id) {
            Some(_) => true,
            None => self
                .style(id)
                .is_some_and(|style| style.display.is_inline_level() && style.float == Float::None),
        }
    }

    fn is_blank_text(&self, id: NodeId) -> bool {
        self.text(id)
            .is_some_and(|text| text.trim_matches(|c: char| c.is_ascii_whitespace()).is_empty())
    }

    /// Lays out a box as a block whose width fits its content (CSS 2 §10.3.5),
    /// unless its width is given.
    fn fit(&self, id: NodeId, available: f32, height: Option<f32>) -> Fragment {
        let fragment = self.block(id, available, Forced { height, ..Forced::default() });
        let auto = self
            .style(id)
            .is_some_and(|style| style.width == Size::Auto && style.inner != Inner::Table);
        let margins = fragment.max_content - 0.0;
        let wanted = (margins - self.horizontal_margins(id, available)).min(fragment.width);
        if auto && wanted < fragment.width - 0.5 {
            return self.block(
                id,
                available,
                Forced { width: Some(wanted.max(0.0)), height, center: false },
            );
        }
        fragment
    }

    fn horizontal_margins(&self, id: NodeId, available: f32) -> f32 {
        self.style(id).map_or(0.0, |style| {
            style.margin[LEFT].resolve(available) + style.margin[RIGHT].resolve(available)
        })
    }

    /// Lays out a box whose containing block is `available` wide.
    fn block(&self, id: NodeId, available: f32, forced: Forced) -> Fragment {
        self.layout_block(id, available, forced, false)
    }

    /// Lays out a box, or takes what is known of its layout: what
    /// `lay_out` makes of a box depends on nothing but the box and what is
    /// in it, the arguments, and the floats beside it (see [`Memo`]).
    fn layout_block(
        &self,
        id: NodeId,
        available: f32,
        forced: Forced,
        measure_only: bool,
    ) -> Fragment {
        let Some(memo) = &self.memo else {
            return self.lay_out(id, available, forced, measure_only);
        };
        // A box with floats beside it is laid out anew: they are not in the key.
        let key = match self.ambient.borrow().is_empty() {
            true => self.box_key(id, available, forced, measure_only),
            false => None,
        };
        let Some(key) = key else {
            return self.lay_out(id, available, forced, measure_only);
        };
        let order = self.sequence.get();
        if let Some(record) = memo.find(&key) {
            // As in `item`: the count moves on as if the box had been laid out here.
            self.sequence.set(order + record.boxes as usize);
            memo.taken.set(memo.taken.get() + 1);
            let node = match record.node {
                Record::NO_NODE => None,
                Record::DROPPED => {
                    let mut hollow = memo.hollow.borrow_mut();
                    hollow.push((id, available, forced));
                    Some(HOLLOW + hollow.len() as u32 - 1)
                }
                node => Some(node),
            };
            return Fragment {
                node,
                order,
                x: record.x,
                width: record.width,
                height: record.height,
                max_content: record.max_content,
                margin_top: record.margin_top,
                margin_bottom: record.margin_bottom,
                baseline: (!record.baseline.is_nan()).then_some(record.baseline),
                floats: Vec::new(),
            };
        }
        let fragment = self.lay_out(id, available, forced, measure_only);
        self.record(key, &fragment, self.sequence.get() - order);
        fragment
    }

    /// The key of a layout of a box with no floats beside it.
    fn box_key(
        &self,
        id: NodeId,
        available: f32,
        forced: Forced,
        measure_only: bool,
    ) -> Option<BoxKey> {
        // The box of a pseudo-element goes by its element: its own number
        // changes with the number of nodes in the document.
        let (node, kind) = match self.origin(id) {
            Origin::Node => (id, 0),
            Origin::Pseudo(element, after) => (element, 1 + u8::from(after)),
            Origin::PseudoText(..) => return None,
        };
        let flags = kind
            | if measure_only { BoxKey::MEASURED } else { 0 }
            | if forced.center { BoxKey::CENTERED } else { 0 }
            | if forced.width.is_some() { BoxKey::WIDTH } else { 0 }
            | if forced.height.is_some() { BoxKey::HEIGHT } else { 0 };
        Some(BoxKey {
            node: node.index() as u32,
            flags,
            available: available.to_bits(),
            width: forced.width.map_or(0, f32::to_bits),
            height: forced.height.map_or(0, f32::to_bits),
        })
    }

    /// Notes what a layout of a box came to, for the next time it is asked
    /// for. Not of a box whose floats reach out of it: they are placed in
    /// the coordinates of the flow around it.
    fn record(&self, key: BoxKey, fragment: &Fragment, boxes: usize) {
        let Some(memo) = &self.memo else { return };
        if !fragment.floats.is_empty() {
            return;
        }
        let record = Record {
            key,
            node: fragment.node.unwrap_or(Record::NO_NODE),
            boxes: boxes as u32,
            x: fragment.x,
            width: fragment.width,
            height: fragment.height,
            max_content: fragment.max_content,
            margin_top: fragment.margin_top,
            margin_bottom: fragment.margin_bottom,
            baseline: fragment.baseline.unwrap_or(f32::NAN),
        };
        memo.fresh.borrow_mut().insert(key, record);
    }

    /// The node of a laid-out box, to place it. If the layout was taken
    /// from a record whose node was dropped, because nothing placed it the
    /// last time, the box is laid out now, with the count of boxes where it
    /// stood when the record was taken: the same layout, in the same order.
    fn solid(&self, fragment: &Fragment) -> Option<u32> {
        let node = fragment.node?;
        let Some(pending) = node.checked_sub(HOLLOW) else { return Some(node) };
        let memo = self.memo.as_ref()?;
        let (id, available, forced) = memo.hollow.borrow()[pending as usize];
        let key = self.box_key(id, available, forced, false)?;
        // Another use of the same record may have made it already.
        let made = memo.fresh.borrow().get(&key).map(|record| record.node);
        if let Some(node) = made {
            return (node != Record::NO_NODE).then_some(node);
        }
        let resume = self.sequence.replace(fragment.order);
        let solid = self.lay_out(id, available, forced, false);
        self.record(key, &solid, self.sequence.get() - fragment.order);
        self.sequence.set(resume);
        memo.solidified.set(memo.solidified.get() + 1);
        solid.node
    }

    fn lay_out(&self, id: NodeId, available: f32, forced: Forced, measure_only: bool) -> Fragment {
        let ambient = std::mem::take(&mut *self.ambient.borrow_mut());
        let Some(style) = self.style(id) else { return Fragment::default() };
        let order = self.sequence.get();
        self.sequence.set(order + 1);
        self.passes.set(self.passes.get() + 1);
        let element = self.element(id);
        let name = element.map_or("", |element| element.name.as_str());
        let padding = style.padding.map(|size| size.resolve(available));
        let border = style.border;
        let edges = padding[LEFT] + padding[RIGHT] + border[LEFT] + border[RIGHT];
        let top_edge = border[TOP] + padding[TOP];
        let bottom_edge = border[BOTTOM] + padding[BOTTOM];
        let outer = |size: f32, extra: f32| if style.border_box { size } else { size + extra };

        // CSS 2 §10.3.3: width, then the margins take up the rest.
        let margin_left = style.margin[LEFT].resolve(available);
        let margin_right = style.margin[RIGHT].resolve(available);
        let specified = style.width.resolve_or(available).map(|width| outer(width, edges));
        let mut width = forced
            .width
            .or(specified)
            .unwrap_or((available - margin_left - margin_right).max(edges));
        if forced.width.is_none() {
            if let Some(max) = style.max_width.resolve_or(available) {
                width = width.min(outer(max, edges));
            }
            if let Some(min) = style.min_width.resolve_or(available) {
                width = width.max(outer(min, edges));
            }
        }
        let specified_height =
            style.height.resolve_or(0.0).map(|height| outer(height, top_edge + bottom_edge));
        let limit_height = |height: f32| {
            let height = style
                .max_height
                .resolve_or(0.0)
                .map_or(height, |max| height.min(outer(max, top_edge + bottom_edge)));
            style
                .min_height
                .resolve_or(0.0)
                .map_or(height, |min| height.max(outer(min, top_edge + bottom_edge)))
        };
        let given_height = forced.height.or(specified_height.map(limit_height));

        let mut fragment = Fragment {
            order,
            margin_top: Margin::of(style.margin[TOP].resolve(available)),
            margin_bottom: Margin::of(style.margin[BOTTOM].resolve(available)),
            ..Fragment::default()
        };

        // The children, relative to the content box.
        let mut content = Vec::new();
        let content_width = (width - edges).max(0.0);
        let content_height;
        let mut max_content;
        match style.inner {
            Inner::Flex => {
                let inner = |height: f32| (height - top_edge - bottom_edge).max(0.0);
                let mut inner_height = given_height.map(inner);
                // A column that is shorter than its `min-height` has that
                // much room to share out among its items.
                if style.flex_column && inner_height.is_none() {
                    let min = style.min_height.resolve_or(0.0);
                    inner_height = min.map(|min| inner(outer(min, top_edge + bottom_edge)));
                }
                (content_height, max_content) =
                    self.flex(id, style, content_width, inner_height, &mut content);
            }
            Inner::Grid => {
                let inner_height =
                    given_height.map(|height| (height - top_edge - bottom_edge).max(0.0));
                (content_height, max_content) =
                    self.grid(id, style, content_width, inner_height, &mut content);
            }
            Inner::Table => {
                let auto = forced.width.is_none() && specified.is_none();
                let used;
                (content_height, used) = self.table(id, style, content_width, auto, &mut content);
                max_content = used;
                if auto {
                    width = used + edges;
                }
            }
            _ => {
                // CSS 2 §8.3.1: the margins of the first and last child
                // adjoin those of the box, unless something is between
                // them or the box is a formatting context of its own.
                let own_context = style.clips
                    || style.float != Float::None
                    || style.display == Display::InlineBlock
                    || matches!(style.position, Position::Absolute | Position::Fixed);
                let flow = self.flow(
                    id,
                    style,
                    content_width,
                    top_edge == 0.0 && !own_context,
                    bottom_edge == 0.0 && given_height.is_none() && !own_context,
                    ambient,
                );
                fragment.baseline = flow.baseline.filter(|_| !style.clips);
                let outside = |side: usize| {
                    style.margin[side].resolve(available) + border[side] + padding[side]
                };
                fragment.floats = flow
                    .floats
                    .iter()
                    .map(|float| {
                        let side = if float.0 { LEFT } else { RIGHT };
                        (float.0, 0.0, float.2 + outside(side), float.3 + top_edge)
                    })
                    .collect();
                content = flow.items;
                content_height = flow.height;
                max_content = flow.max_content;
                fragment.margin_top = fragment.margin_top.join(flow.margin_top);
                fragment.margin_bottom = fragment.margin_bottom.join(flow.margin_bottom);
            }
        }
        if let Some(specified) = specified {
            max_content = specified - edges;
        }
        let natural = limit_height(content_height + top_edge + bottom_edge);
        let height = given_height.unwrap_or(natural);
        // A table cell places its content by its vertical-align (CSS 2 §17.5.3).
        let shift = match style.vertical_align {
            _ if !forced.center => 0.0,
            VerticalAlign::Middle => ((height - natural) / 2.0).max(0.0),
            VerticalAlign::Bottom => (height - natural).max(0.0),
            _ => 0.0,
        };
        fragment.baseline = fragment.baseline.map(|baseline| baseline + top_edge + shift);
        // A text control has its text in the middle.
        let text_control = matches!(name, "input" | "select" | "textarea")
            && !matches!(
                element
                    .and_then(|e| shown_attribute(e, "type"))
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "checkbox" | "radio" | "range" | "color" | "file" | "image"
            );
        if text_control {
            fragment.baseline = Some(height / 2.0 + style.font_size * 0.3);
        }

        // CSS 2 §10.3.3: auto margins center the box or push it to one side.
        let free = (available - width - margin_left - margin_right).max(0.0);
        fragment.x = match (style.margin[LEFT], style.margin[RIGHT]) {
            _ if forced.width.is_some() => margin_left,
            (Size::Auto, Size::Auto) => free / 2.0,
            (Size::Auto, _) => free,
            _ => margin_left,
        };
        fragment.width = width;
        fragment.height = height;
        fragment.max_content = max_content + edges + margin_left + margin_right;

        // The first two table passes only need dimensions.
        if measure_only {
            return fragment;
        }

        // A positioned box is the containing block of its absolute descendants:
        // its padding box (CSS 2 §10.1).
        let mut positioned = Vec::new();
        if style.position != Position::Static {
            let (cb_width, cb_height) =
                (width - border[LEFT] - border[RIGHT], height - border[TOP] - border[BOTTOM]);
            self.out_of_flow(
                id,
                false,
                cb_width,
                cb_height,
                border[LEFT],
                border[TOP],
                &mut positioned,
            );
        }
        // What is at a point of generated content is its element.
        let area = self.owner(id).unwrap_or(id);
        let mut tree = self.tree.borrow_mut();
        let start = tree.open();
        let rects = &mut tree.rects;

        // CSS Backgrounds §5.5: radii that do not fit are scaled down together.
        let mut radius = style.radius.map(|radius| radius.resolve(width.min(height)).max(0.0));
        let widest = (radius[0] + radius[1]).max(radius[2] + radius[3]);
        let tallest = (radius[0] + radius[3]).max(radius[1] + radius[2]);
        let fit = (width / widest.max(1e-6)).min(height / tallest.max(1e-6)).min(1.0);
        radius.iter_mut().for_each(|radius| *radius *= fit);
        let rounded = radius.iter().any(|radius| *radius > 0.5);
        if style.visible {
            if let Some(shadow) = style.shadow.filter(|shadow| shadow.color.a > 0) {
                // A blurred shadow fades out over the blur radius, half of it
                // inside the edge of the sharp shadow and half outside.
                let steps = if shadow.blur > 0.0 { 4 } else { 1 };
                for step in 0..steps {
                    let grow = shadow.spread + shadow.blur * (step as f32 / 3.0 - 0.5);
                    let alpha = (f32::from(shadow.color.a) / steps as f32) as u8;
                    rects.push(Rect {
                        x: shadow.x - grow,
                        y: shadow.y - grow,
                        width: width + 2.0 * grow,
                        height: height + 2.0 * grow,
                        color: Color { a: alpha, ..shadow.color },
                        radius: radius.map(|radius| (radius + grow).max(0.0)),
                        ..Rect::BLANK
                    });
                }
            }
            rects.push(Rect::area(area, 0.0, 0.0, width, height));
            if style.background.a > 0 && name != "html" && name != "body" {
                rects.push(Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                    color: style.background,
                    radius,
                    ..Rect::BLANK
                });
            }
            let color = |side: usize| {
                let color = style.border_color[side].unwrap_or(style.color);
                Color { a: (f32::from(color.a) * style.border_ink[side]) as u8, ..color }
            };
            // An even border around rounded corners is drawn as a ring.
            let even =
                rounded && (1..4).all(|side| border[side] == border[0] && color(side) == color(0));
            if even && border[0] > 0.0 {
                rects.push(Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                    color: color(0),
                    radius,
                    ring: border[0],
                    ..Rect::BLANK
                });
            }
            let straight = !even;
            for (side, rect) in [
                (TOP, (0.0, 0.0, width, border[TOP])),
                (BOTTOM, (0.0, height - border[BOTTOM], width, border[BOTTOM])),
                (LEFT, (0.0, 0.0, border[LEFT], height)),
                (RIGHT, (width - border[RIGHT], 0.0, border[RIGHT], height)),
            ] {
                if border[side] > 0.0 && straight {
                    rects.push(Rect {
                        x: rect.0,
                        y: rect.1,
                        width: rect.2,
                        height: rect.3,
                        color: color(side),
                        area: None,
                        ..Rect::BLANK
                    });
                }
            }
            if style.display == Display::ListItem && style.list_style != ListStyle::None {
                // The marker sits in the padding of the list, beside the first line.
                let size = style.font_size * 0.35;
                let numbered = !matches!(
                    style.list_style,
                    ListStyle::Disc | ListStyle::Circle | ListStyle::Square
                );
                let marker_width = if numbered { style.font_size * 0.8 } else { size };
                rects.push(Rect {
                    x: -style.font_size * 0.6 - marker_width,
                    y: top_edge + (line_height(style) - size) / 2.0,
                    width: marker_width,
                    height: size,
                    color: Color { a: 200, ..style.color },
                    area: None,
                    ..Rect::BLANK
                });
            }
            if let Some(element) = element {
                self.control(element, style, width, height, rects);
            }
        }
        for item in content {
            let item = match item {
                Item::Rect(mut rect) => {
                    rect.x += border[LEFT] + padding[LEFT];
                    rect.y += top_edge + shift;
                    Item::Rect(rect)
                }
                Item::Child(child) => Item::Child(Child { content: true, ..child }),
            };
            tree.push(start, item);
        }
        for item in positioned {
            tree.push(start, item);
        }

        // CSS 2 §9.4.3: a relatively positioned box is offset from where it
        // would have been, with all that is in it.
        let moved = (style.position == Position::Relative).then(|| {
            let dx = style.inset[LEFT]
                .resolve_or(available)
                .or(style.inset[RIGHT].resolve_or(available).map(|v| -v));
            let dy = style.inset[TOP]
                .resolve_or(0.0)
                .or(style.inset[BOTTOM].resolve_or(0.0).map(|v| -v));
            (dx.unwrap_or(0.0), dy.unwrap_or(0.0))
        });
        // CSS 2 §9.9.1: a positioned box is a layer of its own, and with a
        // z-index a stacking context; so is a translucent box (CSS Color §3.2).
        let is_positioned = style.position != Position::Static;
        let stacking = (is_positioned || style.opacity < 1.0).then(|| {
            let z = style.z_index.filter(|_| is_positioned);
            Stacking { z: z.unwrap_or(0), context: z.is_some() || style.opacity < 1.0 }
        });
        let effects = (moved.is_some() || style.opacity < 1.0 || stacking.is_some())
            .then_some(Effects { shift: moved, opacity: style.opacity, stacking, ..Effects::NONE });
        let origin = (border[LEFT] + padding[LEFT], top_edge + shift);
        fragment.node = tree.close(start, order, origin, effects);
        fragment
    }

    /// Lays out the absolutely positioned descendants whose containing block is
    /// the box of `id`, `width` by `height`, at (`left`, `top`) in `rects`' coordinates.
    #[allow(clippy::too_many_arguments)]
    fn out_of_flow(
        &self,
        id: NodeId,
        viewport: bool,
        width: f32,
        height: f32,
        left: f32,
        top: f32,
        items: &mut Vec<Item>,
    ) {
        let mut boxes = Vec::new();
        self.positioned_descendants(id, viewport, false, &mut boxes);
        for node in boxes {
            let Some(style) = self.style(node) else { continue };
            let inset: Vec<Option<f32>> = (0..4)
                .map(|side| {
                    style.inset[side].resolve_or(if side % 2 == 0 { height } else { width })
                })
                .collect();
            let element = self.element(node);
            let intrinsic = element.and_then(|element| self.intrinsic_size(node, element, style));
            let padding = style.padding.map(|size| size.resolve(width));
            let across = style.border[LEFT] + style.border[RIGHT] + padding[LEFT] + padding[RIGHT];
            let along = style.border[TOP] + style.border[BOTTOM] + padding[TOP] + padding[BOTTOM];
            let outer = |size: f32, extra: f32| if style.border_box { size } else { size + extra };
            // Auto margins are zero unless they take up the room that is left.
            let margin = style.margin.map(|size| size.resolve(width));

            // CSS 2 §10.3.7: with both sides and no width, the box fills the gap.
            // §10.3.8: a replaced element keeps its own width.
            let forced_width = match (intrinsic, inset[LEFT], inset[RIGHT], style.width) {
                (Some((own, _)), _, _, Size::Auto) => Some(own + across),
                (None, Some(l), Some(r), Size::Auto) => {
                    Some((width - l - r - margin[LEFT] - margin[RIGHT]).max(0.0))
                }
                _ => None,
            };
            // CSS 2 §10.6.4: with both sides and no height, the box fills the gap.
            // §10.6.5: a replaced element keeps its own height. §10.5, §10.7:
            // percentages are of the height of the containing block.
            let limit = |border_box: f32| {
                let border_box = style
                    .max_height
                    .resolve_or(height)
                    .map_or(border_box, |max| border_box.min(outer(max, along)));
                style
                    .min_height
                    .resolve_or(height)
                    .map_or(border_box, |min| border_box.max(outer(min, along)))
                    .max(along)
            };
            let forced_height = match (style.height.resolve_or(height), inset[TOP], inset[BOTTOM]) {
                (Some(given), _, _) => Some(limit(outer(given, along))),
                (None, _, _) if intrinsic.is_some() => intrinsic.map(|(_, own)| limit(own + along)),
                (None, Some(t), Some(b)) => {
                    Some(limit(height - t - b - margin[TOP] - margin[BOTTOM]))
                }
                _ => None,
            };
            let mut fragment = match forced_width {
                Some(_) => {
                    let forced =
                        Forced { width: forced_width, height: forced_height, center: false };
                    self.block(node, width, forced)
                }
                None => self.fit(node, width, forced_height),
            };
            if intrinsic.is_some() && element.is_some_and(|element| element.name == "img") {
                self.image_placeholder(style, &mut fragment);
            }
            // With both sides and a size, auto margins share what is left
            // (CSS 2 §10.3.7, §10.6.4). Otherwise they are zero.
            let share = |start: usize, end: usize, free: f32, centered: f32| match (
                style.margin[start],
                style.margin[end],
            ) {
                (Size::Auto, Size::Auto) => centered,
                (Size::Auto, _) => free,
                _ => margin[start],
            };
            let x = match (inset[LEFT], inset[RIGHT]) {
                (Some(l), Some(r)) => {
                    let free = width - l - r - fragment.width - margin[LEFT] - margin[RIGHT];
                    // Too wide to center: it starts at the left.
                    l + share(LEFT, RIGHT, free, (free / 2.0).max(0.0))
                }
                (Some(l), None) => l + margin[LEFT],
                (None, Some(r)) => width - r - fragment.width - margin[RIGHT],
                (None, None) => fragment.x,
            };
            let y = match (inset[TOP], inset[BOTTOM]) {
                (Some(t), Some(b)) => {
                    let free = height - t - b - fragment.height - margin[TOP] - margin[BOTTOM];
                    t + share(TOP, BOTTOM, free, free / 2.0)
                }
                (Some(t), None) => t + fragment.margin_top.px(),
                (None, Some(b)) => height - b - fragment.height - fragment.margin_bottom.px(),
                (None, None) => fragment.margin_top.px(),
            };
            let placed = items.len();
            fragment.place(self, items, left + x, top + y);
            if style.position == Position::Fixed
                && let Some(Item::Child(child)) = items.get_mut(placed)
            {
                child.fixed = true;
            }
        }
    }

    /// Collects absolute boxes (and fixed ones, for the viewport) that are not
    /// claimed by a positioned box in between.
    fn positioned_descendants(
        &self,
        id: NodeId,
        viewport: bool,
        claimed: bool,
        output: &mut Vec<NodeId>,
    ) {
        // The children in the box tree, as `tree_children` gives them,
        // without a list of them: this goes over the whole document for
        // the viewport, in every layout.
        if !matches!(self.origin(id), Origin::Node) {
            return;
        }
        let (before, after) = (self.pseudo(id, false), self.pseudo(id, true));
        let children = &self.document.node(id).children;
        for child in before.iter().chain(children).chain(after.iter()) {
            let Some(style) = self.style(*child) else { continue };
            if style.display == Display::None {
                continue;
            }
            match style.position {
                Position::Fixed if viewport => output.push(*child),
                Position::Absolute if !claimed => output.push(*child),
                _ => {}
            }
            // A positioned child claims the absolute boxes below it; fixed ones
            // below it still belong to the viewport.
            let claimed = claimed || style.position != Position::Static;
            if !claimed || viewport {
                self.positioned_descendants(*child, viewport, claimed, output);
            }
        }
    }

    /// Block flow (CSS 2 §9.4.1): block-level children stacked vertically, with
    /// inline-level runs wrapped in anonymous blocks.
    fn flow(
        &self,
        id: NodeId,
        style: &Style,
        width: f32,
        open_top: bool,
        open_bottom: bool,
        outer_floats: Vec<FloatBox>,
    ) -> Flow {
        let mut flow = Flow::default();
        let mut cursor = 0.0f32;
        // The bottom margin of the previous block child, waiting to collapse.
        let mut pending = Margin::default();
        let mut first = true;
        // Floats placed so far: (is left, x, width, bottom).
        // They start with the floats of the blocks around this one that reach into it.
        let outer_count = outer_floats.len();
        let mut floats: Vec<FloatBox> = outer_floats;
        let inset = |floats: &[(bool, f32, f32, f32)], left: bool, y: f32| -> f32 {
            floats.iter().filter(|f| f.0 == left && f.3 > y).map(|f| f.2).sum()
        };

        let mut float_items: Vec<Item> = Vec::new();
        let children = self.children(id);
        let mut index = 0;
        while index < children.len() {
            let child = children[index];
            let child_style = self.style(child);
            if let Some(float) =
                child_style.map(|style| style.float).filter(|float| *float != Float::None)
            {
                // Simplified CSS 2 §9.5.1: the float goes to its side at the
                // current position, next to earlier floats that are still alongside.
                index += 1;
                let fragment = self.fit(child, width, None);
                let mut y = cursor + pending.px();
                let outer_width = fragment.max_content.min(width).max(fragment.width);
                let left = float == Float::Left;
                // A float that does not fit beside the earlier ones goes
                // below the one of them that ends first.
                while inset(&floats, true, y) + inset(&floats, false, y) + outer_width > width + 0.5
                {
                    let next = floats.iter().map(|f| f.3).filter(|bottom| *bottom > y);
                    match next.reduce(f32::min) {
                        Some(bottom) => y = bottom,
                        None => break,
                    }
                }
                let x = if left {
                    inset(&floats, true, y) + fragment.x
                } else {
                    width - inset(&floats, false, y) - outer_width + fragment.x
                };
                floats.push((
                    left,
                    x,
                    outer_width,
                    y + fragment.margin_top.px() + fragment.height + fragment.margin_bottom.px(),
                ));
                flow.max_content += outer_width;
                let top = y + fragment.margin_top.px();
                // CSS 2 Appendix E: floats are painted over the backgrounds
                // of the blocks in the flow.
                fragment.place(self, &mut float_items, x, top);
                continue;
            }
            if self.is_inline_level(child) {
                // Consecutive inline-level children share an anonymous block.
                let end = (index..children.len())
                    .find(|i| !self.is_inline_level(children[*i]))
                    .unwrap_or(children.len());
                let start = cursor + pending.px();
                let bands: Vec<Band> = floats
                    .iter()
                    .filter(|f| f.3 > start)
                    .map(|f| {
                        (f.3 - start, if f.0 { f.2 } else { 0.0 }, if f.0 { 0.0 } else { f.2 })
                    })
                    .collect();
                let lines = self.inline(&children[index..end], style, width, &bands);
                index = end;
                if lines.height > 0.0 {
                    cursor = start;
                    pending = Margin::default();
                    first = false;
                    flow.max_content = flow.max_content.max(lines.max_content);
                    let height = lines.height;
                    flow.baseline = lines.baseline.map(|baseline| cursor + baseline);
                    lines.place(self, &mut flow.items, 0.0, cursor);
                    cursor += height;
                }
                continue;
            }
            index += 1;
            if child_style.is_some_and(|style| style.clear) {
                let below = floats.iter().map(|f| f.3).fold(0.0, f32::max);
                if below > cursor + pending.px() {
                    cursor = below;
                    pending = Margin::default();
                }
            }
            // CSS 2 §9.5: the lines of a block beside a float are shortened,
            // however deep they are, unless the block is a formatting context
            // of its own. Its flow is told where the floats are, in its coordinates.
            if let Some(child_style) = child_style.filter(|child_style| {
                !floats.is_empty()
                    && child_style.inner == Inner::Flow
                    && !child_style.clips
                    && child_style.position != Position::Absolute
                    && child_style.position != Position::Fixed
            }) {
                let edge = |side: usize| {
                    child_style.margin[side].resolve(width)
                        + child_style.border[side]
                        + child_style.padding[side].resolve(width)
                };
                let top = cursor
                    + pending.join(Margin::of(child_style.margin[TOP].resolve(width))).px()
                    + child_style.border[TOP]
                    + child_style.padding[TOP].resolve(width);
                *self.ambient.borrow_mut() = floats
                    .iter()
                    .filter(|float| float.3 > top)
                    .map(|float| {
                        let side = if float.0 { LEFT } else { RIGHT };
                        (float.0, 0.0, (float.2 - edge(side)).max(0.0), float.3 - top)
                    })
                    .collect();
            }
            // CSS 2 §9.5: a block that is a formatting context of its own
            // does not overlap floats: it is narrowed to fit beside them, or
            // goes below them if it cannot.
            let top = cursor + pending.px();
            let beside = (inset(&floats, true, top), inset(&floats, false, top));
            let own_context = child_style
                .is_some_and(|child_style| child_style.clips || child_style.inner != Inner::Flow);
            let mut fragment = None;
            let mut offset = 0.0;
            if own_context && beside.0 + beside.1 > 0.0 {
                let narrowed = self.block(child, width - beside.0 - beside.1, Forced::default());
                let needed = narrowed.x + narrowed.width;
                if needed <= width - beside.0 - beside.1 + 0.5 {
                    offset = beside.0;
                    fragment = Some(narrowed);
                } else {
                    cursor = floats.iter().map(|f| f.3).fold(cursor, f32::max);
                    pending = Margin::default();
                }
            }
            let fragment = fragment.unwrap_or_else(|| self.block(child, width, Forced::default()));
            self.ambient.borrow_mut().clear();
            // CSS 2 §8.3.1: the margins of a box without height, borders or
            // padding adjoin each other: they collapse through it, together
            // with the margins before and after.
            let through = fragment.height == 0.0
                && self.style(child).is_some_and(|style| {
                    let none = |size: Size| matches!(size, Size::Auto | Size::Px(0.0));
                    none(style.height)
                        && none(style.min_height)
                        && !style.clips
                        && style.inner == Inner::Flow
                        && style.border[TOP] + style.border[BOTTOM] == 0.0
                        && style.padding[TOP].resolve(width) + style.padding[BOTTOM].resolve(width)
                            == 0.0
                });
            if through {
                let before = pending;
                let own = fragment.margin_top.join(fragment.margin_bottom);
                if first && open_top {
                    flow.margin_top = flow.margin_top.join(own);
                } else {
                    pending = pending.join(own);
                }
                flow.max_content = flow.max_content.max(fragment.max_content);
                // It is where it would be with a border below it: after
                // the margins before it and its own top margin.
                let before = match first && open_top {
                    true => 0.0,
                    false => before.join(fragment.margin_top).px(),
                };
                let x = fragment.x + offset;
                let top = cursor + before;
                floats.extend(fragment.floats.iter().map(|f| (f.0, f.1, f.2, f.3 + top)));
                fragment.place(self, &mut flow.items, x, top);
                continue;
            }
            // Adjoining vertical margins collapse into one.
            if first && open_top {
                flow.margin_top = flow.margin_top.join(fragment.margin_top);
            } else {
                cursor += pending.join(fragment.margin_top).px();
            }
            first = false;
            pending = fragment.margin_bottom;
            flow.max_content = flow.max_content.max(fragment.max_content);
            let (x, height) = (fragment.x + offset, fragment.height);
            if let Some(baseline) = fragment.baseline {
                flow.baseline = Some(cursor + baseline);
            }
            floats.extend(fragment.floats.iter().map(|f| (f.0, f.1, f.2, f.3 + cursor)));
            fragment.place(self, &mut flow.items, x, cursor);
            cursor += height;
        }

        if open_bottom && !first {
            flow.margin_bottom = pending;
        } else {
            cursor += pending.px();
        }
        // A box that establishes a formatting context grows to contain its floats (CSS 2 §10.6.7).
        let contains_floats = style.clips
            || style.float != Float::None
            || style.display == Display::InlineBlock
            || matches!(style.position, Position::Absolute | Position::Fixed);
        if contains_floats {
            cursor = floats[outer_count..].iter().map(|f| f.3).fold(cursor, f32::max);
        } else {
            // Those that reach below the box are beside what follows it.
            flow.floats = floats[outer_count..].iter().filter(|f| f.3 > cursor).copied().collect();
        }
        flow.items.append(&mut float_items);
        flow.height = cursor;
        flow
    }

    /// Lays out a run of inline-level nodes into line boxes `width` wide
    /// (CSS 2 §9.4.2), shortened beside the floats in `bands`.
    fn inline(&self, nodes: &[NodeId], container: &Style, width: f32, bands: &[Band]) -> Fragment {
        let order = self.sequence.get();
        let mut items = Vec::new();
        let mut layers = Vec::new();
        for node in nodes {
            self.inline_items(*node, container, width, &mut items, &mut layers);
        }
        // Spaces at the end of the run do not take up room.
        while matches!(items.last(), Some(Inline::Space { .. })) {
            items.pop();
        }
        let insets = |y: f32| -> (f32, f32) {
            bands
                .iter()
                .filter(|band| band.0 > y)
                .fold((0.0, 0.0), |sum, band| (sum.0 + band.1, sum.1 + band.2))
        };

        let mut fragment = Fragment { order, ..Fragment::default() };
        // What is painted of the lines, from the top left of the first.
        let mut painted_items: Vec<Item> = Vec::new();
        let mut line: Vec<(f32, Inline)> = Vec::new();
        let mut line_width = 0.0f32;
        // The inline boxes that are open where a line starts: what to paint,
        // where the content starts in the line, and whether the box starts
        // in this line.
        let mut open: Vec<(BoxPaint, f32, bool)> = Vec::new();
        let mut finish = |line: &mut Vec<(f32, Inline)>,
                          line_width: &mut f32,
                          fragment: &mut Fragment,
                          output: &mut Vec<Item>| {
            while matches!(line.last(), Some((_, Inline::Space { .. }))) {
                if let Some((start, _)) = line.pop() {
                    *line_width = start;
                }
            }
            if line.is_empty() {
                return;
            }
            // CSS 2 §10.8: each item has a part above and a part below the
            // baseline; the line is as tall as the highest and the deepest
            // need, and no shorter than what is aligned to its top or bottom.
            // The strut is the container's own font. Text sits in the
            // middle of its line height, its baseline 0.3em below that.
            let strut = container.font_size;
            let text = |line_height: f32, font_size: f32| {
                (line_height / 2.0 + font_size * 0.3, line_height / 2.0 - font_size * 0.3)
            };
            // The margin-box height of an atomic box and where its baseline is in it.
            let extent = |inner: &Fragment| {
                let outer = inner.height + inner.margin_top.px() + inner.margin_bottom.px();
                (outer, inner.baseline.map_or(outer, |baseline| baseline + inner.margin_top.px()))
            };
            let (mut ascent, mut descent) = text(line_height(container), strut);
            let mut tallest = 0.0f32;
            for (_, item) in line.iter() {
                let (above, below) = match item {
                    Inline::Word { line_height, font_size, .. } => text(*line_height, *font_size),
                    Inline::Box { fragment, align, .. } => {
                        let (outer, baseline) = extent(fragment);
                        match align {
                            VerticalAlign::Baseline => (baseline, outer - baseline),
                            VerticalAlign::Length(raise) => {
                                (baseline + raise, outer - baseline - raise)
                            }
                            VerticalAlign::Middle => {
                                (outer / 2.0 + strut * 0.25, outer / 2.0 - strut * 0.25)
                            }
                            // The text of the parent reaches from 0.9em
                            // above the baseline to 0.25em below it.
                            VerticalAlign::TextTop => (strut * 0.9, outer - strut * 0.9),
                            VerticalAlign::TextBottom => (outer - strut * 0.25, strut * 0.25),
                            VerticalAlign::Top | VerticalAlign::Bottom => {
                                tallest = tallest.max(outer);
                                continue;
                            }
                        }
                    }
                    Inline::Space { line_height, .. } => text(*line_height, strut),
                    Inline::Break | Inline::Start { .. } | Inline::End { .. } => continue,
                };
                ascent = ascent.max(above);
                descent = descent.max(below);
            }
            let height = (ascent + descent).max(tallest);
            let top = fragment.height;
            let baseline = top + ascent;
            fragment.baseline = Some(baseline);
            let (left, right) = insets(top);
            let room = width - left - right;
            let shift = left
                + match container.text_align {
                    TextAlign::Start => 0.0,
                    TextAlign::Center => ((room - *line_width) / 2.0).max(0.0),
                    TextAlign::End => (room - *line_width).max(0.0),
                };
            // The inline boxes of the line go under its text. A box that is
            // open at the end of the line goes on in the next one.
            let line_end = line.last().map_or(0.0, |(start, item)| {
                start
                    + match item {
                        Inline::Word { width, .. }
                        | Inline::Box { width, .. }
                        | Inline::Start { width, .. }
                        | Inline::End { width, .. } => *width,
                        Inline::Space { .. } | Inline::Break => 0.0,
                    }
            });
            let paint = |open: &(BoxPaint, f32, bool),
                         end: f32,
                         closed: bool,
                         rects: &mut Vec<Rect>| {
                // `left`: the left edge of the border box in this line.
                let (paint, left, first) = *open;
                let right =
                    end + if closed { paint.padding[RIGHT] + paint.border[RIGHT] } else { 0.0 };
                let top = baseline - paint.font_size * 0.9 - paint.padding[TOP] - paint.border[TOP];
                let height = paint.font_size * 1.15
                    + paint.padding[TOP]
                    + paint.padding[BOTTOM]
                    + paint.border[TOP]
                    + paint.border[BOTTOM];
                let (x, y) = (shift + left + paint.offset.0, top + paint.offset.1);
                let width = right - left;
                if width <= 0.0 {
                    return;
                }
                let mut push =
                    |x: f32, y: f32, width: f32, height: f32, color: Color, radius: f32| {
                        if color.a > 0 && width > 0.0 && height > 0.0 {
                            rects.push(Rect {
                                x,
                                y,
                                width,
                                height,
                                color,
                                radius: [radius; 4],
                                layer: paint.layer,
                                ..Rect::BLANK
                            });
                        }
                    };
                push(x, y, width, height, paint.background, paint.radius.min(height / 2.0));
                let [top_w, right_w, bottom_w, left_w] = paint.border;
                push(x, y, width, top_w, paint.border_color[TOP], 0.0);
                push(x, y + height - bottom_w, width, bottom_w, paint.border_color[BOTTOM], 0.0);
                if first {
                    push(x, y, left_w, height, paint.border_color[LEFT], 0.0);
                }
                if closed {
                    push(x + width - right_w, y, right_w, height, paint.border_color[RIGHT], 0.0);
                }
            };
            // A box is painted before the boxes in it, whichever ends first.
            let mut painted: Vec<Vec<Rect>> = open.iter().map(|_| Vec::new()).collect();
            let mut slots: Vec<usize> = (0..open.len()).collect();
            for (start, item) in line.iter() {
                match item {
                    Inline::Start { paint: started, .. } => {
                        open.push((*started, start + started.margin_left, true));
                        slots.push(painted.len());
                        painted.push(Vec::new());
                    }
                    Inline::End { .. } => {
                        if let (Some(closing), Some(slot)) = (open.pop(), slots.pop()) {
                            paint(&closing, *start, true, &mut painted[slot]);
                        }
                    }
                    _ => {}
                }
            }
            for (still, slot) in open.iter_mut().zip(&slots) {
                paint(still, line_end, false, &mut painted[*slot]);
                (still.1, still.2) = (0.0, false);
            }
            output.extend(painted.into_iter().flatten().map(Item::Rect));
            for (start, item) in line.drain(..) {
                match item {
                    Inline::Start { .. } | Inline::End { .. } => {}
                    Inline::Word {
                        width,
                        font_size,
                        color,
                        owner,
                        text,
                        lines,
                        layer,
                        offset,
                        ..
                    } => {
                        let first = output.len();
                        if let Some(owner) = owner {
                            let area = Rect::area(owner, shift + start, top, width, height);
                            output.push(Item::Rect(Rect { text, ..area }));
                        }
                        // The band between the baseline and the x-height, where most ink is.
                        let ink = font_size * 0.5;
                        output.push(Item::Rect(Rect {
                            x: shift + start,
                            y: baseline - font_size * 0.49,
                            width,
                            height: ink,
                            color,
                            area: None,
                            ..Rect::BLANK
                        }));
                        let (under, through, thickness, line_color) = lines;
                        let offsets = [(under, font_size * 0.1), (through, -font_size * 0.28)];
                        for (_, offset) in offsets.into_iter().filter(|(drawn, _)| *drawn) {
                            output.push(Item::Rect(Rect {
                                x: shift + start,
                                y: baseline + offset,
                                width,
                                height: thickness,
                                color: line_color,
                                ..Rect::BLANK
                            }));
                        }
                        for item in &mut output[first..] {
                            if let Item::Rect(rect) = item {
                                (rect.x, rect.y) = (rect.x + offset.0, rect.y + offset.1);
                                rect.layer = layer;
                            }
                        }
                    }
                    Inline::Box { fragment: inner, align, layer, .. } => {
                        let (outer, inner_baseline) = extent(&inner);
                        let margin_top = match align {
                            VerticalAlign::Baseline => baseline - inner_baseline,
                            VerticalAlign::Length(raise) => baseline - inner_baseline - raise,
                            VerticalAlign::Middle => baseline - strut * 0.25 - outer / 2.0,
                            VerticalAlign::TextTop => baseline - strut * 0.9,
                            VerticalAlign::TextBottom => baseline + strut * 0.25 - outer,
                            VerticalAlign::Top => top,
                            VerticalAlign::Bottom => top + height - outer,
                        };
                        let (x, y) = (shift + start + inner.x, margin_top + inner.margin_top.px());
                        let placed = output.len();
                        inner.place(self, output, x, y);
                        if let Some(Item::Child(child)) = output.get_mut(placed) {
                            child.layer = layer;
                        }
                    }
                    Inline::Space { .. } | Inline::Break => {}
                }
            }
            fragment.height += height;
            fragment.max_content = fragment.max_content.max(*line_width + left + right);
            *line_width = 0.0;
        };

        for item in items {
            let item_width = match &item {
                Inline::Word { width, .. }
                | Inline::Space { width, .. }
                | Inline::Start { width, .. }
                | Inline::End { width, .. }
                | Inline::Box { width, .. } => *width,
                Inline::Break => {
                    if line.is_empty() {
                        // An empty line still takes up a line's height.
                        fragment.height += line_height(container);
                    }
                    finish(&mut line, &mut line_width, &mut fragment, &mut painted_items);
                    continue;
                }
            };
            let is_space = matches!(item, Inline::Space { .. });
            let (left, right) = insets(fragment.height);
            let is_end = matches!(item, Inline::End { .. });
            if !is_space
                && !is_end
                && line_width + item_width > width - left - right + 0.5
                && !line.is_empty()
            {
                // The start of an inline box stays with what follows it.
                let mut starts = Vec::new();
                while matches!(line.last(), Some((_, Inline::Start { .. }))) {
                    starts.extend(line.pop());
                }
                if let Some((start, _)) = starts.last() {
                    line_width = *start;
                }
                finish(&mut line, &mut line_width, &mut fragment, &mut painted_items);
                for (_, start) in starts.into_iter().rev() {
                    if let Inline::Start { width, .. } = &start {
                        let width = *width;
                        line.push((line_width, start));
                        line_width += width;
                    }
                }
            }
            if is_space && line.is_empty() {
                continue;
            }
            line.push((line_width, item));
            line_width += item_width;
        }
        finish(&mut line, &mut line_width, &mut fragment, &mut painted_items);
        let mut tree = self.tree.borrow_mut();
        let first = tree.inline_layers.len();
        tree.inline_layers.extend(
            layers.iter().map(|layer| InlineLayer { order: layer.order - order as u32, ..*layer }),
        );
        let effects = (!layers.is_empty())
            .then_some(Effects { layers: (first as u32, layers.len() as u32), ..Effects::NONE });
        fragment.node = tree.add(painted_items, order, effects);
        fragment
    }

    /// `owner`: the element the words are an area of, and `node` the text
    /// they are of, if it is a text of the document.
    fn words(
        &self,
        text: &str,
        style: &Style,
        (owner, node): (Option<NodeId>, Option<NodeId>),
        items: &mut Vec<Inline>,
    ) {
        let height = line_height(style);
        let color = ink(style, style.color);
        let mut word = String::new();
        let flush = |word: &mut String, items: &mut Vec<Inline>| {
            if !word.is_empty() {
                items.push(Inline::Word {
                    width: text_width(word, style),
                    font_size: style.font_size,
                    line_height: height,
                    color,
                    owner,
                    text: node,
                    lines: (
                        style.underline,
                        style.line_through,
                        style.decoration_thickness.unwrap_or((style.font_size / 16.0).max(1.0)),
                        style.color,
                    ),
                    layer: 0,
                    offset: (0.0, 0.0),
                });
                word.clear();
            }
        };
        for c in text.chars() {
            if c == '\n' && (style.preserve_whitespace || style.pre_line) {
                flush(&mut word, items);
                // CSS Text §4.1.1: with pre-line, the spaces around a line
                // break go; those after it are dropped where the line starts.
                if style.pre_line && matches!(items.last(), Some(Inline::Space { .. })) {
                    items.pop();
                }
                items.push(Inline::Break);
            } else if c.is_ascii_whitespace() {
                flush(&mut word, items);
                // CSS Text §4.1.1: consecutive spaces collapse.
                if style.preserve_whitespace || !matches!(items.last(), Some(Inline::Space { .. }))
                {
                    items
                        .push(Inline::Space { width: text_width(" ", style), line_height: height });
                }
            } else if is_wide(c) {
                // A line may break between any two wide characters.
                flush(&mut word, items);
                word.push(c);
                flush(&mut word, items);
            } else {
                word.push(c);
            }
        }
        flush(&mut word, items);
    }

    /// Flattens an inline-level node into words, spaces and atomic boxes.
    /// `layers`: the layers of the positioned inline boxes of the run.
    fn inline_items(
        &self,
        id: NodeId,
        inherited: &Style,
        available: f32,
        items: &mut Vec<Inline>,
        layers: &mut Vec<InlineLayer>,
    ) {
        if let Some(text) = self.text(id) {
            // What is at a point of a text or of generated content is its
            // element; the words of a text of the document say which text.
            let area = match (self.origin(id), self.owner(id)) {
                (Origin::Node, Some(owner)) => (Some(owner), Some(id)),
                (Origin::Node, None) => (Some(id), None),
                (_, owner) => (owner, None),
            };
            let area = if inherited.visible { area } else { (None, None) };
            return self.words(text, inherited, area, items);
        }
        let Some(style) = self.style(id) else { return };
        let element = self.element(id);
        let name = element.map_or("", |element| element.name.as_str());
        let intrinsic = element.and_then(|element| self.intrinsic_size(id, element, style));
        if name == "br" {
            items.push(Inline::Break);
            return;
        }
        if style.display == Display::Inline && intrinsic.is_none() {
            let first = items.len();
            let first_layer = layers.len();
            let order = self.sequence.get();
            self.sequence.set(order + 1);
            // The box itself: its edges take room in the line, and its
            // background and borders are painted in each line it is on.
            let edge = |side: usize| {
                style.margin[side].resolve(available)
                    + style.border[side]
                    + style.padding[side].resolve(available)
            };
            let painted = style.visible
                && (style.background.a > 0 || style.border.iter().any(|width| *width > 0.0));
            let boxed = painted || edge(LEFT) != 0.0 || edge(RIGHT) != 0.0;
            if boxed {
                let side = |side: usize| {
                    let color = style.border_color[side].unwrap_or(style.color);
                    Color { a: (f32::from(color.a) * style.border_ink[side]) as u8, ..color }
                };
                let paint = BoxPaint {
                    background: if painted { style.background } else { Color::TRANSPARENT },
                    border: if painted { style.border } else { [0.0; 4] },
                    border_color: [side(TOP), side(RIGHT), side(BOTTOM), side(LEFT)],
                    padding: [TOP, RIGHT, BOTTOM, LEFT]
                        .map(|side| style.padding[side].resolve(available)),
                    margin_left: style.margin[LEFT].resolve(available),
                    radius: style.radius[0].resolve(available),
                    font_size: style.font_size,
                    layer: 0,
                    offset: (0.0, 0.0),
                };
                items.push(Inline::Start { width: edge(LEFT), paint });
            }
            for child in self.children(id) {
                self.inline_items(child, style, available, items, layers);
            }
            if boxed {
                items.push(Inline::End { width: edge(RIGHT) });
            }
            if style.position == Position::Static {
                return;
            }
            // CSS 2 §9.9.1: a positioned inline box is a layer of its own, as
            // a positioned block is.
            let dx = style.inset[LEFT]
                .resolve_or(available)
                .or(style.inset[RIGHT].resolve_or(available).map(|v| -v));
            let dy = style.inset[TOP]
                .resolve_or(0.0)
                .or(style.inset[BOTTOM].resolve_or(0.0).map(|v| -v));
            let moved = (dx.unwrap_or(0.0), dy.unwrap_or(0.0));
            let context = style.z_index.is_some();
            let z = style.z_index.unwrap_or(0);
            layers.push(InlineLayer { parent: 0, z, context, order: order as u32 });
            let id = layers.len() as u32;
            if context {
                // The layers inside that no other context has claimed belong to this one.
                for layer in &mut layers[first_layer..id as usize - 1] {
                    if layer.parent == 0 {
                        layer.parent = id;
                    }
                }
            }
            for item in &mut items[first..] {
                match item {
                    Inline::Word { layer, offset, .. } => {
                        if *layer == 0 {
                            *layer = id;
                        }
                        *offset = (offset.0 + moved.0, offset.1 + moved.1);
                    }
                    Inline::Box { fragment, layer, .. } => {
                        self.wrap(fragment, moved, None);
                        if *layer == 0 {
                            *layer = id;
                        }
                    }
                    Inline::Start { paint, .. } => {
                        if paint.layer == 0 {
                            paint.layer = id;
                        }
                        paint.offset = (paint.offset.0 + moved.0, paint.offset.1 + moved.1);
                    }
                    Inline::Space { .. } | Inline::Break | Inline::End { .. } => {}
                }
            }
            return;
        }

        // An atomic inline-level box (CSS 2 §10.3.9): shrink-to-fit unless sized.
        let vertical = style.border[TOP]
            + style.border[BOTTOM]
            + style.padding[TOP].resolve(available)
            + style.padding[BOTTOM].resolve(available);
        let horizontal = style.border[LEFT]
            + style.border[RIGHT]
            + style.padding[LEFT].resolve(available)
            + style.padding[RIGHT].resolve(available);
        let mut fragment = match intrinsic {
            Some((width, height)) => {
                let forced = Forced {
                    width: style
                        .width
                        .resolve_or(available)
                        .is_none()
                        .then_some(width + horizontal),
                    height: style.height.resolve_or(0.0).is_none().then_some(height + vertical),
                    center: false,
                };
                self.block(id, available, forced)
            }
            None => self.fit(id, available, None),
        };
        if name == "img" {
            self.image_placeholder(style, &mut fragment);
        }
        let margins = self.horizontal_margins(id, available);
        let width = fragment.width + margins;
        items.push(Inline::Box { fragment, width, align: style.vertical_align, layer: 0 });
    }

    /// Puts a box into an anonymous one, at `offset` in it, with a rectangle
    /// after it if one is given: for what is done to a box after it is laid
    /// out, which its own node does not say.
    fn wrap(&self, fragment: &mut Fragment, offset: (f32, f32), after: Option<Rect>) {
        let mut items = Vec::new();
        fragment.clone().place(self, &mut items, offset.0, offset.1);
        items.extend(after.map(Item::Rect));
        fragment.node = self.tree.borrow_mut().add(items, fragment.order, None);
    }

    /// Images are not decoded yet: a neutral placeholder of the right size,
    /// over the box. It is not part of the box: what the box does to its
    /// content (`position: relative`, `opacity`, its layer) leaves it alone.
    fn image_placeholder(&self, style: &Style, fragment: &mut Fragment) {
        if !style.visible {
            return;
        }
        let (width, height) = (fragment.width, fragment.height);
        let placeholder = Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
            color: Color { r: 200, g: 200, b: 200, a: 255 },
            area: None,
            ..Rect::BLANK
        };
        self.wrap(fragment, (0.0, 0.0), Some(placeholder));
    }

    /// The text a form control shows, and whether it is a placeholder.
    fn control_text(&self, element: &Element) -> Option<(String, bool)> {
        let kind = shown_attribute(element, "type").map(str::to_ascii_lowercase);
        match (element.name.as_str(), kind.as_deref()) {
            ("input", Some("submit")) => {
                Some((shown_attribute(element, "value").unwrap_or("Submit").to_owned(), false))
            }
            ("input", Some("reset")) => {
                Some((shown_attribute(element, "value").unwrap_or("Reset").to_owned(), false))
            }
            ("input", Some("button")) => {
                Some((shown_attribute(element, "value").unwrap_or("").to_owned(), false))
            }
            ("input", Some("checkbox" | "radio" | "range" | "hidden")) => None,
            ("input", _) => match element.current_value().filter(|value| !value.is_empty()) {
                Some(value) => Some((value.to_owned(), false)),
                None => shown_attribute(element, "placeholder").map(|text| (text.to_owned(), true)),
            },
            _ => None,
        }
    }

    /// The content-box size of a replaced element or form control, if it has
    /// one of its own. Sizes are Chromium's defaults.
    fn intrinsic_size(&self, id: NodeId, element: &Element, style: &Style) -> Option<(f32, f32)> {
        let attribute = |name: &str| {
            shown_attribute(element, name).and_then(|value| value.trim().parse::<f32>().ok())
        };
        let kind = shown_attribute(element, "type").map(str::to_ascii_lowercase);
        let line = style.font_size * 1.125;
        Some(match (element.name.as_str(), kind.as_deref()) {
            ("img", _) => (attribute("width").unwrap_or(0.0), attribute("height").unwrap_or(0.0)),
            ("input", Some("checkbox" | "radio")) => (13.0, 13.0),
            ("input", Some("range")) => (129.0, 16.0),
            ("input", Some("submit" | "reset" | "button")) => {
                (self.control_text(element).map_or(0.0, |(text, _)| text_width(&text, style)), line)
            }
            ("input", Some("hidden")) => return None,
            ("input", _) => (177.0, line),
            ("textarea", _) => (176.0, line * 2.0),
            ("select", _) => {
                let options: Vec<f32> = self
                    .document
                    .descendants(id)
                    .into_iter()
                    .filter(|node| self.document.is_element(*node, "option"))
                    .map(|node| {
                        let text: String = self
                            .document
                            .descendants(node)
                            .into_iter()
                            .filter_map(|n| match &self.document.node(n).data {
                                NodeData::Text(text) => Some(text.trim()),
                                _ => None,
                            })
                            .collect();
                        text_width(&text, style)
                    })
                    .collect();
                let widest = options.iter().copied().fold(0.0, f32::max);
                let rows = attribute("size")
                    .filter(|rows| *rows > 1.0)
                    .or(shown_attribute(element, "multiple").map(|_| 4.0));
                match rows {
                    Some(rows) => (widest + 22.0, rows * 17.0),
                    None => (widest + 24.0, 17.0),
                }
            }
            ("progress", _) => (160.0, 16.0),
            ("meter", _) => (80.0, 16.0),
            ("iframe", _) => {
                (attribute("width").unwrap_or(300.0), attribute("height").unwrap_or(150.0))
            }
            ("canvas" | "video", _) => {
                (attribute("width").unwrap_or(300.0), attribute("height").unwrap_or(150.0))
            }
            _ => return None,
        })
    }

    /// Paints what a form control shows beyond its box: its value, a check mark, a track.
    fn control(
        &self,
        element: &Element,
        style: &Style,
        width: f32,
        height: f32,
        rects: &mut Vec<Rect>,
    ) {
        let kind = shown_attribute(element, "type").map(str::to_ascii_lowercase);
        let fraction = |default: f32| {
            let number = |name: &str, default: f32| {
                shown_attribute(element, name)
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(default)
            };
            let (min, max) = (number("min", 0.0), number("max", default));
            let value = element
                .current_value()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or((min + max) / 2.0);
            if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 }
        };
        let mut fill = |x: f32, y: f32, width: f32, height: f32, color: Color| {
            rects.push(Rect { x, y, width, height, color, ..Rect::BLANK })
        };
        match (element.name.as_str(), kind.as_deref()) {
            ("input", Some("checkbox" | "radio")) => {
                if element.is_checked() {
                    fill(0.0, 0.0, width, height, ACCENT);
                } else {
                    fill(0.0, 0.0, width, height, CONTROL_GRAY);
                    fill(1.0, 1.0, width - 2.0, height - 2.0, Color::WHITE);
                }
            }
            ("input", Some("range")) => {
                let position = fraction(100.0);
                fill(0.0, height / 2.0 - 3.0, width, 6.0, TRACK);
                fill(0.0, height / 2.0 - 3.0, width * position, 6.0, ACCENT);
                fill((width - height) * position, 0.0, height, height, ACCENT);
            }
            ("progress", _) => {
                fill(0.0, 0.0, width, height, TRACK);
                if shown_attribute(element, "value").is_some() {
                    fill(0.0, 0.0, width * fraction(1.0), height, ACCENT);
                }
            }
            ("meter", _) => {
                fill(0.0, 0.0, width, height, TRACK);
                fill(
                    0.0,
                    0.0,
                    width * fraction(1.0),
                    height,
                    Color { r: 16, g: 124, b: 16, a: 255 },
                );
            }
            ("select", _) if shown_attribute(element, "multiple").is_none() => {
                // The drop-down arrow.
                fill(width - 14.0, height / 2.0 - 2.0, 8.0, 4.0, CONTROL_GRAY);
            }
            _ => {}
        }
        if let Some((text, placeholder)) = self.control_text(element) {
            let color =
                if placeholder { Color { r: 117, g: 117, b: 117, a: 255 } } else { style.color };
            let band = style.font_size * 0.5;
            let left = style.border[LEFT] + style.padding[LEFT].resolve(0.0);
            let room = (width - 2.0 * left).max(0.0);
            fill(
                left,
                (height - band) / 2.0,
                text_width(&text, style).min(room),
                band,
                ink(style, color),
            );
        }
    }

    /// A grid container (CSS Grid §12, much simplified): explicit column
    /// tracks, rows sized by their content unless given, items placed by
    /// their lines or automatically, row by row. Appends the items to
    /// `output`, relative to the content box, and returns the content height
    /// and the max-content width.
    fn grid(
        &self,
        id: NodeId,
        style: &Style,
        width: f32,
        height: Option<f32>,
        output: &mut Vec<Item>,
    ) -> (f32, f32) {
        let Some(grid) = self.styles.grid(id) else { return (0.0, 0.0) };
        let (row_gap, column_gap) = (style.gap[0], style.gap[1]);
        let minimum = |track: &Track| match track {
            Track::Px(px) => *px,
            Track::Fraction(fraction) => fraction * width,
            Track::Fr(_, minimum) => *minimum,
            _ => 0.0,
        };
        // §7.2.3.2: auto-fill repeats the tracks as often as they fit.
        let mut columns = grid.columns.clone();
        if grid.auto_repeat && !columns.is_empty() {
            let once: f32 =
                columns.iter().map(minimum).sum::<f32>() + column_gap * columns.len() as f32;
            let count = (((width + column_gap) / once.max(1.0)).floor() as usize).clamp(1, 1000);
            columns = columns.repeat(count);
        }

        /// An item on one axis: the track it starts at, if it says, and how
        /// many tracks it covers.
        #[derive(Clone, Copy)]
        struct Span {
            start: Option<usize>,
            tracks: usize,
        }
        struct Item {
            node: NodeId,
            column: usize,
            columns: usize,
            row: usize,
            rows: usize,
        }
        // §8.3: a line counted from the end is that many lines before the
        // last one of the template.
        let span = |area: crate::style::GridLine, explicit: usize| {
            let line = |line: i32| match line {
                line if line > 0 => (line - 1) as usize,
                line => (explicit as i32 + 1 + line).max(0) as usize,
            };
            let tracks = area.span as usize;
            match (area.start, area.end) {
                (Some(start), Some(end)) => {
                    let (start, end) = (line(start), line(end));
                    Span { start: Some(start.min(end)), tracks: start.abs_diff(end).max(1) }
                }
                (Some(start), None) => Span { start: Some(line(start)), tracks },
                (None, Some(end)) => Span { start: Some(line(end).saturating_sub(tracks)), tracks },
                (None, None) => Span { start: None, tracks },
            }
        };
        let nodes: Vec<NodeId> = self
            .children(id)
            .into_iter()
            .filter(|node| {
                self.style(*node).is_some_and(|item| {
                    !matches!(item.position, Position::Absolute | Position::Fixed)
                })
            })
            .collect();
        // Placement is told in terms of the flow: `minor` is the axis that
        // automatic placement fills first (columns, unless the flow is by
        // column), `major` the one it grows along.
        let by_column = grid.flow_column;
        let spans: Vec<(Span, Span)> = nodes
            .iter()
            .map(|node| {
                let [across, down] =
                    self.style(*node).map_or([crate::style::GridLine::AUTO; 2], |s| s.grid_area);
                let (across, down) = (span(across, columns.len()), span(down, grid.rows.len()));
                if by_column { (down, across) } else { (across, down) }
            })
            .collect();
        // §8.5 step 2: the tracks of the template, and those that placed
        // items and wide items need.
        let explicit_minor = if by_column { grid.rows.len() } else { columns.len() };
        let minor_count = spans
            .iter()
            .map(|(minor, _)| minor.start.unwrap_or(0) + minor.tracks)
            .fold(explicit_minor.max(1), usize::max)
            .min(1000);
        let mut taken: Vec<Vec<bool>> = Vec::new();
        let free = |taken: &Vec<Vec<bool>>, major: usize, minor: usize, size: (usize, usize)| {
            minor + size.1 <= minor_count
                && (major..major + size.0).all(|a| {
                    (minor..minor + size.1).all(|b| {
                        !taken.get(a).and_then(|slots| slots.get(b)).copied().unwrap_or(false)
                    })
                })
        };
        let mut placed: Vec<Option<(usize, usize)>> = vec![None; nodes.len()];
        let mut occupy = |taken: &mut Vec<Vec<bool>>, index: usize, major: usize, minor: usize| {
            let (minor_span, major_span) = spans[index];
            let minor = minor.min(minor_count.saturating_sub(minor_span.tracks));
            let ends = (major + major_span.tracks, (minor + minor_span.tracks).min(minor_count));
            if taken.len() < ends.0 {
                taken.resize(ends.0, vec![false; minor_count]);
            }
            for slots in &mut taken[major..ends.0] {
                slots[minor..ends.1].fill(true);
            }
            placed[index] = Some((major, minor));
        };
        // Steps 1 and 2: the items that say where they are along the major
        // axis, first those that say both.
        for (index, (minor, major)) in spans.iter().enumerate() {
            if let (Some(minor), Some(major)) = (minor.start, major.start) {
                occupy(&mut taken, index, major, minor);
            }
        }
        for (index, (minor, major)) in spans.iter().enumerate() {
            if let (None, Some(at)) = (minor.start, major.start) {
                let (major, size) = (at, (major.tracks, minor.tracks));
                let minor = (0..minor_count).find(|b| free(&taken, major, *b, size)).unwrap_or(0);
                occupy(&mut taken, index, major, minor);
            }
        }
        // Step 4: the others take the next free slot after the last one that
        // was placed, or the first free slot at all when the flow is dense.
        let mut cursor = (0usize, 0usize);
        for (index, (minor, major)) in spans.iter().enumerate() {
            if major.start.is_some() {
                continue;
            }
            let size = (major.tracks, minor.tracks.min(minor_count));
            if grid.dense {
                cursor = (0, 0);
            }
            match minor.start {
                Some(minor) => {
                    if minor < cursor.1 {
                        cursor.0 += 1;
                    }
                    while !free(&taken, cursor.0, minor, size) {
                        cursor.0 += 1;
                    }
                    cursor.1 = minor;
                }
                None => {
                    while !free(&taken, cursor.0, cursor.1, size) {
                        cursor.1 += 1;
                        if cursor.1 + size.1 > minor_count {
                            cursor = (cursor.0 + 1, 0);
                        }
                    }
                }
            }
            occupy(&mut taken, index, cursor.0, cursor.1);
        }
        let major_count = taken.len();
        let items: Vec<Item> = nodes
            .iter()
            .zip(&spans)
            .zip(&placed)
            .filter_map(|((node, (minor, major)), placed)| {
                let (at_major, at_minor) = (*placed)?;
                let minor_tracks = minor.tracks.min(minor_count);
                let (column, columns, row, rows) = if by_column {
                    (at_major, major.tracks, at_minor, minor_tracks)
                } else {
                    (at_minor, minor_tracks, at_major, major.tracks)
                };
                Some(Item { node: *node, column, columns, row, rows })
            })
            .collect();
        let (column_count, row_count) =
            if by_column { (major_count, minor_count) } else { (minor_count, major_count) };

        // §7.6: the tracks past the template take the sizes of
        // `grid-auto-columns` / `grid-auto-rows` in turn. A grid without
        // columns has one, which takes the width there is.
        let implicit = |tracks: &[Track], sizes: &[Track], index: usize| match sizes.len() {
            0 => Track::Auto,
            count => sizes[(index - tracks.len()) % count],
        };
        if columns.is_empty() && grid.auto_columns.is_empty() && column_count == 1 {
            columns.push(Track::Fr(1.0, 0.0));
        }
        for index in columns.len()..column_count {
            columns.push(implicit(&columns, &grid.auto_columns, index));
        }
        let count = columns.len();
        if count == 0 {
            return (0.0, 0.0);
        }

        // §12.3-12.7: fixed tracks, then content-sized ones, then the free
        // space is shared among the flexible tracks.
        let mut widths: Vec<f32> = columns.iter().map(minimum).collect();
        for item in items.iter().filter(|item| item.columns == 1) {
            let track = columns[item.column];
            if !matches!(
                track,
                Track::Auto | Track::MinContent | Track::MaxContent | Track::FitContent(_)
            ) {
                continue;
            }
            let largest = || self.block(item.node, width, Forced::default()).max_content;
            let wanted = match track {
                Track::MinContent => self.min_content(item.node),
                Track::FitContent(limit) => largest().min(limit.max(self.min_content(item.node))),
                _ => largest(),
            };
            widths[item.column] = widths[item.column].max(wanted);
        }
        let gaps = column_gap * (count - 1) as f32;
        let flexible: f32 = columns
            .iter()
            .map(|track| if let Track::Fr(share, _) = track { *share } else { 0.0 })
            .sum();
        let rigid: f32 = columns
            .iter()
            .zip(&widths)
            .filter(|(track, _)| !matches!(track, Track::Fr(..)))
            .map(|(_, width)| *width)
            .sum();
        let max_content = widths.iter().sum::<f32>() + gaps;
        if flexible > 0.0 {
            let share = (width - gaps - rigid).max(0.0) / flexible.max(1.0);
            for (track, used) in columns.iter().zip(&mut widths) {
                if let Track::Fr(shares, minimum) = track {
                    *used = (share * shares).max(*minimum);
                }
            }
        } else if columns.contains(&Track::Auto) {
            // Without flexible tracks, the auto tracks stretch over what is left.
            let autos = columns.iter().filter(|track| **track == Track::Auto).count() as f32;
            let free = (width - gaps - widths.iter().sum::<f32>()).max(0.0);
            for (track, used) in columns.iter().zip(&mut widths) {
                if *track == Track::Auto {
                    *used += free / autos;
                }
            }
        }
        let place = |item: &Item| {
            let x = widths[..item.column].iter().sum::<f32>() + column_gap * item.column as f32;
            let across = widths[item.column..item.column + item.columns].iter().sum::<f32>()
                + column_gap * (item.columns - 1) as f32;
            (x, across)
        };
        // §11.3 and CSS Align §6.1: an item fills its area across unless it
        // is aligned or has a width; then it is as wide as its content.
        let justify = |item: &Item| {
            let item_style = self.style(item.node);
            let align =
                item_style.and_then(|item| item.justify_self).unwrap_or(style.justify_items);
            (align, item_style.is_some_and(|item| item.width != Size::Auto))
        };
        let fragment = |item: &Item, height: Option<f32>| {
            let across = place(item).1;
            match justify(item) {
                (Align::Stretch, false) => self.block(
                    item.node,
                    across,
                    Forced { width: Some(across), height, center: false },
                ),
                _ => {
                    let fitted = self.fit(item.node, across, None);
                    match height {
                        Some(_) => {
                            let width = Some(fitted.width);
                            self.block(item.node, across, Forced { width, height, center: false })
                        }
                        None => fitted,
                    }
                }
            }
        };

        // Rows are as tall as they are told, or as their tallest item; the
        // flexible ones share what is left of a height that is given.
        let row_track = |row: usize| match grid.rows.get(row) {
            Some(track) => *track,
            None => implicit(&grid.rows, &grid.auto_rows, row),
        };
        let fixed = |row: usize| match (row_track(row), height) {
            (Track::Px(px), _) => Some(px),
            (Track::Fraction(fraction), Some(height)) => Some(fraction * height),
            _ => None,
        };
        let mut heights: Vec<f32> = (0..row_count).map(|row| fixed(row).unwrap_or(0.0)).collect();
        let flexible_row = |row: usize| matches!(row_track(row), Track::Fr(..)) && height.is_some();
        let natural = |item: &Item| fragment(item, None).height;
        for item in items.iter().filter(|item| item.rows == 1) {
            if fixed(item.row).is_none() && !flexible_row(item.row) {
                heights[item.row] = heights[item.row].max(natural(item));
            }
        }
        for item in items.iter().filter(|item| item.rows > 1) {
            let range = item.row..item.row + item.rows;
            if range.clone().any(flexible_row) {
                continue;
            }
            let have: f32 =
                heights[range.clone()].iter().sum::<f32>() + row_gap * (item.rows - 1) as f32;
            let missing = natural(item) - have;
            let growable: Vec<usize> = range.filter(|row| fixed(*row).is_none()).collect();
            if missing > 0.0 {
                for row in &growable {
                    heights[*row] += missing / growable.len() as f32;
                }
            }
        }
        if let Some(height) = height {
            let shares: f32 = (0..row_count)
                .map(|row| if let Track::Fr(share, _) = row_track(row) { share } else { 0.0 })
                .sum();
            let gaps = row_gap * row_count.saturating_sub(1) as f32;
            let share = (height - gaps - heights.iter().sum::<f32>()).max(0.0) / shares.max(1.0);
            for (row, used) in heights.iter_mut().enumerate() {
                if let Track::Fr(shares, minimum) = row_track(row) {
                    *used = (share * shares).max(minimum);
                }
            }
        }
        for item in &items {
            let (x, across) = place(item);
            let y = heights[..item.row].iter().sum::<f32>() + row_gap * item.row as f32;
            let down = heights[item.row..item.row + item.rows].iter().sum::<f32>()
                + row_gap * (item.rows - 1) as f32;
            // §11.3: items stretch over their area unless aligned or sized.
            let item_style = self.style(item.node);
            let align = item_style.and_then(|style| style.align_self).unwrap_or(style.align_items);
            let sized = item_style.is_some_and(|style| style.height != Size::Auto);
            let stretch = align == Align::Stretch && !sized;
            let fragment = fragment(item, stretch.then_some(down));
            let offset = match align {
                Align::Center => (down - fragment.height) / 2.0,
                Align::End => down - fragment.height,
                _ => 0.0,
            };
            let inset = match justify(item).0 {
                Align::Center => (across - fragment.width) / 2.0,
                Align::End => across - fragment.width,
                _ => 0.0,
            };
            fragment.place(self, output, x + inset.max(0.0), y + offset.max(0.0));
        }
        let height = heights.iter().sum::<f32>() + row_gap * heights.len().saturating_sub(1) as f32;
        (height, max_content)
    }

    /// Lays out an item of a row of flex, or takes the layout from the last
    /// time it was asked for with the same `available` width of the
    /// containing block and the same forced `width` and `height`.
    ///
    /// A container lays an item out to measure it, again at the width it
    /// gets, and again when it is stretched; a container that is an item
    /// itself does all of that each time it is laid out, so a row nested
    /// four deep would lay its items out dozens of times. What `block` makes
    /// of a box depends on nothing but:
    ///
    /// - the box and its arguments, which are the key. `Forced::center` is
    ///   not in it: only table cells set it, and flex items never do.
    /// - the floats beside it (`ambient`). There are none here: a flex
    ///   container is a formatting context of its own, so its `block` took
    ///   them and handed none on. An item that did have floats beside it is
    ///   laid out anew.
    /// - the document, the styles and the generated text, which do not
    ///   change during a layout.
    /// - where the count of boxes stands, which gives the layers their tree
    ///   order. The node of the item holds that of what is in it as
    ///   differences from its own, so only the count for the item itself is
    ///   taken anew for each use, and moved on by the boxes that were laid
    ///   out for it: a layer sorts among the others (`stack`) as if the
    ///   item had been laid out where it is used.
    ///
    /// The rectangles are not copied: each use places the same node of the
    /// tree. What the boxes around it do to the item (moving it, claiming it
    /// for a layer, fading it, marking it fixed) is not written into the
    /// node, but worked out when the tree is flattened.
    ///
    /// Only an item inside another item is kept: a container that is not in
    /// one is laid out once by the rows of flex around it, and asks for each
    /// layout of an item once. (A table, a grid, a column of flex or a box
    /// that fits its content may lay such a container out a few times, and
    /// its items with it: that does not multiply as nested rows do.)
    fn item(
        &self,
        node: NodeId,
        available: f32,
        width: Option<f32>,
        height: Option<f32>,
    ) -> Fragment {
        let forced = Forced { width, height, center: false };
        if self.nesting.get() == 0 || !self.ambient.borrow().is_empty() {
            return self.nested(|| self.block(node, available, forced));
        }
        let key: ItemKey =
            (node.index(), available.to_bits(), width.map(f32::to_bits), height.map(f32::to_bits));
        if let Some(kept) = self.items.borrow().get(&key) {
            self.reused.set(self.reused.get() + 1);
            let order = self.sequence.get();
            self.sequence.set(order + kept.boxes);
            return Fragment { order, ..kept.fragment.clone() };
        }
        let order = self.sequence.get();
        let fragment = self.nested(|| self.block(node, available, forced));
        let rects = fragment
            .node
            .filter(|node| *node < HOLLOW)
            .map_or(0, |node| self.tree.borrow().nodes[node as usize].total as usize);
        let (held, most) = self.kept.get();
        let held = held + rects;
        self.kept.set((held, most.max(held)));
        let kept = Kept { fragment: fragment.clone(), boxes: self.sequence.get() - order };
        self.items.borrow_mut().insert(key, kept);
        fragment
    }

    /// The max-content width of an item of a row of flex, margins included:
    /// what `block` finds when it lays the item out in a containing block
    /// `available` wide. Measured once for each width, for the reasons given
    /// at `item`. The layout it takes is dropped, with its layers.
    fn item_max_content(&self, node: NodeId, available: f32) -> f32 {
        let measure = || self.nested(|| self.block(node, available, Forced::default()).max_content);
        if self.nesting.get() == 0 || !self.ambient.borrow().is_empty() {
            return measure();
        }
        let key = (node.index(), available.to_bits());
        if let Some(max_content) = self.measured.borrow().get(&key) {
            self.reused.set(self.reused.get() + 1);
            return *max_content;
        }
        let max_content = measure();
        self.measured.borrow_mut().insert(key, max_content);
        max_content
    }

    /// Runs the layout of a flex item, which is what `nesting` counts.
    fn nested<T>(&self, layout: impl FnOnce() -> T) -> T {
        self.nesting.set(self.nesting.get() + 1);
        let result = layout();
        self.nesting.set(self.nesting.get() - 1);
        result
    }

    /// The width of the widest word in a box, with the edges of the box: an
    /// approximation of its min-content width (CSS Sizing §5.1).
    fn min_content(&self, id: NodeId) -> f32 {
        fn widest(layout: &Layout, id: NodeId, style: &Style) -> f32 {
            let mut width = 0.0f32;
            for child in layout.children(id) {
                width = width.max(match (layout.text(child), layout.style(child)) {
                    (Some(text), _) => text
                        .split_ascii_whitespace()
                        .map(|word| text_width(word, style))
                        .fold(0.0, f32::max),
                    (None, Some(style)) => match style.width {
                        Size::Px(px) => px,
                        _ => widest(layout, child, style),
                    },
                    _ => 0.0,
                });
            }
            width
        }
        let Some(style) = self.style(id) else { return 0.0 };
        let edges = style.border[LEFT]
            + style.border[RIGHT]
            + style.padding[LEFT].resolve(0.0)
            + style.padding[RIGHT].resolve(0.0);
        match style.width {
            Size::Px(px) => px,
            _ => widest(self, id, style) + edges,
        }
    }

    /// A flex container (CSS Flexbox §9). Appends the items to `output`,
    /// relative to the content box, and returns the content height and the
    /// max-content width.
    fn flex(
        &self,
        id: NodeId,
        style: &Style,
        width: f32,
        height: Option<f32>,
        output: &mut Vec<Item>,
    ) -> (f32, f32) {
        let items: Vec<NodeId> =
            self.children(id).into_iter().filter(|node| !self.is_blank_text(*node)).collect();
        if style.flex_column {
            return self.flex_column(&items, style, width, height, output);
        }
        let column_gap = style.gap[1];

        struct Item {
            node: NodeId,
            base: f32,
            margins: f32,
            grow: f32,
            shrink: f32,
            auto_left: bool,
            auto_right: bool,
            used: f32,
        }
        let measured: Vec<Item> = items
            .iter()
            .map(|node| {
                let Some(item) = self.style(*node).filter(|_| self.is_box(*node)) else {
                    // Text directly in the container is an anonymous item.
                    let base = self.inline(&[*node], style, f32::MAX, &[]).max_content;
                    return Item {
                        node: *node,
                        base,
                        margins: 0.0,
                        grow: 0.0,
                        shrink: 1.0,
                        auto_left: false,
                        auto_right: false,
                        used: base,
                    };
                };
                let margins = self.horizontal_margins(*node, width);
                let edges = item.border[LEFT]
                    + item.border[RIGHT]
                    + item.padding[LEFT].resolve(width)
                    + item.padding[RIGHT].resolve(width);
                let outer = |size: f32| if item.border_box { size } else { size + edges };
                // CSS Flexbox §9.2: flex-basis, else width, else the content.
                let base = match (item.flex_basis.resolve_or(width), item.width.resolve_or(width)) {
                    (Some(basis), _) => outer(basis).max(edges),
                    (None, Some(specified)) => outer(specified),
                    (None, None) => self.item_max_content(*node, width) - margins,
                };
                Item {
                    node: *node,
                    base,
                    margins,
                    grow: item.flex_grow,
                    shrink: item.flex_shrink,
                    auto_left: item.margin[LEFT] == Size::Auto,
                    auto_right: item.margin[RIGHT] == Size::Auto,
                    used: base,
                }
            })
            .collect();
        let max_content: f32 = measured.iter().map(|item| item.base + item.margins).sum::<f32>()
            + column_gap * measured.len().saturating_sub(1) as f32;

        // §9.3: collect items into lines.
        let mut lines: Vec<Vec<Item>> = Vec::new();
        let mut line_width = 0.0;
        for item in measured {
            let outer = item.base + item.margins;
            let fits = lines.last().is_some_and(|line| !line.is_empty())
                && line_width + column_gap + outer <= width + 0.5;
            if lines.is_empty() || (style.flex_wrap && !fits) {
                lines.push(Vec::new());
                line_width = outer;
            } else {
                line_width += column_gap + outer;
            }
            if let Some(line) = lines.last_mut() {
                line.push(item);
            }
        }

        let single_line = lines.len() == 1;
        let mut y = 0.0f32;
        for (line_index, mut line) in lines.into_iter().enumerate() {
            if line_index > 0 {
                y += style.gap[0];
            }
            // §9.7: resolve the flexible lengths.
            let gaps = column_gap * line.len().saturating_sub(1) as f32;
            let free = width - gaps - line.iter().map(|item| item.base + item.margins).sum::<f32>();
            let grow: f32 = line.iter().map(|item| item.grow).sum();
            let shrink: f32 = line.iter().map(|item| item.shrink * item.base).sum();
            for item in &mut line {
                if free > 0.0 && grow > 0.0 {
                    item.used = item.base + free * item.grow / grow.max(1.0);
                } else if free < 0.0 && shrink > 0.0 {
                    item.used = (item.base + free * item.shrink * item.base / shrink).max(0.0);
                }
            }
            let mut fragments: Vec<(Fragment, bool)> = line
                .iter()
                .map(|item| match self.style(item.node).filter(|_| self.is_box(item.node)) {
                    Some(item_style) => {
                        let stretch = item_style.align_self.unwrap_or(style.align_items)
                            == Align::Stretch
                            && item_style.height == Size::Auto;
                        let available = item.used + item.margins;
                        (self.item(item.node, available, Some(item.used), None), stretch)
                    }
                    None => {
                        let mut fragment =
                            self.inline(&[item.node], style, item.used.max(1.0), &[]);
                        fragment.width = item.used;
                        (fragment, false)
                    }
                })
                .collect();
            let outer_height = |fragment: &Fragment| {
                fragment.height + fragment.margin_top.px() + fragment.margin_bottom.px()
            };
            let natural =
                fragments.iter().map(|(fragment, _)| outer_height(fragment)).fold(0.0, f32::max);
            let line_height = match height {
                Some(height) if single_line => height,
                _ => natural,
            };
            // §9.4: stretched items take the height of the line.
            for (index, item) in line.iter().enumerate() {
                let (fragment, stretch) = &fragments[index];
                if *stretch && outer_height(fragment) < line_height - 0.5 {
                    let height =
                        line_height - fragment.margin_top.px() - fragment.margin_bottom.px();
                    fragments[index].0 = self.item(
                        item.node,
                        item.used + item.margins,
                        Some(item.used),
                        Some(height),
                    );
                }
            }

            // §9.5: auto margins take the free space first, then justify-content.
            let used: f32 = line.iter().map(|item| item.used + item.margins).sum::<f32>() + gaps;
            let free = (width - used).max(0.0);
            let auto_margins = line
                .iter()
                .map(|item| usize::from(item.auto_left) + usize::from(item.auto_right))
                .sum::<usize>();
            let count = line.len() as f32;
            let (mut x, between) = match style.justify_content {
                _ if auto_margins > 0 => (0.0, 0.0),
                Align::Center => (free / 2.0, 0.0),
                Align::End => (free, 0.0),
                Align::SpaceBetween if count > 1.0 => (0.0, free / (count - 1.0)),
                Align::SpaceAround => (free / count / 2.0, free / count),
                Align::SpaceEvenly => (free / (count + 1.0), free / (count + 1.0)),
                _ => (0.0, 0.0),
            };
            let auto_share = if auto_margins > 0 { free / auto_margins as f32 } else { 0.0 };
            for (item, (fragment, _)) in line.iter().zip(fragments) {
                if item.auto_left {
                    x += auto_share;
                }
                let align = self
                    .style(item.node)
                    .and_then(|style| style.align_self)
                    .unwrap_or(style.align_items);
                let spare = line_height - outer_height(&fragment);
                let offset = match align {
                    Align::Center => spare / 2.0,
                    Align::End => spare,
                    _ => 0.0,
                };
                let (dx, dy) = (x + fragment.x, y + offset.max(0.0) + fragment.margin_top.px());
                fragment.place(self, output, dx, dy);
                x += item.used + item.margins + column_gap + between;
                if item.auto_right {
                    x += auto_share;
                }
            }
            y += line_height;
        }
        if self.nesting.get() == 0 {
            // No row of flex lays this container out again, so what is kept
            // of the items in it has no further use (dropping it is always
            // safe: the items are laid out anew if they are asked for).
            self.items.borrow_mut().clear();
            self.measured.borrow_mut().clear();
            self.kept.set((0, self.kept.get().1));
        }
        (y, max_content)
    }

    fn flex_column(
        &self,
        items: &[NodeId],
        style: &Style,
        width: f32,
        height: Option<f32>,
        output: &mut Vec<Item>,
    ) -> (f32, f32) {
        let mut fragments = Vec::new();
        // The boxes among the items that grow: where each is in `fragments`,
        // and its `flex-grow`.
        let mut growing = Vec::new();
        let mut max_content = 0.0f32;
        for node in items {
            let Some(item) = self.style(*node).filter(|_| self.is_box(*node)) else {
                let fragment = self.inline(&[*node], style, width, &[]);
                max_content = max_content.max(fragment.max_content);
                fragments.push((fragment, Align::Start));
                continue;
            };
            let align = item.align_self.unwrap_or(style.align_items);
            if item.flex_grow > 0.0 {
                growing.push((fragments.len(), *node, item.flex_grow, align == Align::Stretch));
            }
            // Stretched items fill the width; others are as wide as their content.
            let fragment = if align == Align::Stretch {
                self.block(*node, width, Forced::default())
            } else {
                self.fit(*node, width, None)
            };
            max_content = max_content.max(fragment.max_content);
            fragments.push((fragment, align));
        }
        let gaps = style.gap[0] * fragments.len().saturating_sub(1) as f32;
        let total: f32 = fragments
            .iter()
            .map(|(f, _)| f.height + f.margin_top.px() + f.margin_bottom.px())
            .sum::<f32>()
            + gaps;
        let mut free = height.map_or(0.0, |height| (height - total).max(0.0));
        // CSS Flexbox §9.7: the free space goes to the items that grow, in
        // proportion to their factors (all of it once they add up to 1).
        let factors: f32 = growing.iter().map(|(_, _, grow, _)| grow).sum();
        if free > 0.0 && factors > 0.0 {
            for (index, node, grow, stretched) in growing {
                let (fragment, _) = &fragments[index];
                let forced = Forced {
                    // A stretched item works its width out as before.
                    width: (!stretched).then_some(fragment.width),
                    height: Some(fragment.height + free * grow / factors.max(1.0)),
                    center: false,
                };
                fragments[index].0 = self.block(node, width, forced);
            }
            free *= (1.0 - factors).max(0.0);
        }
        let count = fragments.len() as f32;
        let (mut y, between) = match style.justify_content {
            Align::Center => (free / 2.0, 0.0),
            Align::End => (free, 0.0),
            Align::SpaceBetween if count > 1.0 => (0.0, free / (count - 1.0)),
            Align::SpaceAround => (free / count / 2.0, free / count),
            Align::SpaceEvenly => (free / (count + 1.0), free / (count + 1.0)),
            _ => (0.0, 0.0),
        };
        for (fragment, align) in fragments {
            let spare = (width - fragment.width).max(0.0);
            let x = match align {
                Align::Center => spare / 2.0,
                Align::End => spare,
                _ => fragment.x,
            };
            y += fragment.margin_top.px();
            let (height, margin_bottom) = (fragment.height, fragment.margin_bottom.px());
            fragment.place(self, output, x, y);
            y += height + margin_bottom + style.gap[0] + between;
        }
        ((y - style.gap[0] - between).max(0.0).max(height.unwrap_or(0.0)), max_content)
    }

    /// Automatic table layout (CSS 2 §17.5.2.2). Appends the rows to `output`,
    /// relative to the content box, and returns the content height and width.
    fn table(
        &self,
        id: NodeId,
        style: &Style,
        available: f32,
        auto: bool,
        output: &mut Vec<Item>,
    ) -> (f32, f32) {
        let mut captions = Vec::new();
        let mut rows = Vec::new();
        for child in self.children(id) {
            match self.style(child).map(|style| style.inner) {
                Some(Inner::TableCaption) => captions.push(child),
                Some(Inner::TableRow) => rows.push(child),
                Some(Inner::TableRowGroup) => {
                    rows.extend(self.children(child).into_iter().filter(|row| {
                        self.style(*row).is_some_and(|s| s.inner == Inner::TableRow)
                    }));
                }
                _ => {}
            }
        }
        let span = |cell: NodeId, attribute: &str| {
            self.element(cell)
                .and_then(|e| shown_attribute(e, attribute))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(1)
                .max(1)
        };
        // HTML §4.9.12 forming a table: each cell takes the next free slot of
        // its row, and covers `colspan` columns and `rowspan` rows from there.
        struct Cell {
            node: NodeId,
            row: usize,
            column: usize,
            columns: usize,
            rows: usize,
        }
        let mut cells: Vec<Cell> = Vec::new();
        let mut taken: Vec<Vec<bool>> = vec![Vec::new(); rows.len()];
        for (row, node) in rows.iter().enumerate() {
            let mut column = 0;
            for cell in self.children(*node) {
                if !self.style(cell).is_some_and(|s| s.inner == Inner::TableCell) {
                    continue;
                }
                while taken[row].get(column).copied().unwrap_or(false) {
                    column += 1;
                }
                let columns = span(cell, "colspan");
                let spanned = span(cell, "rowspan").min(rows.len() - row);
                for slots in &mut taken[row..row + spanned] {
                    if slots.len() < column + columns {
                        slots.resize(column + columns, false);
                    }
                    slots[column..column + columns].fill(true);
                }
                cells.push(Cell { node: cell, row, column, columns, rows: spanned });
                column += columns;
            }
        }
        let columns = taken.iter().map(Vec::len).max().unwrap_or(0);
        let spacing = if style.border_collapse { 0.0 } else { style.border_spacing };

        // Each column is as wide as its widest cell would like to be.
        let mut widths = vec![0.0f32; columns];
        let wanted =
            |cell: NodeId| self.layout_block(cell, available, Forced::default(), true).max_content;
        for cell in cells.iter().filter(|cell| cell.columns == 1) {
            widths[cell.column] = widths[cell.column].max(wanted(cell.node));
        }
        for cell in cells.iter().filter(|cell| cell.columns > 1) {
            let range = cell.column..cell.column + cell.columns;
            let have: f32 =
                widths[range.clone()].iter().sum::<f32>() + spacing * (cell.columns - 1) as f32;
            let missing = wanted(cell.node) - have;
            if missing > 0.0 {
                for width in &mut widths[range] {
                    *width += missing / cell.columns as f32;
                }
            }
        }
        let gaps = spacing * (columns + 1) as f32;
        let natural: f32 = widths.iter().sum();
        // A table with a width spreads the difference over its columns in
        // proportion to their content; an auto table only ever shrinks.
        let target = if auto { (natural + gaps).min(available) } else { available };
        if natural > 0.0 && (!auto || natural + gaps > available) {
            let scale = (target - gaps).max(0.0) / natural;
            widths.iter_mut().for_each(|width| *width *= scale);
        }
        let used = widths.iter().sum::<f32>() + gaps;

        let mut y = 0.0f32;
        for caption in captions {
            let fragment = self.block(caption, used, Forced::default());
            let (x, height) = (fragment.x, fragment.height);
            fragment.place(self, output, x, y);
            y += height;
        }
        y += spacing;

        // Where each cell is across, and how tall each row has to be
        // (CSS 2 §17.5.3): the height of the row, and of the cells in it alone.
        let place = |cell: &Cell| {
            let x =
                spacing + widths[..cell.column].iter().sum::<f32>() + spacing * cell.column as f32;
            let width = widths[cell.column..cell.column + cell.columns].iter().sum::<f32>()
                + spacing * (cell.columns - 1) as f32;
            (x, width)
        };
        let natural_height = |cell: &Cell| {
            let width = place(cell).1;
            self.layout_block(
                cell.node,
                width,
                Forced { width: Some(width), ..Forced::default() },
                true,
            )
            .height
        };
        let mut heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                self.style(*row).and_then(|style| style.height.resolve_or(0.0)).unwrap_or(0.0)
            })
            .collect();
        for cell in cells.iter().filter(|cell| cell.rows == 1) {
            heights[cell.row] = heights[cell.row].max(natural_height(cell));
        }
        // A cell over several rows that needs more than they have makes them all taller.
        for cell in cells.iter().filter(|cell| cell.rows > 1) {
            let range = cell.row..cell.row + cell.rows;
            let have: f32 =
                heights[range.clone()].iter().sum::<f32>() + spacing * (cell.rows - 1) as f32;
            let missing = natural_height(cell) - have;
            if missing > 0.0 {
                for height in &mut heights[range] {
                    *height += missing / cell.rows as f32;
                }
            }
        }
        let tops: Vec<f32> = heights
            .iter()
            .scan(y, |top, height| {
                let current = *top;
                *top += height + spacing;
                Some(current)
            })
            .collect();
        for ((row, top), height) in rows.iter().zip(&tops).zip(&heights) {
            if let Some(background) =
                self.style(*row).map(|style| style.background).filter(|color| color.a > 0)
            {
                output.push(Item::Rect(Rect {
                    x: spacing,
                    y: *top,
                    width: used - 2.0 * spacing,
                    height: *height,
                    color: background,
                    area: None,
                    ..Rect::BLANK
                }));
            }
        }
        for cell in &cells {
            let (x, width) = place(cell);
            let height = heights[cell.row..cell.row + cell.rows].iter().sum::<f32>()
                + spacing * (cell.rows - 1) as f32;
            // Cells are as tall as their rows; where the content goes in
            // them is up to their vertical-align.
            let forced = Forced { width: Some(width), height: Some(height), center: true };
            self.block(cell.node, width, forced).place(self, output, x, tops[cell.row]);
        }
        y += heights.iter().sum::<f32>() + spacing * heights.len() as f32;
        (y, used)
    }
}
