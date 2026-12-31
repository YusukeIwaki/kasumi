//! Which text is rendered, and how its white space collapses.
//!
//! The accessibility tree does not use the layout, so lines are approximated
//! from `display`: text flows on one line until a block-level box starts or ends.

use crate::dom::{Document, NodeData, NodeId};
use crate::style::{Display, Styles};

/// Elements that are replaced or atomic inline boxes: content before and after
/// them is on the same line, but white space does not collapse across them.
const ATOMIC_INLINE: &[&str] = &[
    "img", "input", "select", "textarea", "button", "meter", "progress", "iframe", "video",
    "canvas", "object", "embed", "svg", "math",
];

/// The rendered, visible text of each text node, indexed by [`NodeId::index`].
pub(super) struct RenderedText(Vec<Option<Rendered>>);

struct Rendered {
    text: String,
    exposed: bool,
}

impl RenderedText {
    /// The text as laid out.
    pub fn get(&self, node: NodeId) -> Option<&str> {
        self.0.get(node.index())?.as_ref().map(|rendered| rendered.text.as_str())
    }

    /// The text as exposed in the accessibility tree. Chromium leaves out a
    /// lone space that sits next to an inline-block box, such as a form
    /// control, or next to an svg or a formula.
    pub fn exposed(&self, node: NodeId) -> Option<&str> {
        let rendered = self.0.get(node.index())?.as_ref()?;
        rendered.exposed.then_some(rendered.text.as_str())
    }
}

/// The state of the line being filled.
struct Line {
    /// The run that ends the line so far, if the line ends with collapsible text.
    last_text: Option<usize>,
    /// A space here would collapse away: the line is empty or already ends with one.
    after_space: bool,
    /// The previous thing on the line is an inline-block box, an svg or a formula.
    after_inline_block: bool,
}

impl Line {
    fn start() -> Line {
        Line { last_text: None, after_space: true, after_inline_block: false }
    }

    fn after_box(inline_block: bool) -> Line {
        Line { last_text: None, after_space: false, after_inline_block: inline_block }
    }
}

struct Run {
    node: NodeId,
    text: String,
    visible: bool,
    exposed: bool,
}

struct Walker<'a> {
    document: &'a Document,
    styles: &'a Styles,
    runs: Vec<Run>,
}

pub(super) fn render(document: &Document, styles: &Styles, root: NodeId) -> RenderedText {
    let mut walker = Walker { document, styles, runs: Vec::new() };
    let mut line = Line::start();
    walker.element_children(root, &mut line);
    walker.end_line(&mut line);

    let mut rendered: Vec<Option<Rendered>> = (0..document.len()).map(|_| None).collect();
    for run in walker.runs {
        if run.visible && !run.text.is_empty() {
            rendered[run.node.index()] = Some(Rendered { text: run.text, exposed: run.exposed });
        }
    }
    RenderedText(rendered)
}

/// CSS Text §4.1.1, phase I for `white-space: normal`: runs of white space become one space.
pub(super) fn collapse(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for c in text.chars() {
        let space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
        if !space {
            output.push(c);
        } else if !output.ends_with(' ') {
            output.push(' ');
        }
    }
    output
}

impl Walker<'_> {
    /// CSS Text §4.1.2: a collapsible space at the end of a line is removed.
    fn end_line(&mut self, line: &mut Line) {
        if let Some(last) = line.last_text
            && self.runs[last].text.ends_with(' ')
        {
            self.runs[last].text.pop();
        }
        *line = Line::start();
    }

    fn element_children(&mut self, parent: NodeId, line: &mut Line) {
        let Some(style) = self.styles.get(parent).copied() else {
            return;
        };
        let blockify = style.display == Display::Flex;
        for child in self.document.node(parent).children.clone() {
            match &self.document.node(child).data {
                NodeData::Text(text) => {
                    let text = match super::mathml::italic(self.document, parent, text) {
                        Some(italic) => italic.to_string(),
                        None => text.clone(),
                    };
                    if !blockify {
                        self.text(child, &text, style.preserve_whitespace, style.visible, line);
                    } else if !text.trim_matches(|c: char| c.is_ascii_whitespace()).is_empty() {
                        // Text directly in a flex container is an anonymous flex item;
                        // white space alone makes none (CSS Flexbox §4).
                        self.end_line(line);
                        self.text(child, &text, style.preserve_whitespace, style.visible, line);
                        self.end_line(line);
                    }
                }
                NodeData::Element(_) => self.element(child, blockify, line),
                _ => {}
            }
        }
    }

    fn text(&mut self, node: NodeId, text: &str, preserve: bool, visible: bool, line: &mut Line) {
        if preserve {
            self.runs.push(Run { node, text: text.to_owned(), visible, exposed: true });
            *line = Line::after_box(false);
            return;
        }
        let mut text = collapse(text);
        if line.after_space && text.starts_with(' ') {
            text.remove(0);
        }
        if text.is_empty() {
            return;
        }
        let exposed = !(text == " " && line.after_inline_block);
        line.after_space = text.ends_with(' ');
        line.after_inline_block = false;
        line.last_text = Some(self.runs.len());
        self.runs.push(Run { node, text, visible, exposed });
    }

    fn element(&mut self, node: NodeId, blockify: bool, line: &mut Line) {
        let Some(style) = self.styles.get(node) else {
            return;
        };
        let name = self.document.element(node).map_or("", |element| element.name.as_str());
        let display = match style.display {
            display if blockify && display.is_inline_level() => Display::Block,
            display => display,
        };
        match display {
            Display::None => {}
            Display::Contents => self.element_children(node, line),
            Display::Inline if name == "br" => self.end_line(line),
            Display::Inline if !ATOMIC_INLINE.contains(&name) => self.element_children(node, line),
            Display::Inline | Display::InlineBlock => {
                let mut inner = Line::start();
                self.element_children(node, &mut inner);
                self.end_line(&mut inner);
                // Chromium keeps a lone space next to an image, but not next
                // to an inline-block box, an svg or a formula.
                let inline_block =
                    display == Display::InlineBlock || matches!(name, "svg" | "math");
                if inline_block
                    && let Some(last) = line.last_text
                    && self.runs[last].text == " "
                {
                    self.runs[last].exposed = false;
                }
                *line = Line::after_box(inline_block);
            }
            Display::Block | Display::ListItem | Display::Flex => {
                self.end_line(line);
                let mut inner = Line::start();
                self.element_children(node, &mut inner);
                self.end_line(&mut inner);
            }
        }
    }
}
