//! Layout: turns the styled DOM into a display list of filled rectangles.
//!
//! This is deliberately coarse. Screenshots are compared with Chromium at a
//! quarter of the size and blurred, so only where things are and how dark
//! they are matters. Text is not drawn as glyphs: each word becomes a bar
//! whose width comes from average character widths.
//!
//! Implemented: block and inline flow with margin collapsing (CSS 2 §8-10),
//! floats in a simplified form, relative, absolute and fixed positioning,
//! flex containers (CSS Flexbox) and automatic table layout (CSS 2 §17).

use crate::dom::{Document, Element, NodeData, NodeId};
use crate::style::{
    Align, BOTTOM, Color, Display, Float, Inner, LEFT, ListStyle, Position, RIGHT, Size, Style,
    Styles, TOP, TextAlign,
};

pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: Color,
    /// Set on the invisible rectangles that record where an element is: its
    /// box, or one of its words. They answer what is at a point.
    pub area: Option<NodeId>,
}

impl Rect {
    /// Records that `node` occupies this area.
    fn area(node: NodeId, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect { x, y, width, height, color: Color::TRANSPARENT, area: Some(node) }
    }
}

/// The element at a point of the viewport: of those that occupy it, the one
/// laid out last, which is the one painted on top.
pub(crate) fn hit(rects: &[Rect], x: f32, y: f32) -> Option<NodeId> {
    let inside = |rect: &&Rect| {
        x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
    };
    rects.iter().rev().filter(inside).find_map(|rect| rect.area)
}

/// Where the element is: its box, or for an inline element its first word or
/// box. `(x, y, width, height)`; `None` if the element is not laid out.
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

/// A laid-out box. Its rectangles are relative to the top left of its border box.
#[derive(Default)]
struct Fragment {
    rects: Vec<Rect>,
    /// Where the border box starts, from the left of the containing block.
    x: f32,
    /// The border-box size.
    width: f32,
    height: f32,
    /// The width the box would like if nothing constrained it, margins included.
    max_content: f32,
    /// Margins that take part in collapsing with the surroundings.
    margin_top: f32,
    margin_bottom: f32,
}

impl Fragment {
    fn translate(&mut self, dx: f32, dy: f32) {
        for rect in &mut self.rects {
            rect.x += dx;
            rect.y += dy;
        }
    }

    /// Moves the rectangles into `target`, offset by (`dx`, `dy`).
    fn place(mut self, target: &mut Vec<Rect>, dx: f32, dy: f32) {
        self.translate(dx, dy);
        target.append(&mut self.rects);
    }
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
    },
    Space {
        width: f32,
        line_height: f32,
    },
    Box {
        fragment: Fragment,
        width: f32,
    },
    Break,
}

/// A float beside which lines are shortened: (bottom edge, left inset, right inset).
type Band = (f32, f32, f32);

struct Layout<'a> {
    document: &'a Document,
    styles: &'a Styles,
}

/// Lays out the document for a viewport and returns what to paint, back to
/// front, and the canvas background.
pub(crate) fn layout(
    document: &Document,
    styles: &Styles,
    width: f32,
    height: f32,
) -> (Vec<Rect>, Color) {
    let layout = Layout { document, styles };
    let Some(html) = document.child_element(Document::ROOT, "html") else {
        return (Vec::new(), Color::WHITE);
    };
    let root = layout.block(html, width, Forced::default());
    let mut rects = Vec::new();
    let (root_x, root_y) = (root.x, root.margin_top);
    root.place(&mut rects, root_x, root_y);
    // The viewport is the containing block of fixed boxes, and of absolute
    // boxes without a positioned ancestor (CSS 2 §10.1).
    layout.out_of_flow(html, true, width, height, 0.0, 0.0, &mut rects);

    // CSS Backgrounds §2.11.1: the root's background, or else the body's, covers the canvas.
    let background = [Some(html), document.child_element(html, "body")]
        .into_iter()
        .flatten()
        .filter_map(|node| styles.get(node))
        .map(|style| style.background)
        .find(|color| color.a > 0)
        .unwrap_or(Color::WHITE);
    (rects, background)
}

/// An approximation of the advance width of `text`, in pixels. The per-class
/// averages were measured in Chromium with its default fonts.
fn text_width(text: &str, style: &Style) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            _ if c as u32 >= 0x2e80 => 0.914,
            _ if style.monospace => 0.6,
            ' ' | '\u{a0}' => 0.27,
            'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|'
            | '(' | ')' => 0.3,
            'm' | 'w' | 'M' | 'W' => 0.8,
            _ if c.is_ascii_uppercase() => 0.66,
            _ if c.is_ascii() => 0.5,
            _ => 0.55,
        })
        .sum();
    let face = if style.serif && !style.monospace { 0.86 } else { 1.0 };
    em * style.font_size * face * if style.bold { 1.06 } else { 1.0 }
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
    fn style(&self, id: NodeId) -> Option<&Style> {
        self.styles.get(id)
    }

    fn element(&self, id: NodeId) -> Option<&Element> {
        self.document.element(id)
    }

    /// The children that generate in-flow boxes, with `display: contents` flattened.
    fn box_children(&self, id: NodeId, output: &mut Vec<NodeId>) {
        for child in &self.document.node(id).children {
            match (&self.document.node(*child).data, self.style(*child)) {
                (NodeData::Text(_), _) => output.push(*child),
                (NodeData::Element(_), Some(style)) => match style.display {
                    Display::None => {}
                    _ if matches!(style.position, Position::Absolute | Position::Fixed) => {}
                    Display::Contents => self.box_children(*child, output),
                    _ => output.push(*child),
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
        match &self.document.node(id).data {
            NodeData::Text(_) => true,
            _ => self
                .style(id)
                .is_some_and(|style| style.display.is_inline_level() && style.float == Float::None),
        }
    }

    fn is_blank_text(&self, id: NodeId) -> bool {
        matches!(&self.document.node(id).data, NodeData::Text(text) if text.trim_matches(|c: char| c.is_ascii_whitespace()).is_empty())
    }

    /// Lays out a box as a block whose width fits its content (CSS 2 §10.3.5),
    /// unless its width is given.
    fn fit(&self, id: NodeId, available: f32) -> Fragment {
        let fragment = self.block(id, available, Forced::default());
        let auto = self
            .style(id)
            .is_some_and(|style| style.width == Size::Auto && style.inner != Inner::Table);
        let margins = fragment.max_content - 0.0;
        let wanted = (margins - self.horizontal_margins(id, available)).min(fragment.width);
        if auto && wanted < fragment.width - 0.5 {
            return self.block(
                id,
                available,
                Forced { width: Some(wanted.max(0.0)), ..Forced::default() },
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
        let Some(style) = self.style(id) else { return Fragment::default() };
        let element = self.element(id);
        let name = element.map_or("", |element| element.name.as_str());
        let padding: Vec<f32> = style.padding.iter().map(|size| size.resolve(available)).collect();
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
            margin_top: style.margin[TOP].resolve(available),
            margin_bottom: style.margin[BOTTOM].resolve(available),
            ..Fragment::default()
        };

        // The children, relative to the content box.
        let mut content = Vec::new();
        let content_width = (width - edges).max(0.0);
        let content_height;
        let mut max_content;
        match style.inner {
            Inner::Flex => {
                let inner_height =
                    given_height.map(|height| (height - top_edge - bottom_edge).max(0.0));
                (content_height, max_content) =
                    self.flex(id, style, content_width, inner_height, &mut content);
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
                let flow = self.flow(
                    id,
                    style,
                    content_width,
                    top_edge == 0.0,
                    bottom_edge == 0.0 && given_height.is_none(),
                );
                content = flow.rects;
                content_height = flow.height;
                max_content = flow.max_content;
                fragment.margin_top = fragment.margin_top.max(flow.margin_top);
                fragment.margin_bottom = fragment.margin_bottom.max(flow.margin_bottom);
            }
        }
        if let Some(specified) = specified {
            max_content = specified - edges;
        }
        let natural = limit_height(content_height + top_edge + bottom_edge);
        let height = given_height.unwrap_or(natural);
        let shift = if forced.center { ((height - natural) / 2.0).max(0.0) } else { 0.0 };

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

        if style.visible {
            fragment.rects.push(Rect::area(id, 0.0, 0.0, width, height));
            if style.background.a > 0 && name != "html" && name != "body" {
                fragment.rects.push(Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                    color: style.background,
                    area: None,
                });
            }
            let color = |side: usize| style.border_color[side].unwrap_or(style.color);
            for (side, rect) in [
                (TOP, (0.0, 0.0, width, border[TOP])),
                (BOTTOM, (0.0, height - border[BOTTOM], width, border[BOTTOM])),
                (LEFT, (0.0, 0.0, border[LEFT], height)),
                (RIGHT, (width - border[RIGHT], 0.0, border[RIGHT], height)),
            ] {
                if border[side] > 0.0 {
                    fragment.rects.push(Rect {
                        x: rect.0,
                        y: rect.1,
                        width: rect.2,
                        height: rect.3,
                        color: color(side),
                        area: None,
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
                fragment.rects.push(Rect {
                    x: -style.font_size * 0.6 - marker_width,
                    y: top_edge + (line_height(style) - size) / 2.0,
                    width: marker_width,
                    height: size,
                    color: Color { a: 200, ..style.color },
                    area: None,
                });
            }
            if let Some(element) = element {
                self.control(element, style, width, height, &mut fragment.rects);
            }
        }
        for mut rect in content {
            rect.x += border[LEFT] + padding[LEFT];
            rect.y += top_edge + shift;
            fragment.rects.push(rect);
        }

        if style.position != Position::Static {
            // A positioned box is the containing block of its absolute descendants:
            // its padding box (CSS 2 §10.1).
            let (cb_width, cb_height) =
                (width - border[LEFT] - border[RIGHT], height - border[TOP] - border[BOTTOM]);
            self.out_of_flow(
                id,
                false,
                cb_width,
                cb_height,
                border[LEFT],
                border[TOP],
                &mut fragment.rects,
            );
        }
        if style.position == Position::Relative {
            // CSS 2 §9.4.3: offset from where the box would have been.
            let dx = style.inset[LEFT]
                .resolve_or(available)
                .or(style.inset[RIGHT].resolve_or(available).map(|v| -v));
            let dy = style.inset[TOP]
                .resolve_or(0.0)
                .or(style.inset[BOTTOM].resolve_or(0.0).map(|v| -v));
            fragment.translate(dx.unwrap_or(0.0), dy.unwrap_or(0.0));
        }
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
        rects: &mut Vec<Rect>,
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
            let margins = self.horizontal_margins(node, width);
            // CSS 2 §10.3.7: with both sides and no width, the box fills the gap.
            let fragment = match (inset[LEFT], inset[RIGHT], style.width) {
                (Some(l), Some(r), Size::Auto) => {
                    let forced = Forced {
                        width: Some((width - l - r - margins).max(0.0)),
                        ..Forced::default()
                    };
                    self.block(node, width, forced)
                }
                _ => self.fit(node, width),
            };
            let x = match (inset[LEFT], inset[RIGHT]) {
                (Some(l), _) => l + fragment.x,
                (None, Some(r)) => width - r - fragment.width - style.margin[RIGHT].resolve(width),
                (None, None) => fragment.x,
            };
            let y = match (inset[TOP], inset[BOTTOM]) {
                (Some(t), _) => t + fragment.margin_top,
                (None, Some(b)) => height - b - fragment.height - fragment.margin_bottom,
                (None, None) => fragment.margin_top,
            };
            fragment.place(rects, left + x, top + y);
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
        for child in &self.document.node(id).children {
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
    ) -> Fragment {
        let mut flow = Fragment::default();
        let mut cursor = 0.0f32;
        // The bottom margin of the previous block child, waiting to collapse.
        let mut pending = 0.0f32;
        let mut first = true;
        // Floats placed so far: (is left, x, width, bottom).
        let mut floats: Vec<(bool, f32, f32, f32)> = Vec::new();
        let inset = |floats: &[(bool, f32, f32, f32)], left: bool, y: f32| -> f32 {
            floats.iter().filter(|f| f.0 == left && f.3 > y).map(|f| f.2).sum()
        };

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
                let fragment = self.fit(child, width);
                let y = cursor + pending;
                let outer_width = fragment.max_content.min(width).max(fragment.width);
                let left = float == Float::Left;
                let x = if left {
                    inset(&floats, true, y) + fragment.x
                } else {
                    width - inset(&floats, false, y) - outer_width + fragment.x
                };
                floats.push((
                    left,
                    x,
                    outer_width,
                    y + fragment.margin_top + fragment.height + fragment.margin_bottom,
                ));
                flow.max_content += outer_width;
                let top = y + fragment.margin_top;
                fragment.place(&mut flow.rects, x, top);
                continue;
            }
            if self.is_inline_level(child) {
                // Consecutive inline-level children share an anonymous block.
                let end = (index..children.len())
                    .find(|i| !self.is_inline_level(children[*i]))
                    .unwrap_or(children.len());
                let start = cursor + pending;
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
                    pending = 0.0;
                    first = false;
                    flow.max_content = flow.max_content.max(lines.max_content);
                    let height = lines.height;
                    lines.place(&mut flow.rects, 0.0, cursor);
                    cursor += height;
                }
                continue;
            }
            index += 1;
            if child_style.is_some_and(|style| style.clear) {
                let below = floats.iter().map(|f| f.3).fold(0.0, f32::max);
                if below > cursor + pending {
                    cursor = below;
                    pending = 0.0;
                }
            }
            let fragment = self.block(child, width, Forced::default());
            // CSS 2 §8.3.1: adjoining vertical margins collapse to the larger one.
            if first && open_top {
                flow.margin_top = flow.margin_top.max(fragment.margin_top);
            } else {
                cursor += pending.max(fragment.margin_top);
            }
            first = false;
            pending = fragment.margin_bottom;
            flow.max_content = flow.max_content.max(fragment.max_content);
            let (x, height) = (fragment.x, fragment.height);
            fragment.place(&mut flow.rects, x, cursor);
            cursor += height;
        }

        if open_bottom && !first {
            flow.margin_bottom = pending;
        } else {
            cursor += pending;
        }
        // A box that establishes a formatting context grows to contain its floats (CSS 2 §10.6.7).
        let contains_floats = style.clips
            || style.float != Float::None
            || style.display == Display::InlineBlock
            || matches!(style.position, Position::Absolute | Position::Fixed);
        if contains_floats {
            cursor = floats.iter().map(|f| f.3).fold(cursor, f32::max);
        }
        flow.height = cursor;
        flow
    }

    /// Lays out a run of inline-level nodes into line boxes `width` wide
    /// (CSS 2 §9.4.2), shortened beside the floats in `bands`.
    fn inline(&self, nodes: &[NodeId], container: &Style, width: f32, bands: &[Band]) -> Fragment {
        let mut items = Vec::new();
        for node in nodes {
            self.inline_items(*node, container, width, &mut items);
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

        let mut fragment = Fragment::default();
        let mut line: Vec<(f32, Inline)> = Vec::new();
        let mut line_width = 0.0f32;
        let finish =
            |line: &mut Vec<(f32, Inline)>, line_width: &mut f32, fragment: &mut Fragment| {
                while matches!(line.last(), Some((_, Inline::Space { .. }))) {
                    if let Some((start, _)) = line.pop() {
                        *line_width = start;
                    }
                }
                if line.is_empty() {
                    return;
                }
                let height =
                    line.iter()
                        .map(|(_, item)| match item {
                            Inline::Word { line_height, .. }
                            | Inline::Space { line_height, .. } => *line_height,
                            Inline::Box { fragment, .. } => {
                                fragment.height + fragment.margin_top + fragment.margin_bottom
                            }
                            Inline::Break => 0.0,
                        })
                        .fold(0.0, f32::max);
                let top = fragment.height;
                let (left, right) = insets(top);
                let room = width - left - right;
                let shift = left
                    + match container.text_align {
                        TextAlign::Start => 0.0,
                        TextAlign::Center => ((room - *line_width) / 2.0).max(0.0),
                        TextAlign::End => (room - *line_width).max(0.0),
                    };
                for (start, item) in line.drain(..) {
                    match item {
                        Inline::Word { width, font_size, color, owner, .. } => {
                            if let Some(owner) = owner {
                                let area = Rect::area(owner, shift + start, top, width, height);
                                fragment.rects.push(area);
                            }
                            // The band between the baseline and the x-height, where most ink is.
                            let ink = font_size * 0.5;
                            fragment.rects.push(Rect {
                                x: shift + start,
                                y: top + (height - ink) / 2.0 + font_size * 0.06,
                                width,
                                height: ink,
                                color,
                                area: None,
                            });
                        }
                        Inline::Box { fragment: inner, .. } => {
                            // Atomic boxes sit on the bottom of the line.
                            let y = top + height - inner.height - inner.margin_bottom;
                            let x = shift + start + inner.x;
                            inner.place(&mut fragment.rects, x, y);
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
                | Inline::Box { width, .. } => *width,
                Inline::Break => {
                    if line.is_empty() {
                        // An empty line still takes up a line's height.
                        fragment.height += line_height(container);
                    }
                    finish(&mut line, &mut line_width, &mut fragment);
                    continue;
                }
            };
            let is_space = matches!(item, Inline::Space { .. });
            let (left, right) = insets(fragment.height);
            if !is_space && line_width + item_width > width - left - right + 0.5 && !line.is_empty()
            {
                finish(&mut line, &mut line_width, &mut fragment);
            }
            if is_space && line.is_empty() {
                continue;
            }
            line.push((line_width, item));
            line_width += item_width;
        }
        finish(&mut line, &mut line_width, &mut fragment);
        fragment
    }

    fn words(&self, text: &str, style: &Style, owner: Option<NodeId>, items: &mut Vec<Inline>) {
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
                });
                word.clear();
            }
        };
        for c in text.chars() {
            if c == '\n' && style.preserve_whitespace {
                flush(&mut word, items);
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
    fn inline_items(&self, id: NodeId, inherited: &Style, available: f32, items: &mut Vec<Inline>) {
        let element = match &self.document.node(id).data {
            NodeData::Text(text) => {
                let owner = self.document.node(id).parent.filter(|_| inherited.visible);
                return self.words(text, inherited, owner, items);
            }
            NodeData::Element(element) => element,
            _ => return,
        };
        let Some(style) = self.style(id) else { return };
        let name = element.name.as_str();
        if name == "br" {
            items.push(Inline::Break);
            return;
        }
        let replaced = self.intrinsic_size(id, element, style).is_some();
        if style.display == Display::Inline && !replaced {
            for child in self.children(id) {
                self.inline_items(child, style, available, items);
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
        let mut fragment = match self.intrinsic_size(id, element, style) {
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
            None => self.fit(id, available),
        };
        if name == "img" && style.visible {
            // Images are not decoded yet: a neutral placeholder of the right size.
            let (width, height) = (fragment.width, fragment.height);
            fragment.rects.push(Rect {
                x: 0.0,
                y: 0.0,
                width,
                height,
                color: Color { r: 200, g: 200, b: 200, a: 255 },
                area: None,
            });
        }
        let margins = self.horizontal_margins(id, available);
        let width = fragment.width + margins;
        items.push(Inline::Box { fragment, width });
    }

    /// The text a form control shows, and whether it is a placeholder.
    fn control_text(&self, element: &Element) -> Option<(String, bool)> {
        let kind = element.attribute("type").map(str::to_ascii_lowercase);
        match (element.name.as_str(), kind.as_deref()) {
            ("input", Some("submit")) => {
                Some((element.attribute("value").unwrap_or("Submit").to_owned(), false))
            }
            ("input", Some("reset")) => {
                Some((element.attribute("value").unwrap_or("Reset").to_owned(), false))
            }
            ("input", Some("button")) => {
                Some((element.attribute("value").unwrap_or("").to_owned(), false))
            }
            ("input", Some("checkbox" | "radio" | "range" | "hidden")) => None,
            ("input", _) => match element.current_value().filter(|value| !value.is_empty()) {
                Some(value) => Some((value.to_owned(), false)),
                None => element.attribute("placeholder").map(|text| (text.to_owned(), true)),
            },
            _ => None,
        }
    }

    /// The content-box size of a replaced element or form control, if it has
    /// one of its own. Sizes are Chromium's defaults.
    fn intrinsic_size(&self, id: NodeId, element: &Element, style: &Style) -> Option<(f32, f32)> {
        let attribute =
            |name: &str| element.attribute(name).and_then(|value| value.trim().parse::<f32>().ok());
        let kind = element.attribute("type").map(str::to_ascii_lowercase);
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
                    .or(element.attribute("multiple").map(|_| 4.0));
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
        let kind = element.attribute("type").map(str::to_ascii_lowercase);
        let fraction = |default: f32| {
            let number = |name: &str, default: f32| {
                element.attribute(name).and_then(|v| v.parse::<f32>().ok()).unwrap_or(default)
            };
            let (min, max) = (number("min", 0.0), number("max", default));
            let value = element
                .current_value()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or((min + max) / 2.0);
            if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 }
        };
        let mut fill = |x: f32, y: f32, width: f32, height: f32, color: Color| {
            rects.push(Rect { x, y, width, height, color, area: None })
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
                if element.attribute("value").is_some() {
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
            ("select", _) if element.attribute("multiple").is_none() => {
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

    /// A flex container (CSS Flexbox §9). Appends the items to `output`,
    /// relative to the content box, and returns the content height and the
    /// max-content width.
    fn flex(
        &self,
        id: NodeId,
        style: &Style,
        width: f32,
        height: Option<f32>,
        output: &mut Vec<Rect>,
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
                let Some(item) = self.style(*node).filter(|_| self.element(*node).is_some()) else {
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
                    (None, None) => {
                        self.block(*node, width, Forced::default()).max_content - margins
                    }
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
                .map(|item| {
                    match self.style(item.node).filter(|_| self.element(item.node).is_some()) {
                        Some(item_style) => {
                            let forced = Forced { width: Some(item.used), ..Forced::default() };
                            let stretch = item_style.align_self.unwrap_or(style.align_items)
                                == Align::Stretch
                                && item_style.height == Size::Auto;
                            (self.block(item.node, item.used + item.margins, forced), stretch)
                        }
                        None => {
                            let mut fragment =
                                self.inline(&[item.node], style, item.used.max(1.0), &[]);
                            fragment.width = item.used;
                            (fragment, false)
                        }
                    }
                })
                .collect();
            let outer_height = |fragment: &Fragment| {
                fragment.height + fragment.margin_top + fragment.margin_bottom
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
                    let forced = Forced {
                        width: Some(item.used),
                        height: Some(line_height - fragment.margin_top - fragment.margin_bottom),
                        center: false,
                    };
                    fragments[index].0 = self.block(item.node, item.used + item.margins, forced);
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
                let (dx, dy) = (x + fragment.x, y + offset.max(0.0) + fragment.margin_top);
                fragment.place(output, dx, dy);
                x += item.used + item.margins + column_gap + between;
                if item.auto_right {
                    x += auto_share;
                }
            }
            y += line_height;
        }
        (y, max_content)
    }

    fn flex_column(
        &self,
        items: &[NodeId],
        style: &Style,
        width: f32,
        height: Option<f32>,
        output: &mut Vec<Rect>,
    ) -> (f32, f32) {
        let mut fragments = Vec::new();
        let mut max_content = 0.0f32;
        for node in items {
            let Some(item) = self.style(*node).filter(|_| self.element(*node).is_some()) else {
                let fragment = self.inline(&[*node], style, width, &[]);
                max_content = max_content.max(fragment.max_content);
                fragments.push((fragment, Align::Start));
                continue;
            };
            let align = item.align_self.unwrap_or(style.align_items);
            // Stretched items fill the width; others are as wide as their content.
            let fragment = if align == Align::Stretch {
                self.block(*node, width, Forced::default())
            } else {
                self.fit(*node, width)
            };
            max_content = max_content.max(fragment.max_content);
            fragments.push((fragment, align));
        }
        let gaps = style.gap[0] * fragments.len().saturating_sub(1) as f32;
        let total: f32 =
            fragments.iter().map(|(f, _)| f.height + f.margin_top + f.margin_bottom).sum::<f32>()
                + gaps;
        let free = height.map_or(0.0, |height| (height - total).max(0.0));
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
            y += fragment.margin_top;
            let (height, margin_bottom) = (fragment.height, fragment.margin_bottom);
            fragment.place(output, x, y);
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
        output: &mut Vec<Rect>,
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
        let span = |cell: NodeId| {
            self.element(cell)
                .and_then(|e| e.attribute("colspan"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(1)
                .max(1)
        };
        let grid: Vec<Vec<NodeId>> = rows
            .iter()
            .map(|row| {
                self.children(*row)
                    .into_iter()
                    .filter(|cell| self.style(*cell).is_some_and(|s| s.inner == Inner::TableCell))
                    .collect()
            })
            .collect();
        let columns = grid
            .iter()
            .map(|cells| cells.iter().map(|cell| span(*cell)).sum::<usize>())
            .max()
            .unwrap_or(0);
        let spacing = if style.border_collapse { 0.0 } else { style.border_spacing };

        // Each column is as wide as its widest cell would like to be.
        let mut widths = vec![0.0f32; columns];
        let wanted = |cell: NodeId| self.block(cell, available, Forced::default()).max_content;
        for cells in &grid {
            let mut column = 0;
            for cell in cells {
                if span(*cell) == 1 {
                    widths[column] = widths[column].max(wanted(*cell));
                }
                column += span(*cell);
            }
        }
        for cells in &grid {
            let mut column = 0;
            for cell in cells {
                let span = span(*cell);
                if span > 1 {
                    let have: f32 = widths[column..column + span].iter().sum::<f32>()
                        + spacing * (span - 1) as f32;
                    let missing = wanted(*cell) - have;
                    if missing > 0.0 {
                        for width in &mut widths[column..column + span] {
                            *width += missing / span as f32;
                        }
                    }
                }
                column += span;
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
            fragment.place(output, x, y);
            y += height;
        }
        y += spacing;
        for (row, cells) in rows.iter().zip(&grid) {
            // Lay out the cells once for their heights, then again at the row's height.
            let mut placed = Vec::new();
            let mut column = 0;
            for cell in cells {
                let span = span(*cell);
                let x = spacing + widths[..column].iter().sum::<f32>() + spacing * column as f32;
                let width =
                    widths[column..column + span].iter().sum::<f32>() + spacing * (span - 1) as f32;
                placed.push((*cell, x, width));
                column += span;
            }
            let height = placed
                .iter()
                .map(|(cell, _, width)| {
                    self.block(*cell, *width, Forced { width: Some(*width), ..Forced::default() })
                        .height
                })
                .fold(0.0, f32::max);
            if let Some(background) =
                self.style(*row).map(|style| style.background).filter(|color| color.a > 0)
            {
                output.push(Rect {
                    x: spacing,
                    y,
                    width: used - 2.0 * spacing,
                    height,
                    color: background,
                    area: None,
                });
            }
            for (cell, x, width) in placed {
                // Cells are as tall as their row, with the content centered (the default vertical-align).
                let forced = Forced { width: Some(width), height: Some(height), center: true };
                self.block(cell, width, forced).place(output, x, y);
            }
            y += height + spacing;
        }
        (y, used)
    }
}
