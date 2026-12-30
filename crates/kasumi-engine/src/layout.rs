//! Layout: turns the styled DOM into a display list of filled rectangles.
//!
//! This is deliberately coarse. Screenshots are compared with Chromium at a
//! quarter of the size and blurred, so only where things are and how dark
//! they are matters. Text is not drawn as glyphs: each word becomes a bar
//! whose width comes from average character widths.
//!
//! Implemented: block and inline flow with margin collapsing (CSS 2 §8-10).
//! Not yet: flex, grid, tables, floats and positioning, which lay out as blocks
//! or are skipped.

use crate::dom::{Document, NodeData, NodeId};
use crate::style::{
    BOTTOM, Color, Display, LEFT, ListStyle, RIGHT, Size, Style, Styles, TOP, TextAlign,
};

pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: Color,
}

/// Elements laid out as one box with a size of their own.
const REPLACED: &[&str] =
    &["img", "input", "select", "textarea", "iframe", "video", "canvas", "object", "embed", "svg"];

/// `line-height: normal` as a multiple of the font size, for common fonts.
const NORMAL_LINE_HEIGHT: f32 = 1.15;

/// The laid-out contents of a box, positioned relative to its border box.
#[derive(Default)]
struct Fragment {
    rects: Vec<Rect>,
    /// The border-box height.
    height: f32,
    /// The widest extent of the content, for shrink-to-fit sizing.
    content_width: f32,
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
}

enum Inline {
    Word { width: f32, font_size: f32, line_height: f32, color: Color },
    Space { width: f32, line_height: f32 },
    Box { fragment: Fragment, width: f32 },
    Break,
}

struct Layout<'a> {
    document: &'a Document,
    styles: &'a Styles,
}

/// Lays out the document for a viewport `width` pixels wide and returns what
/// to paint, back to front, and the canvas background.
pub(crate) fn layout(document: &Document, styles: &Styles, width: f32) -> (Vec<Rect>, Color) {
    let layout = Layout { document, styles };
    let Some(html) = document.child_element(Document::ROOT, "html") else {
        return (Vec::new(), Color::WHITE);
    };
    let mut fragment = layout.block(html, 0.0, width);
    fragment.translate(0.0, fragment.margin_top);

    // CSS Backgrounds §2.11.1: the root's background, or else the body's, covers the canvas.
    let background = [Some(html), document.child_element(html, "body")]
        .into_iter()
        .flatten()
        .filter_map(|node| styles.get(node))
        .map(|style| style.background)
        .find(|color| color.a > 0)
        .unwrap_or(Color::WHITE);
    (fragment.rects, background)
}

/// An approximation of the advance width of `text`, in pixels.
fn text_width(text: &str, style: &Style) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            _ if style.monospace => 0.6,
            ' ' | '\u{a0}' => 0.27,
            'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|'
            | '(' | ')' => 0.3,
            'm' | 'w' | 'M' | 'W' => 0.8,
            _ if c.is_ascii_uppercase() => 0.66,
            _ if c.is_ascii() => 0.5,
            // CJK and other wide scripts are set on a square.
            _ if c as u32 >= 0x2e80 => 0.914,
            _ => 0.55,
        })
        .sum();
    let face = if style.serif && !style.monospace { 0.86 } else { 1.0 };
    em * style.font_size * face * if style.bold { 1.06 } else { 1.0 }
}

fn is_wide(c: char) -> bool {
    c as u32 >= 0x2e80
}

impl Layout<'_> {
    fn style(&self, id: NodeId) -> Option<&Style> {
        self.styles.get(id)
    }

    /// The children that generate boxes, with `display: contents` flattened.
    fn box_children(&self, id: NodeId, output: &mut Vec<NodeId>) {
        for child in &self.document.node(id).children {
            match (&self.document.node(*child).data, self.style(*child)) {
                (NodeData::Text(_), _) => output.push(*child),
                (NodeData::Element(_), Some(style)) => match style.display {
                    Display::None => {}
                    _ if style.out_of_flow => {}
                    Display::Contents => self.box_children(*child, output),
                    _ => output.push(*child),
                },
                _ => {}
            }
        }
    }

    fn is_inline_level(&self, id: NodeId) -> bool {
        match &self.document.node(id).data {
            NodeData::Text(_) => true,
            _ => self.style(id).is_some_and(|style| style.display.is_inline_level()),
        }
    }

    /// Lays out a block-level box whose containing block is `available` wide,
    /// with its border box starting at `x`.
    fn block(&self, id: NodeId, x: f32, available: f32) -> Fragment {
        let Some(style) = self.style(id) else { return Fragment::default() };
        let name = self.document.element(id).map_or("", |element| element.name.as_str());
        let padding: Vec<f32> = style.padding.iter().map(|size| size.resolve(available)).collect();
        let border = style.border;
        let edges = padding[LEFT] + padding[RIGHT] + border[LEFT] + border[RIGHT];

        // CSS 2 §10.3.3: width, then the margins take up the rest.
        let margin_left = style.margin[LEFT].resolve(available);
        let margin_right = style.margin[RIGHT].resolve(available);
        let mut width = match style.width.resolve_or(available) {
            Some(width) if style.border_box => width,
            Some(width) => width + edges,
            None => (available - margin_left - margin_right).max(edges),
        };
        if let Some(max) = style.max_width.resolve_or(available) {
            width = width.min(if style.border_box { max } else { max + edges });
        }
        let free = available - width - margin_left - margin_right;
        let offset = match (style.margin[LEFT], style.margin[RIGHT]) {
            (Size::Auto, Size::Auto) => free.max(0.0) / 2.0,
            (Size::Auto, _) => free.max(0.0),
            _ => margin_left,
        };
        let x = x + offset;
        let content_x = x + border[LEFT] + padding[LEFT];
        let content_width = (width - edges).max(0.0);

        let mut fragment = Fragment {
            margin_top: style.margin[TOP].resolve(available),
            margin_bottom: style.margin[BOTTOM].resolve(available),
            ..Fragment::default()
        };
        let top_edge = border[TOP] + padding[TOP];
        let mut cursor = top_edge;
        // The bottom margin of the previous block child, waiting to collapse.
        let mut pending = 0.0f32;
        let mut first = true;

        let mut children = Vec::new();
        self.box_children(id, &mut children);
        let mut index = 0;
        while index < children.len() {
            if self.is_inline_level(children[index]) {
                // Consecutive inline-level children share an anonymous block.
                let end = (index..children.len())
                    .find(|i| !self.is_inline_level(children[*i]))
                    .unwrap_or(children.len());
                let mut lines = self.inline(&children[index..end], style, content_x, content_width);
                index = end;
                if lines.height > 0.0 {
                    cursor += pending;
                    pending = 0.0;
                    first = false;
                    lines.translate(0.0, cursor);
                    cursor += lines.height;
                    fragment.content_width = fragment.content_width.max(lines.content_width);
                    fragment.rects.append(&mut lines.rects);
                }
                continue;
            }
            let mut child = self.block(children[index], content_x, content_width);
            index += 1;
            // CSS 2 §8.3.1: adjoining vertical margins collapse to the larger one.
            if first && top_edge == 0.0 {
                fragment.margin_top = fragment.margin_top.max(child.margin_top);
            } else {
                cursor += pending.max(child.margin_top);
            }
            first = false;
            child.translate(0.0, cursor);
            cursor += child.height;
            pending = child.margin_bottom;
            fragment.content_width = fragment.content_width.max(child.content_width);
            fragment.rects.append(&mut child.rects);
        }

        let bottom_edge = border[BOTTOM] + padding[BOTTOM];
        let explicit_height = style
            .height
            .resolve_or(0.0)
            .map(|height| if style.border_box { height } else { height + top_edge + bottom_edge });
        let height = match explicit_height {
            Some(height) => height,
            None if bottom_edge == 0.0 && !first => {
                fragment.margin_bottom = fragment.margin_bottom.max(pending);
                cursor
            }
            None => cursor + pending + bottom_edge,
        };
        fragment.height = height;
        fragment.content_width += edges;

        let mut own = Vec::new();
        if style.visible {
            if style.background.a > 0 && name != "html" && name != "body" {
                own.push(Rect { x, y: 0.0, width, height, color: style.background });
            }
            let color = |side: usize| style.border_color[side].unwrap_or(style.color);
            for (side, rect) in [
                (TOP, (x, 0.0, width, border[TOP])),
                (BOTTOM, (x, height - border[BOTTOM], width, border[BOTTOM])),
                (LEFT, (x, 0.0, border[LEFT], height)),
                (RIGHT, (x + width - border[RIGHT], 0.0, border[RIGHT], height)),
            ] {
                if border[side] > 0.0 {
                    own.push(Rect {
                        x: rect.0,
                        y: rect.1,
                        width: rect.2,
                        height: rect.3,
                        color: color(side),
                    });
                }
            }
            if style.display == Display::ListItem && style.list_style != ListStyle::None {
                // The marker sits in the padding of the list, beside the first line.
                let size = style.font_size * 0.35;
                let line = style.line_height.unwrap_or(style.font_size * NORMAL_LINE_HEIGHT);
                let numbered = !matches!(
                    style.list_style,
                    ListStyle::Disc | ListStyle::Circle | ListStyle::Square
                );
                let marker_width = if numbered { style.font_size * 0.8 } else { size };
                own.push(Rect {
                    x: x - style.font_size * 0.6 - marker_width,
                    y: top_edge + (line - size) / 2.0,
                    width: marker_width,
                    height: size,
                    color: Color { a: 200, ..style.color },
                });
            }
        }
        own.append(&mut fragment.rects);
        fragment.rects = own;
        fragment
    }

    /// Lays out a run of inline-level nodes into line boxes `width` wide (CSS 2 §9.4.2).
    fn inline(&self, nodes: &[NodeId], container: &Style, x: f32, width: f32) -> Fragment {
        let mut items = Vec::new();
        for node in nodes {
            self.inline_items(*node, container, width, &mut items);
        }
        // Spaces at the start and end of the run do not take up room.
        while matches!(items.last(), Some(Inline::Space { .. })) {
            items.pop();
        }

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
                let shift = match container.text_align {
                    TextAlign::Start => 0.0,
                    TextAlign::Center => ((width - *line_width) / 2.0).max(0.0),
                    TextAlign::End => (width - *line_width).max(0.0),
                };
                let top = fragment.height;
                for (start, item) in line.drain(..) {
                    match item {
                        Inline::Word { width, font_size, color, .. } => {
                            // The band between the baseline and the x-height, where most ink is.
                            let ink = font_size * 0.5;
                            fragment.rects.push(Rect {
                                x: x + shift + start,
                                y: top + (height - ink) / 2.0 + font_size * 0.06,
                                width,
                                height: ink,
                                color,
                            });
                        }
                        Inline::Box { fragment: mut inner, .. } => {
                            // Atomic boxes sit on the bottom of the line.
                            inner.translate(
                                x + shift + start,
                                top + height - inner.height - inner.margin_bottom,
                            );
                            fragment.rects.append(&mut inner.rects);
                        }
                        Inline::Space { .. } | Inline::Break => {}
                    }
                }
                fragment.height += height;
                fragment.content_width = fragment.content_width.max(*line_width);
                *line_width = 0.0;
            };

        for item in items {
            let item_width = match &item {
                Inline::Word { width, .. }
                | Inline::Space { width, .. }
                | Inline::Box { width, .. } => *width,
                Inline::Break => {
                    finish(&mut line, &mut line_width, &mut fragment);
                    continue;
                }
            };
            let is_space = matches!(item, Inline::Space { .. });
            if !is_space && line_width + item_width > width + 0.5 && !line.is_empty() {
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

    /// Flattens an inline-level node into words, spaces and atomic boxes.
    fn inline_items(&self, id: NodeId, inherited: &Style, available: f32, items: &mut Vec<Inline>) {
        let element = match &self.document.node(id).data {
            NodeData::Text(text) => {
                let line_height =
                    inherited.line_height.unwrap_or(inherited.font_size * NORMAL_LINE_HEIGHT);
                // Glyphs cover roughly half of their band; bold text covers more.
                let alpha = if !inherited.visible {
                    0
                } else if inherited.bold {
                    170
                } else {
                    130
                };
                let color = Color {
                    a: (u16::from(inherited.color.a) * alpha / 255) as u8,
                    ..inherited.color
                };
                let mut word = String::new();
                let flush = |word: &mut String, items: &mut Vec<Inline>| {
                    if !word.is_empty() {
                        let width = text_width(word, inherited);
                        items.push(Inline::Word {
                            width,
                            font_size: inherited.font_size,
                            line_height,
                            color,
                        });
                        word.clear();
                    }
                };
                for c in text.chars() {
                    if c == '\n' && inherited.preserve_whitespace {
                        flush(&mut word, items);
                        items.push(Inline::Break);
                    } else if c.is_ascii_whitespace() {
                        flush(&mut word, items);
                        // CSS Text §4.1.1: consecutive spaces collapse.
                        if inherited.preserve_whitespace
                            || !matches!(items.last(), Some(Inline::Space { .. }))
                        {
                            items.push(Inline::Space {
                                width: text_width(" ", inherited),
                                line_height,
                            });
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
                return;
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
        if style.display == Display::Inline && !REPLACED.contains(&name) {
            let mut children = Vec::new();
            self.box_children(id, &mut children);
            for child in children {
                self.inline_items(child, style, available, items);
            }
            return;
        }

        // An atomic inline-level box (CSS 2 §10.3.9): shrink-to-fit unless sized.
        let attribute_px = |attribute: &str| {
            element.attribute(attribute).and_then(|value| value.trim().parse::<f32>().ok())
        };
        let control_type = element.attribute("type").map(str::to_ascii_lowercase);
        let intrinsic = match (name, control_type.as_deref()) {
            ("img", _) => {
                Some((attribute_px("width").unwrap_or(0.0), attribute_px("height").unwrap_or(0.0)))
            }
            ("input", Some("checkbox" | "radio")) => Some((13.0, 13.0)),
            ("input", Some("submit" | "reset" | "button")) => None,
            ("input", Some("range")) => Some((129.0, 16.0)),
            ("input", _) => Some((147.0, 15.0)),
            ("textarea", _) => Some((160.0, 30.0)),
            ("select", _) => Some((60.0, 15.0)),
            _ => None,
        };
        let mut fragment = self.block(id, 0.0, available);
        let edges = style.border[LEFT]
            + style.border[RIGHT]
            + style.padding[LEFT].resolve(available)
            + style.padding[RIGHT].resolve(available);
        let vertical = style.border[TOP]
            + style.border[BOTTOM]
            + style.padding[TOP].resolve(available)
            + style.padding[BOTTOM].resolve(available);
        let width = match (style.width.resolve_or(available), intrinsic) {
            (Some(width), _) => {
                if style.border_box {
                    width
                } else {
                    width + edges
                }
            }
            (None, Some((width, _))) => width + edges,
            (None, None) => fragment.content_width,
        };
        if let (Some((_, height)), None) = (intrinsic, style.height.resolve_or(0.0)) {
            fragment.height = height + vertical;
        }
        // The box was laid out at the full width; fit its own rectangles to the final size.
        let full = fragment.rects.iter().map(|rect| rect.width).fold(0.0, f32::max);
        for rect in &mut fragment.rects {
            if rect.x == 0.0 && rect.width == full && full > width {
                rect.width = width;
            } else if rect.x + rect.width >= full - 0.5 && rect.width <= style.border[RIGHT] {
                rect.x = width - rect.width;
            }
            if rect.y == 0.0 && rect.height > fragment.height {
                rect.height = fragment.height;
            }
        }
        if name == "img" && style.visible {
            // Images are not decoded yet: a neutral placeholder of the right size.
            fragment.rects.push(Rect {
                x: 0.0,
                y: 0.0,
                width,
                height: fragment.height,
                color: Color { r: 200, g: 200, b: 200, a: 255 },
            });
        }
        let margins =
            style.margin[LEFT].resolve(available) + style.margin[RIGHT].resolve(available);
        fragment.translate(style.margin[LEFT].resolve(available), 0.0);
        items.push(Inline::Box { fragment, width: width + margins });
    }
}
