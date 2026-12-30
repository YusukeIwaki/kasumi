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
pre, code, kbd, samp, tt, listing, plaintext, xmp { font-family: monospace; font-size: 13px; }

body { margin: 8px; }
p, dl, ul, ol, menu, dir, pre, figure, blockquote { margin-top: 1em; margin-bottom: 1em; }
:is(dir, menu, ol, ul) :is(dir, menu, ol, ul, dl) { margin-top: 0; margin-bottom: 0; }
blockquote, figure { margin-left: 40px; margin-right: 40px; }
dd { margin-left: 40px; }
ul, ol, menu, dir { padding-left: 40px; }
h1 { font-size: 2em; margin-top: 0.67em; margin-bottom: 0.67em; font-weight: bold; }
h2 { font-size: 1.5em; margin-top: 0.83em; margin-bottom: 0.83em; font-weight: bold; }
h3 { font-size: 1.17em; margin-top: 1em; margin-bottom: 1em; font-weight: bold; }
h4 { margin-top: 1.33em; margin-bottom: 1.33em; font-weight: bold; }
h5 { font-size: 0.83em; margin-top: 1.67em; margin-bottom: 1.67em; font-weight: bold; }
h6 { font-size: 0.67em; margin-top: 2.33em; margin-bottom: 2.33em; font-weight: bold; }
b, strong, th { font-weight: bold; }
small, sub, sup { font-size: smaller; }
a:any-link { color: #0000ee; }
mark { background-color: #ffff00; }
hr { margin-top: 8px; margin-bottom: 8px; border-top: 1px solid #808080; }
td, th { padding: 1px; }
th { text-align: center; }
button, input, select, textarea { font-size: 13.333px; font-family: sans-serif; color: #000000; border: 2px solid #767676; }
button, input[type=submit i], input[type=reset i], input[type=button i] { background-color: #efefef; padding: 1px 6px; }
input, textarea, select { background-color: #ffffff; padding: 1px 2px; }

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// 0 is transparent, 255 opaque.
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Color = Color { r: 255, g: 255, b: 255, a: 255 };
}

/// A length that may depend on the containing block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Size {
    Auto,
    Px(f32),
    /// A fraction of the containing block's width.
    Fraction(f32),
}

impl Size {
    /// The length in pixels, with `auto` as zero.
    pub fn resolve(self, containing: f32) -> f32 {
        self.resolve_or(containing).unwrap_or(0.0)
    }

    /// The length in pixels, or `None` for `auto`.
    pub fn resolve_or(self, containing: f32) -> Option<f32> {
        match self {
            Size::Auto => None,
            Size::Px(px) => Some(px),
            Size::Fraction(fraction) => Some(fraction * containing),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TextAlign {
    Start,
    Center,
    End,
}

/// Box edges in the order top, right, bottom, left.
pub(crate) const TOP: usize = 0;
pub(crate) const RIGHT: usize = 1;
pub(crate) const BOTTOM: usize = 2;
pub(crate) const LEFT: usize = 3;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Style {
    pub display: Display,
    /// `visibility: visible`
    pub visible: bool,
    pub list_style: ListStyle,
    /// `white-space` preserves spaces and line breaks.
    pub preserve_whitespace: bool,
    /// In pixels.
    pub font_size: f32,
    pub bold: bool,
    pub monospace: bool,
    /// A serif face, which sets narrower than a sans-serif one. The default font is serif.
    pub serif: bool,
    /// The height of a line in pixels, or `None` for `normal`.
    pub line_height: Option<f32>,
    pub text_align: TextAlign,
    pub color: Color,
    pub background: Color,
    pub margin: [Size; 4],
    pub padding: [Size; 4],
    /// Border widths in pixels; zero when the border style is `none`.
    pub border: [f32; 4],
    pub border_color: [Option<Color>; 4],
    pub width: Size,
    pub height: Size,
    pub max_width: Size,
    /// `box-sizing: border-box`
    pub border_box: bool,
    /// `position: absolute` or `fixed`: out of flow.
    pub out_of_flow: bool,
}

impl Style {
    const INITIAL: Style = Style {
        display: Display::Inline,
        visible: true,
        list_style: ListStyle::Disc,
        preserve_whitespace: false,
        font_size: 16.0,
        bold: false,
        monospace: false,
        serif: true,
        line_height: None,
        text_align: TextAlign::Start,
        color: Color::BLACK,
        background: Color::TRANSPARENT,
        margin: [Size::Px(0.0); 4],
        padding: [Size::Px(0.0); 4],
        border: [0.0; 4],
        border_color: [None; 4],
        width: Size::Auto,
        height: Size::Auto,
        max_width: Size::Auto,
        border_box: false,
        out_of_flow: false,
    };

    /// CSS Cascade §7.1: a child starts from the inherited properties of its
    /// parent and the initial value of the others.
    fn inherit(parent: &Style) -> Style {
        Style {
            visible: parent.visible,
            list_style: parent.list_style,
            preserve_whitespace: parent.preserve_whitespace,
            font_size: parent.font_size,
            bold: parent.bold,
            monospace: parent.monospace,
            serif: parent.serif,
            line_height: parent.line_height,
            text_align: parent.text_align,
            color: parent.color,
            ..Style::INITIAL
        }
    }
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
        let mut style = Style::inherit(&inherited);
        // Lengths in em refer to the element's own font size, so that is settled first.
        for (_, _, declaration) in
            matched.iter().filter(|(_, _, declaration)| declaration.name == "font-size")
        {
            apply(&mut style, declaration, &inherited);
        }
        for (_, _, declaration) in
            matched.iter().filter(|(_, _, declaration)| declaration.name != "font-size")
        {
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
        "font-size" => {
            let parent = inherited.font_size;
            style.font_size = match value {
                "xx-small" => 9.0,
                "x-small" => 10.0,
                "small" => 13.0,
                "medium" | "initial" => 16.0,
                "large" => 18.0,
                "x-large" => 24.0,
                "xx-large" => 32.0,
                "smaller" => parent / 1.2,
                "larger" => parent * 1.2,
                "inherit" | "unset" => parent,
                _ => match length(value, parent) {
                    Some(Size::Px(px)) if px >= 0.0 => px,
                    Some(Size::Fraction(fraction)) => parent * fraction,
                    _ => return,
                },
            };
        }
        "font-weight" => {
            style.bold = match value {
                "bold" | "bolder" => true,
                "normal" | "lighter" | "initial" => false,
                "inherit" | "unset" => inherited.bold,
                _ => match value.parse::<f32>() {
                    Ok(weight) => weight >= 600.0,
                    Err(_) => return,
                },
            };
        }
        "font-family" => {
            // Only the generic shape of the first available family matters for widths.
            let sans = [
                "sans-serif",
                "arial",
                "helvetica",
                "verdana",
                "system-ui",
                "roboto",
                "segoe",
                "meiryo",
                "gothic",
            ];
            style.monospace = value.contains("monospace") || value.contains("courier");
            style.serif = !style.monospace && !sans.iter().any(|family| value.contains(family));
        }
        "line-height" => {
            style.line_height = match value {
                "normal" | "initial" => None,
                "inherit" | "unset" => inherited.line_height,
                _ => match (value.parse::<f32>(), length(value, style.font_size)) {
                    (Ok(factor), _) if factor >= 0.0 => Some(factor * style.font_size),
                    (_, Some(Size::Px(px))) => Some(px),
                    (_, Some(Size::Fraction(fraction))) => Some(fraction * style.font_size),
                    _ => return,
                },
            };
        }
        "text-align" => {
            style.text_align = match value {
                "left" | "start" | "justify" | "initial" => TextAlign::Start,
                "center" | "-webkit-center" => TextAlign::Center,
                "right" | "end" => TextAlign::End,
                "inherit" | "unset" => inherited.text_align,
                _ => return,
            };
        }
        "color" => {
            if let Some(color) = color(value, inherited.color) {
                style.color = color;
            }
        }
        "background-color" => {
            if let Some(color) = color(value, style.color) {
                style.background = color;
            }
        }
        // The shorthand: only its color component is computed.
        "background" => {
            if let Some(color) = tokens(value).iter().find_map(|token| color(token, style.color)) {
                style.background = color;
            } else if value == "none" {
                style.background = Color::TRANSPARENT;
            }
        }
        "width" | "height" | "max-width" => {
            let size = match value {
                "auto" | "none" | "initial" | "unset" | "max-content" | "min-content"
                | "fit-content" => Size::Auto,
                _ => match length(value, style.font_size) {
                    Some(size) => size,
                    None => return,
                },
            };
            match declaration.name.as_str() {
                "width" => style.width = size,
                "height" => style.height = size,
                _ => style.max_width = size,
            }
        }
        "box-sizing" => style.border_box = value == "border-box",
        "position" => style.out_of_flow = matches!(value, "absolute" | "fixed"),
        "margin" | "padding" => {
            let Some(sizes) = tokens(value)
                .iter()
                .map(|token| edge_length(token, style.font_size))
                .collect::<Option<Vec<_>>>()
            else {
                return;
            };
            // CSS Box §3: one to four values, for the sides in clockwise order.
            let sides = match sizes[..] {
                [all] => [all; 4],
                [vertical, horizontal] => [vertical, horizontal, vertical, horizontal],
                [top, horizontal, bottom] => [top, horizontal, bottom, horizontal],
                [top, right, bottom, left] => [top, right, bottom, left],
                _ => return,
            };
            if declaration.name == "margin" { style.margin = sides } else { style.padding = sides }
        }
        name if name.starts_with("margin-") || name.starts_with("padding-") => {
            let Some((property, side)) =
                name.split_once('-').and_then(|(p, side)| Some((p, side_index(side)?)))
            else {
                return;
            };
            let Some(size) = edge_length(value, style.font_size) else { return };
            if property == "margin" {
                style.margin[side] = size
            } else {
                style.padding[side] = size
            }
        }
        name if name == "border" || name.starts_with("border-") => border(style, name, value),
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

fn tokens(value: &str) -> Vec<&str> {
    css::split_top_level(value, ' ').into_iter().filter(|token| !token.is_empty()).collect()
}

fn side_index(side: &str) -> Option<usize> {
    ["top", "right", "bottom", "left"].iter().position(|name| *name == side)
}

/// A `<length-percentage>`. `em` is relative to `font_size`.
fn length(value: &str, font_size: f32) -> Option<Size> {
    if value == "0" {
        return Some(Size::Px(0.0));
    }
    let split = value.find(|c: char| c.is_ascii_alphabetic() || c == '%')?;
    let number: f32 = value[..split].parse().ok()?;
    Some(match &value[split..] {
        "px" => Size::Px(number),
        "em" => Size::Px(number * font_size),
        "rem" => Size::Px(number * 16.0),
        "pt" => Size::Px(number * 96.0 / 72.0),
        "ch" | "ex" => Size::Px(number * font_size * 0.5),
        "vw" => Size::Px(number * 12.8),
        "vh" => Size::Px(number * 10.24),
        "%" => Size::Fraction(number / 100.0),
        _ => return None,
    })
}

/// A margin or padding component: a length, a percentage or `auto`.
fn edge_length(value: &str, font_size: f32) -> Option<Size> {
    if value == "auto" { Some(Size::Auto) } else { length(value, font_size) }
}

/// CSS Backgrounds §3: `border` and its longhands and per-side shorthands.
fn border(style: &mut Style, name: &str, value: &str) {
    let mut parts = name.split('-').skip(1);
    let (side, component) = match (parts.next(), parts.next()) {
        (None, _) => (None, None),
        (Some(first), second) => match side_index(first) {
            Some(side) => (Some(side), second),
            None => (None, Some(first)),
        },
    };
    let sides: Vec<usize> = side.map_or((0..4).collect(), |side| vec![side]);
    let mut width = None;
    let mut line_color = None;
    let mut none = false;
    for token in tokens(value) {
        match token {
            "none" | "hidden" => none = true,
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
                width.get_or_insert(3.0);
            }
            "thin" => width = Some(1.0),
            "medium" => width = Some(3.0),
            "thick" => width = Some(5.0),
            _ => match (length(token, style.font_size), color(token, style.color)) {
                (Some(Size::Px(px)), _) => width = Some(px),
                (_, Some(found)) => line_color = Some(found),
                _ => return,
            },
        }
    }
    for side in sides {
        match component {
            // The shorthands reset what they do not mention.
            None => {
                style.border[side] = if none { 0.0 } else { width.unwrap_or(0.0) };
                style.border_color[side] = line_color;
            }
            Some("width") => style.border[side] = width.unwrap_or(style.border[side]),
            Some("color") => style.border_color[side] = line_color.or(style.border_color[side]),
            Some("style") if none => style.border[side] = 0.0,
            _ => {}
        }
    }
}

/// CSS Color §4: named colors (the common ones), hex notation and `rgb()`.
fn color(value: &str, current: Color) -> Option<Color> {
    const NAMED: [(&str, u32); 22] = [
        ("black", 0x000000),
        ("white", 0xffffff),
        ("red", 0xff0000),
        ("green", 0x008000),
        ("blue", 0x0000ff),
        ("yellow", 0xffff00),
        ("orange", 0xffa500),
        ("purple", 0x800080),
        ("gray", 0x808080),
        ("grey", 0x808080),
        ("silver", 0xc0c0c0),
        ("navy", 0x000080),
        ("teal", 0x008080),
        ("maroon", 0x800000),
        ("olive", 0x808000),
        ("lime", 0x00ff00),
        ("aqua", 0x00ffff),
        ("fuchsia", 0xff00ff),
        ("pink", 0xffc0cb),
        ("brown", 0xa52a2a),
        ("lightgray", 0xd3d3d3),
        ("darkgray", 0xa9a9a9),
    ];
    let rgb =
        |hex: u32, a: u8| Color { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8, a };
    if let Some(hex) = value.strip_prefix('#') {
        let digit = |index: usize, width: usize| {
            u8::from_str_radix(hex.get(index..index + width)?, 16).ok()
        };
        return match hex.len() {
            3 | 4 => {
                let channel = |index| digit(index, 1).map(|v| v * 17);
                Some(Color {
                    r: channel(0)?,
                    g: channel(1)?,
                    b: channel(2)?,
                    a: if hex.len() == 4 { channel(3)? } else { 255 },
                })
            }
            6 | 8 => Some(Color {
                r: digit(0, 2)?,
                g: digit(2, 2)?,
                b: digit(4, 2)?,
                a: if hex.len() == 8 { digit(6, 2)? } else { 255 },
            }),
            _ => None,
        };
    }
    if let Some(arguments) = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb(")) {
        let numbers: Vec<f32> = arguments
            .trim_end_matches(')')
            .split([',', ' ', '/'])
            .filter(|part| !part.is_empty())
            .map(|part| match part.strip_suffix('%') {
                Some(percent) => percent.parse::<f32>().map(|v| v * 2.55),
                None => part.parse(),
            })
            .collect::<Result<_, _>>()
            .ok()?;
        let channel = |index: usize| numbers.get(index).map(|v| v.clamp(0.0, 255.0) as u8);
        let alpha = numbers
            .get(3)
            .map_or(255, |a| (if *a <= 1.0 { a * 255.0 } else { *a }).clamp(0.0, 255.0) as u8);
        return Some(Color { r: channel(0)?, g: channel(1)?, b: channel(2)?, a: alpha });
    }
    match value {
        "transparent" => Some(Color::TRANSPARENT),
        "currentcolor" | "inherit" => Some(current),
        _ => NAMED.iter().find(|(name, _)| *name == value).map(|(_, hex)| rgb(*hex, 255)),
    }
}
