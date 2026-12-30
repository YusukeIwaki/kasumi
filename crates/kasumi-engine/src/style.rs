//! The cascade: computes the style of every element from the UA style sheet,
//! the author style sheets and `style` attributes (CSS Cascade Level 4).
//!
//! Only the properties that something consumes are computed. Today that is the
//! accessibility tree, which needs to know what is rendered and where lines break.

use crate::css::{self, Declaration, Rule};
use crate::dom::{Document, NodeId};

/// The UA style sheet (HTML Standard §15.3), restricted to the computed properties.
const UA_STYLE_SHEET: &str = r#"
[hidden], area, base, basefont, datalist, head, link, meta, noembed, noframes, noscript,
param, rp, script, style, template, title { display: none; }
input[type=hidden i] { display: none !important; }
dialog:not([open]) { display: none; }
details:not([open]) > *:not(summary) { display: none; }

html, body, address, blockquote, center, dialog, div, figure, figcaption, footer, form,
header, hr, legend, listing, main, p, plaintext, pre, search, xmp, article, aside, h1, h2,
h3, h4, h5, h6, hgroup, nav, section, dir, dd, dl, dt, menu, ol, ul, details, summary,
fieldset, optgroup, option { display: block; }
li { display: list-item; }
table { display: table; }
caption { display: table-caption; }
colgroup { display: table-column-group; }
col { display: table-column; }
thead { display: table-header-group; }
tbody { display: table-row-group; }
tfoot { display: table-footer-group; }
tr { display: table-row; }
td, th { display: table-cell; }
button, input, select, textarea, meter, progress { display: inline-block; }

pre, listing, plaintext, xmp, textarea { white-space: pre; }

ul, menu, dir { list-style-type: disc; }
ol { list-style-type: decimal; }
:is(dir, menu, ol, ul) :is(dir, menu, ul) { list-style-type: circle; }
:is(dir, menu, ol, ul) :is(dir, menu, ol, ul) :is(dir, menu, ul) { list-style-type: square; }
"#;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Display {
    None,
    /// The element has no box; its children are laid out in its place.
    Contents,
    Inline,
    /// Inline-level, with its own formatting context inside
    /// (inline-block, inline-flex, inline-grid, inline-table).
    InlineBlock,
    Block,
    ListItem,
    /// A flex or grid container: its children are blockified.
    Flex,
}

impl Display {
    pub fn is_inline_level(self) -> bool {
        matches!(self, Display::Inline | Display::InlineBlock)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ListStyle {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Style {
    pub display: Display,
    /// `visibility: visible`
    pub visible: bool,
    pub list_style: ListStyle,
    /// `white-space` preserves spaces and line breaks.
    pub preserve_whitespace: bool,
}

impl Style {
    const INITIAL: Style = Style {
        display: Display::Inline,
        visible: true,
        list_style: ListStyle::Disc,
        preserve_whitespace: false,
    };
}

/// The author style sheets of a document, in cascade order.
#[derive(Default)]
pub(crate) struct AuthorStyles {
    pub rules: Vec<Rule>,
}

/// The computed style of every element, indexed by [`NodeId::index`].
pub(crate) struct Styles(Vec<Option<Style>>);

impl Styles {
    /// The style of an element. Other nodes have no style of their own.
    pub fn get(&self, node: NodeId) -> Option<&Style> {
        self.0.get(node.index()).and_then(Option::as_ref)
    }
}

/// CSS Cascade §6.1: the origins and importance levels, in ascending precedence.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    UserAgent,
    /// Presentational hints (HTML §15.2), e.g. `<ol type="a">`.
    Hint,
    Author,
    Inline,
    AuthorImportant,
    InlineImportant,
    UserAgentImportant,
}

pub(crate) fn compute(document: &Document, author: &AuthorStyles) -> Styles {
    let user_agent = css::parse_stylesheet(UA_STYLE_SHEET);
    let mut styles = Styles(vec![None; document.len()]);
    // Tree order guarantees that a parent is computed before its children.
    for node in document.elements() {
        let Some(element) = document.element(node) else {
            continue;
        };
        let mut matched: Vec<(Level, u32, &Declaration)> = Vec::new();
        let sheets = [
            (&user_agent.rules, Level::UserAgent, Level::UserAgentImportant),
            (&author.rules, Level::Author, Level::AuthorImportant),
        ];
        for (rules, normal, important) in sheets {
            for rule in rules {
                // A rule applies with the specificity of its most specific matching selector.
                let specificity = rule
                    .selectors
                    .iter()
                    .filter(|s| s.matches(document, node))
                    .map(|s| s.specificity)
                    .max();
                let Some(specificity) = specificity else {
                    continue;
                };
                for declaration in &rule.declarations {
                    let level = if declaration.important { important } else { normal };
                    matched.push((level, specificity, declaration));
                }
            }
        }
        let hints = presentational_hints(element);
        matched.extend(hints.iter().map(|declaration| (Level::Hint, 0, declaration)));
        let inline = element.attribute("style").map(css::parse_declarations).unwrap_or_default();
        for declaration in &inline {
            let level = if declaration.important { Level::InlineImportant } else { Level::Inline };
            matched.push((level, 0, declaration));
        }
        // Stable: declarations that tie stay in source order, so the later one wins.
        matched.sort_by_key(|(level, specificity, _)| (*level, *specificity));

        let parent = document.parent_element(node).and_then(|parent| styles.get(parent)).copied();
        let inherited = parent.unwrap_or(Style::INITIAL);
        let mut style = Style { display: Display::Inline, ..inherited };
        for (_, _, declaration) in matched {
            apply(&mut style, declaration, &inherited);
        }
        styles.0[node.index()] = Some(style);
    }
    styles
}

fn presentational_hints(element: &crate::dom::Element) -> Vec<Declaration> {
    let value = match (element.name.as_str(), element.attribute("type")) {
        // HTML §15.3.8: the type attribute of ol is case-sensitive.
        ("ol" | "li", Some("1")) => "decimal",
        ("ol" | "li", Some("a")) => "lower-alpha",
        ("ol" | "li", Some("A")) => "upper-alpha",
        ("ol" | "li", Some("i")) => "lower-roman",
        ("ol" | "li", Some("I")) => "upper-roman",
        _ => return Vec::new(),
    };
    vec![Declaration { name: "list-style-type".into(), value: value.into(), important: false }]
}

/// Applies one declaration. Invalid values are ignored, as if not declared.
fn apply(style: &mut Style, declaration: &Declaration, inherited: &Style) {
    let value = declaration.value.to_ascii_lowercase();
    let value = value.as_str();
    match declaration.name.as_str() {
        "display" => {
            style.display = match value {
                "none" => Display::None,
                "contents" => Display::Contents,
                "inline" | "initial" | "unset" | "revert" | "ruby" => Display::Inline,
                "inherit" => inherited.display,
                "inline-block" | "inline-flex" | "inline-grid" | "inline-table" => {
                    Display::InlineBlock
                }
                "block" | "flow-root" | "table" | "table-row-group" | "table-header-group"
                | "table-footer-group" | "table-row" | "table-cell" | "table-caption"
                | "table-column" | "table-column-group" => Display::Block,
                "list-item" => Display::ListItem,
                "flex" | "grid" => Display::Flex,
                _ => return,
            };
        }
        "visibility" => {
            style.visible = match value {
                "visible" | "initial" => true,
                "hidden" | "collapse" => false,
                "inherit" | "unset" => inherited.visible,
                _ => return,
            };
        }
        "white-space" => {
            style.preserve_whitespace = match value {
                "normal" | "nowrap" | "pre-line" | "initial" => false,
                "pre" | "pre-wrap" | "break-spaces" => true,
                "inherit" | "unset" => inherited.preserve_whitespace,
                _ => return,
            };
        }
        "list-style-type" => {
            if let Some(list_style) = list_style(value, inherited) {
                style.list_style = list_style;
            }
        }
        // The shorthand: only its type component is computed.
        "list-style" => {
            if let Some(list_style) =
                value.split_ascii_whitespace().find_map(|part| list_style(part, inherited))
            {
                style.list_style = list_style;
            }
        }
        _ => {}
    }
}

fn list_style(value: &str, inherited: &Style) -> Option<ListStyle> {
    Some(match value {
        "none" => ListStyle::None,
        "disc" | "initial" => ListStyle::Disc,
        "circle" => ListStyle::Circle,
        "square" => ListStyle::Square,
        "decimal" => ListStyle::Decimal,
        "lower-alpha" | "lower-latin" => ListStyle::LowerAlpha,
        "upper-alpha" | "upper-latin" => ListStyle::UpperAlpha,
        "lower-roman" => ListStyle::LowerRoman,
        "upper-roman" => ListStyle::UpperRoman,
        "inherit" | "unset" => inherited.list_style,
        _ => return None,
    })
}
