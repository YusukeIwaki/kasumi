//! Which text is rendered, and how its white space collapses.
//!
//! The accessibility tree does not use the layout, so lines are approximated
//! from `display`: text flows on one line until a block-level box starts or ends.

use std::collections::HashMap;

use crate::css::PseudoElement;
use crate::dom::{Document, Namespace, NodeData, NodeId};
use crate::style::{Display, Inner, Piece, Style, Styles, TextTransform};

/// Elements that are replaced or atomic inline boxes: content before and after
/// them is on the same line, but white space does not collapse across them.
const ATOMIC_INLINE: &[&str] = &[
    "img", "input", "select", "textarea", "button", "meter", "progress", "iframe", "video",
    "canvas", "object", "embed", "svg", "math",
];

/// The rendered, visible text of each text node, indexed by [`NodeId::index`],
/// and of each piece of generated content.
pub(crate) struct RenderedText {
    nodes: Vec<Option<Rendered>>,
    generated: HashMap<(usize, PseudoElement, usize), Rendered>,
}

/// Where a run of text comes from.
#[derive(Clone, Copy)]
enum Source {
    Node(NodeId),
    /// A piece of the content of a pseudo-element of the element.
    Generated(NodeId, PseudoElement, usize),
}

struct Rendered {
    text: String,
    exposed: bool,
}

impl RenderedText {
    /// Render once per revision, keeping whitespace at inline boundaries in
    /// the context of the whole document even when a single span is read.
    pub(crate) fn for_document(document: &Document, styles: &Styles) -> Self {
        let root = document.child_element(Document::ROOT, "html").unwrap_or(Document::ROOT);
        render(document, styles, root)
    }

    /// HTML §3.2.7: rendered text collection steps. Adjacent required
    /// breaks combine by maximum; literal breaks from br and pre do not.
    /// None tells the DOM getter to fall back to textContent.
    pub(crate) fn inner_text(
        &self,
        document: &Document,
        styles: &Styles,
        id: NodeId,
    ) -> Option<String> {
        let mut ancestor = Some(id);
        while let Some(node) = ancestor {
            if styles.get(node)?.display == Display::None {
                return None;
            }
            ancestor = document.parent_element(node);
        }
        let mut output = String::new();
        let mut pending = 0;
        self.collect(document, styles, id, &mut output, &mut pending);
        Some(output)
    }

    fn collect(
        &self,
        document: &Document,
        styles: &Styles,
        parent: NodeId,
        output: &mut String,
        pending: &mut usize,
    ) {
        for &child in &document.node(parent).children {
            let mut append = |text: &str| {
                if !output.is_empty() {
                    output.extend(std::iter::repeat_n('\n', *pending));
                }
                *pending = 0;
                output.push_str(text);
            };
            if let Some(text) = self.get(child) {
                append(text);
                continue;
            }
            let Some(element) = document.element(child) else { continue };
            let Some(style) = styles.get(child) else { continue };
            if style.display == Display::None {
                continue;
            }
            if element.is_html("br") && style.visible {
                append("\n");
                continue;
            }
            let breaks = if !style.visible || style.display == Display::Contents {
                0
            } else if element.is_html("p") {
                2
            } else {
                usize::from(!style.display.is_inline_level())
            };
            *pending = (*pending).max(breaks);
            self.collect(document, styles, child, output, pending);
            *pending = (*pending).max(breaks);
        }
    }

    /// The text as laid out.
    pub fn get(&self, node: NodeId) -> Option<&str> {
        self.nodes.get(node.index())?.as_ref().map(|rendered| rendered.text.as_str())
    }

    /// The text of a piece of generated content, as laid out.
    pub fn generated(&self, node: NodeId, pseudo: PseudoElement, piece: usize) -> Option<&str> {
        self.generated.get(&(node.index(), pseudo, piece)).map(|rendered| rendered.text.as_str())
    }

    /// The text as exposed in the accessibility tree. Chromium leaves out a
    /// lone space that sits next to an inline-block box, such as a form
    /// control, or next to an svg or a formula.
    pub fn exposed(&self, node: NodeId) -> Option<&str> {
        let rendered = self.nodes.get(node.index())?.as_ref()?;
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
    /// The last character of the text before, for `text-transform: capitalize`.
    previous: Option<char>,
}

impl Line {
    fn start() -> Line {
        Line { last_text: None, after_space: true, after_inline_block: false, previous: None }
    }

    fn after_box(inline_block: bool) -> Line {
        Line {
            last_text: None,
            after_space: false,
            after_inline_block: inline_block,
            previous: None,
        }
    }
}

struct Run {
    source: Source,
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

    let mut nodes: Vec<Option<Rendered>> = (0..document.len()).map(|_| None).collect();
    let mut generated = HashMap::new();
    for run in walker.runs {
        if !run.visible || run.text.is_empty() {
            continue;
        }
        let rendered = Rendered { text: run.text, exposed: run.exposed };
        match run.source {
            Source::Node(node) => nodes[node.index()] = Some(rendered),
            Source::Generated(node, pseudo, piece) => {
                generated.insert((node.index(), pseudo, piece), rendered);
            }
        }
    }
    RenderedText { nodes, generated }
}

/// CSS Text §2.1 `text-transform`. `previous` is the character before the
/// text: `capitalize` raises the first letter of each word, and a word does
/// not start after a letter, a digit or an apostrophe.
pub(super) fn transform(text: &str, transform: TextTransform, previous: Option<char>) -> String {
    match transform {
        TextTransform::None => text.to_owned(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut output = String::with_capacity(text.len());
            let mut previous = previous;
            for c in text.chars() {
                let inside =
                    previous.is_some_and(|p| p.is_alphanumeric() || p == '\'' || p == '\u{2019}');
                if c.is_alphabetic() && !inside {
                    output.extend(c.to_uppercase());
                } else {
                    output.push(c);
                }
                previous = Some(c);
            }
            output
        }
    }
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

/// CSS Text §4.1.1 for `white-space: pre-line`: line breaks are kept, and the
/// spaces around them are removed.
fn collapse_lines(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        let line = collapse(line);
        if index == 0 {
            output.push_str(&line);
        } else {
            output.truncate(output.trim_end_matches(' ').len());
            output.push('\n');
            output.push_str(line.trim_start_matches(' '));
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
        // The children of a flex or grid container are blockified, whether
        // the container itself is block-level or inline-level.
        let blockify = matches!(style.inner, Inner::Flex | Inner::Grid);
        self.generated(parent, PseudoElement::Before, blockify, line);
        for child in self.document.node(parent).children.clone() {
            match &self.document.node(child).data {
                NodeData::Text(text) => {
                    let text = match super::mathml::italic(self.document, parent, text) {
                        Some(italic) => italic.to_string(),
                        None => text.clone(),
                    };
                    if !blockify {
                        self.text(Source::Node(child), &text, &style, line);
                    } else if !text.trim_matches(|c: char| c.is_ascii_whitespace()).is_empty() {
                        // Text directly in a flex container is an anonymous flex item;
                        // white space alone makes none (CSS Flexbox §4).
                        self.end_line(line);
                        self.text(Source::Node(child), &text, &style, line);
                        self.end_line(line);
                    }
                }
                NodeData::Element(_) => self.element(child, blockify, line),
                _ => {}
            }
        }
        self.generated(parent, PseudoElement::After, blockify, line);
    }

    /// The content of `::before` or `::after`, where the box of the
    /// pseudo-element is: first or last in its element.
    fn generated(&mut self, node: NodeId, pseudo: PseudoElement, blockify: bool, line: &mut Line) {
        let Some(generated) = self.styles.generated(node, pseudo) else {
            return;
        };
        let style = generated.style;
        let block = match style.display {
            Display::None => return,
            display => blockify || !(display.is_inline_level() || display == Display::Contents),
        };
        if block {
            self.end_line(line);
        }
        for (index, piece) in generated.pieces.iter().enumerate() {
            match piece {
                // Chromium exposes generated text that is only white space
                // as two spaces, wherever it is on its line.
                Piece::Text(text) if text.chars().all(char::is_whitespace) => {
                    let source = Source::Generated(node, pseudo, index);
                    self.runs.push(Run {
                        source,
                        text: "  ".into(),
                        visible: style.visible,
                        exposed: true,
                    });
                    *line = Line::after_box(false);
                }
                // Chromium exposes a preserved line break in generated content as a space.
                Piece::Text(text) | Piece::Counter(text) => {
                    let text = text.replace('\n', " ");
                    self.text(Source::Generated(node, pseudo, index), &text, &style, line);
                }
                Piece::Image => *line = Line::after_box(false),
            }
        }
        if block {
            self.end_line(line);
        }
    }

    fn text(&mut self, source: Source, text: &str, style: &Style, line: &mut Line) {
        let visible = style.visible;
        if style.preserve_whitespace {
            let text = transform(text, style.text_transform, None);
            self.runs.push(Run { source, text, visible, exposed: true });
            *line = Line::after_box(false);
            return;
        }
        let mut text = if style.pre_line { collapse_lines(text) } else { collapse(text) };
        if line.after_space && text.starts_with(' ') {
            text.remove(0);
        }
        if text.is_empty() {
            return;
        }
        let exposed = !(text == " " && line.after_inline_block);
        let text = transform(&text, style.text_transform, line.previous);
        line.after_space = text.ends_with([' ', '\n']);
        line.after_inline_block = false;
        line.previous = text.chars().last();
        line.last_text = Some(self.runs.len());
        self.runs.push(Run { source, text, visible, exposed });
    }

    fn element(&mut self, node: NodeId, blockify: bool, line: &mut Line) {
        let Some(style) = self.styles.get(node) else {
            return;
        };
        let element = self.document.element(node);
        let name = element.map_or("", |element| element.name.as_str());
        // An SVG `text` element lays out its text on lines of its own.
        if element.is_some_and(|e| e.namespace == Namespace::Svg && e.name == "text") {
            if style.display != Display::None {
                let mut inner = Line::start();
                self.element_children(node, &mut inner);
                self.end_line(&mut inner);
            }
            return;
        }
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
