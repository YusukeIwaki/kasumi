//! The cascade: computes the style of every element from the UA style sheet,
//! the author style sheets and `style` attributes (CSS Cascade Level 4).
//!
//! Only the properties that something consumes are computed. Today that is the
//! accessibility tree, which needs to know what is rendered and where lines break.

use std::cell::OnceCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::css::{self, Declaration, Key, Layers, PseudoElement, Rule, State};
use crate::dom::{Change, Document, Element, Namespace, NodeData, NodeId};

/// The UA style sheet (HTML Standard §15.3), restricted to the computed properties.
const UA_STYLE_SHEET: &str = r#"
[hidden], area, base, basefont, datalist, head, link, meta, noembed, noframes, noscript,
param, rp, script, style, template, title { display: none; }
input[type=hidden i] { display: none !important; }
[popover], dialog:not([open]) { display: none; }
audio:not([controls]) { display: none; }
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
pre, code, kbd, samp, tt, listing, plaintext, xmp { font-family: monospace; }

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
a:any-link { color: #0000ee; text-decoration: underline; }
a:any-link, area:any-link, input[type=image i] { cursor: pointer; }
button, input, select, textarea, label { cursor: default; }
u, ins { text-decoration: underline; }
q::before { content: open-quote; }
q::after { content: close-quote; }
s, strike, del { text-decoration: line-through; }
mark { background-color: #ffff00; }
hr { margin-top: 8px; margin-bottom: 8px; border-top: 1px solid #808080; }
td, th { padding: 1px; vertical-align: middle; }
th { text-align: center; }
/* Chromium draws the 2px inset and outset borders of controls as a thin gray line. */
button, input, select, textarea { font-size: 13.333px; font-family: sans-serif; color: #000000; border: 2px solid #76767680; }
textarea, select { border: 1px solid #767676; }
fieldset { margin-left: 2px; margin-right: 2px; padding: 0.35em 0.75em 0.625em; border: 2px solid #c0c0c0a0; }
button:disabled, input:disabled, select:disabled, textarea:disabled { color: #1010104d; border-color: #7676764d; }
button:disabled, input[type=submit i]:disabled, input[type=reset i]:disabled, input[type=button i]:disabled { background-color: #efefef4d; }
legend { padding-left: 2px; padding-right: 2px; }
input[type=checkbox i], input[type=radio i], input[type=range i] { border: 0 none; padding: 0; background-color: transparent; }
input[type=checkbox i] { margin: 3px 3px 3px 4px; }
input[type=radio i] { margin: 3px 3px 0 5px; }
input[type=range i] { margin: 2px; }
select { background-color: #efefef; padding: 0; }
select[multiple], select[size] { background-color: #ffffff; }
textarea { padding: 2px; }
button, input[type=submit i], input[type=reset i], input[type=button i] { background-color: #efefef; padding: 1px 6px; }
input { background-color: #ffffff; padding: 1px 2px; }
textarea { background-color: #ffffff; }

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
pub(crate) enum TextTransform {
    None,
    Uppercase,
    Lowercase,
    Capitalize,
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
pub(crate) enum Inner {
    /// Block or inline flow.
    Flow,
    Flex,
    Grid,
    Table,
    TableRowGroup,
    TableRow,
    TableCell,
    TableCaption,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Float {
    None,
    Left,
    Right,
}

/// `justify-content`, and the alignment values of `align-items` / `align-self`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Align {
    Stretch,
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Style {
    pub display: Display,
    /// `visibility: visible`
    pub visible: bool,
    /// `cursor: pointer`: what a page shows over the things it makes clickable.
    pub cursor_pointer: bool,
    /// `pointer-events` is not `none`.
    pub pointer_events: bool,
    pub list_style: ListStyle,
    /// `white-space` preserves spaces and line breaks.
    pub preserve_whitespace: bool,
    /// `white-space: pre-line`: spaces collapse, line breaks are preserved.
    pub pre_line: bool,
    pub text_transform: TextTransform,
    /// In pixels.
    pub font_size: f32,
    pub bold: bool,
    pub monospace: bool,
    /// The font family is the generic `monospace` and nothing else: the
    /// default font size is then 13px, not 16px, as in Chromium.
    fixed_default: bool,
    /// How the font size was given, which decides whether it follows that
    /// default.
    size_origin: SizeOrigin,
    /// A serif face, which sets narrower than a sans-serif one. The default font is serif.
    pub serif: bool,
    /// The height of a line in pixels, or `None` for `normal`.
    pub line_height: Option<f32>,
    /// `line-height` as a number, which is what descendants inherit.
    line_factor: Option<f32>,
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
    /// How the box lays out its children.
    pub inner: Inner,
    pub position: Position,
    /// `top`, `right`, `bottom`, `left`.
    pub inset: [Size; 4],
    pub float: Float,
    /// `clear` is set to anything but `none`.
    pub clear: bool,
    /// `overflow` is not `visible`: the box contains its floats.
    pub clips: bool,
    /// `overflow` is `hidden` or `clip`: what reaches out of the box cannot
    /// be seen or clicked. `auto` and `scroll` do not count: there is no
    /// scrolling inside a box, so what they would hide could not be reached.
    pub hides: bool,
    pub min_width: Size,
    pub min_height: Size,
    pub max_height: Size,
    pub flex_column: bool,
    pub flex_wrap: bool,
    pub justify_content: Align,
    pub align_items: Align,
    pub align_self: Option<Align>,
    /// `justify-items`, which the items of a grid container take up.
    pub justify_items: Align,
    pub justify_self: Option<Align>,
    /// Row gap and column gap, in pixels.
    pub gap: [f32; 2],
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Size,
    pub border_collapse: bool,
    pub border_spacing: f32,
    /// `None` for `auto`.
    pub z_index: Option<i32>,
    pub opacity: f32,
    /// Corner radii: top left, top right, bottom right, bottom left.
    pub radius: [Size; 4],
    pub shadow: Option<Shadow>,
    /// How much of each border line is ink: 1 for solid, less for dashed,
    /// dotted and double lines.
    pub border_ink: [f32; 4],
    /// `text-decoration-line`, inherited here so that it reaches the text.
    pub underline: bool,
    pub line_through: bool,
    /// `text-decoration-thickness` in pixels, or `None` for `auto`.
    pub decoration_thickness: Option<f32>,
    /// `vertical-align` of an inline-level box or a table cell.
    pub vertical_align: VerticalAlign,
    /// `grid-column` and `grid-row`.
    pub grid_area: [GridLine; 2],
}

/// The first, outer shadow of `box-shadow`, lengths in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum VerticalAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
    /// The top of the box at the top of the parent's text.
    TextTop,
    /// The bottom of the box at the bottom of the parent's text.
    TextBottom,
    /// Raised above the baseline by this many pixels.
    Length(f32),
}

/// Where a grid item goes on one axis (CSS Grid §8.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GridLine {
    /// The line the item starts at, counted from 1; negative from the end.
    pub start: Option<i32>,
    /// The line the item ends at, likewise.
    pub end: Option<i32>,
    pub span: u32,
}

impl GridLine {
    pub const AUTO: GridLine = GridLine { start: None, end: None, span: 1 };
}

/// What `display: grid` needs to know of its container (CSS Grid §7).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Grid {
    pub columns: Vec<Track>,
    /// `repeat(auto-fill, ...)`: the tracks repeat as often as they fit.
    pub auto_repeat: bool,
    pub rows: Vec<Track>,
    /// `grid-auto-rows`: the sizes of the rows past the template, in turn.
    pub auto_rows: Vec<Track>,
    /// `grid-auto-columns`, likewise.
    pub auto_columns: Vec<Track>,
    /// `grid-auto-flow: column`: automatic placement fills columns, not rows.
    pub flow_column: bool,
    /// `grid-auto-flow: dense`: automatic placement goes back to fill holes.
    pub dense: bool,
    /// The names of the lines, with the lines counted from 0: those in the
    /// templates, and `name-start` / `name-end` around each area of
    /// `grid-template-areas` (CSS Grid §7.3.2). Columns, then rows.
    names: [Vec<(String, usize)>; 2],
}

impl Grid {
    /// The line a name stands for at the start or the end of an item (§8.3).
    fn line(&self, axis: usize, name: &str, end: bool) -> Option<i32> {
        let suffixed = format!("{name}{}", if end { "-end" } else { "-start" });
        let find = |wanted: &str| self.names[axis].iter().find(|(name, _)| name == wanted);
        find(&suffixed).or_else(|| find(name)).map(|(_, line)| *line as i32 + 1)
    }
}

/// The size of a grid track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Track {
    Px(f32),
    /// A fraction of the container.
    Fraction(f32),
    /// A share of the free space, and the minimum of `minmax(min, fr)` in pixels.
    Fr(f32, f32),
    Auto,
    MinContent,
    MaxContent,
    /// `fit-content(limit)`
    FitContent(f32),
}

impl Style {
    /// The size of the content box of a box with this border-box size.
    pub fn content_box(&self, width: f32, height: f32) -> (f32, f32) {
        let edges = |a: usize, b: usize| {
            self.padding[a].resolve(width)
                + self.padding[b].resolve(width)
                + self.border[a]
                + self.border[b]
        };
        ((width - edges(LEFT, RIGHT)).max(0.0), (height - edges(TOP, BOTTOM)).max(0.0))
    }

    const INITIAL: Style = Style {
        display: Display::Inline,
        visible: true,
        cursor_pointer: false,
        pointer_events: true,
        list_style: ListStyle::Disc,
        preserve_whitespace: false,
        pre_line: false,
        text_transform: TextTransform::None,
        font_size: 16.0,
        bold: false,
        monospace: false,
        fixed_default: false,
        size_origin: SizeOrigin::Keyword(3),
        serif: true,
        line_height: None,
        line_factor: None,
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
        inner: Inner::Flow,
        position: Position::Static,
        inset: [Size::Auto; 4],
        float: Float::None,
        clear: false,
        clips: false,
        hides: false,
        min_width: Size::Auto,
        min_height: Size::Auto,
        max_height: Size::Auto,
        flex_column: false,
        flex_wrap: false,
        justify_content: Align::Start,
        align_items: Align::Stretch,
        align_self: None,
        justify_items: Align::Stretch,
        justify_self: None,
        gap: [0.0; 2],
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: Size::Auto,
        border_collapse: false,
        border_spacing: 2.0,
        z_index: None,
        opacity: 1.0,
        radius: [Size::Px(0.0); 4],
        shadow: None,
        border_ink: [1.0; 4],
        underline: false,
        line_through: false,
        decoration_thickness: None,
        vertical_align: VerticalAlign::Baseline,
        grid_area: [GridLine::AUTO; 2],
    };

    /// CSS Cascade §7.1: a child starts from the inherited properties of its
    /// parent and the initial value of the others.
    fn inherit(parent: &Style) -> Style {
        Style {
            visible: parent.visible,
            cursor_pointer: parent.cursor_pointer,
            pointer_events: parent.pointer_events,
            list_style: parent.list_style,
            preserve_whitespace: parent.preserve_whitespace,
            pre_line: parent.pre_line,
            text_transform: parent.text_transform,
            font_size: parent.font_size,
            bold: parent.bold,
            monospace: parent.monospace,
            fixed_default: parent.fixed_default,
            size_origin: parent.size_origin,
            serif: parent.serif,
            line_height: parent.line_height,
            line_factor: parent.line_factor,
            text_align: parent.text_align,
            color: parent.color,
            border_collapse: parent.border_collapse,
            border_spacing: parent.border_spacing,
            underline: parent.underline,
            line_through: parent.line_through,
            decoration_thickness: parent.decoration_thickness,
            ..Style::INITIAL
        }
    }
}

/// A style sheet where a document uses it. The sheet itself says nothing of
/// the document: it is parsed once for as long as its text stays, and its
/// rules are not copied.
struct Part {
    sheet: Rc<css::Stylesheet>,
    /// How many rules the sheets before it have.
    first: u32,
    /// Where each layer of the sheet is in the [`Layers`] of the document.
    layers: Vec<usize>,
}

/// The author style sheets of a document, in cascade order.
#[derive(Default)]
pub(crate) struct AuthorStyles {
    parts: Vec<Part>,
    /// How many rules the sheets have.
    count: u32,
    /// Which of `parts` each rule is in, by its place among all rules.
    part_of: Vec<u32>,
    layers: Layers,
    /// Made when the styles are first computed: the rules are all in by then.
    index: OnceCell<Index>,
    dependencies: OnceCell<InputRules>,
    serial: Serial,
    /// What these sheets add to those they were collected after, if that
    /// is all that differs ([`Self::follow`]).
    since: Option<Since>,
    /// Why there is no `since`, for the measuring builds.
    unrelated: &'static str,
}

/// The rules a document has gained since it had other style sheets.
#[derive(Clone)]
struct Since {
    /// The [`AuthorStyles::serial`] of those sheets.
    base: u64,
    /// The places, among the rules of all sheets, of the rules they lacked
    /// or had elsewhere in the order, ascending. All other rules were
    /// there, in the same order among themselves and in the same layers.
    added: Vec<u32>,
}

/// What is kept of the style sheets of a document when they are collected
/// again, to tell what the new ones add ([`AuthorStyles::follow`]). It does
/// not hold on to the sheets: text can only be added to a sheet in place
/// when nothing else has it.
pub(crate) struct Outline {
    serial: u64,
    /// The sheets that had rules: [`css::Stylesheet::serial`], how many
    /// rules, and where their layers were in the document.
    parts: Vec<(u64, u32, Vec<usize>)>,
    layers: Layers,
    since: Option<Since>,
    unrelated: &'static str,
}

/// A number no other [`AuthorStyles`] has.
struct Serial(u64);

impl Default for Serial {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Serial(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Default)]
struct InputRules {
    dependencies: css::Dependencies,
    /// Indices into the author sheet, not copies of its selectors.
    selectors: Vec<(u32, usize)>,
    containers: bool,
    /// What the selectors of the UA and the author sheets need of the tree
    /// around an element, and the compound selectors that carry a change
    /// further than to one element ([`css::Reach`]).
    structure: css::Structure,
    sibling_bound: Compounds,
    has: Compounds,
    has_deep: Compounds,
    stateful: Compounds,
}

/// Compound selectors, by the ids, classes and types they require of an
/// element to match it.
#[derive(Default)]
struct Compounds {
    /// One of them requires none: any element may match it.
    any: bool,
    required: Vec<Features>,
}

impl Compounds {
    fn add(&mut self, keys: Vec<Key>) {
        let mut required = Features::default();
        keys.iter().for_each(|key| required.add(*key));
        if keys.is_empty() {
            self.any = true;
        } else if !self.required.contains(&required) {
            self.required.push(required);
        }
    }

    fn is_empty(&self) -> bool {
        !self.any && self.required.is_empty()
    }

    /// Whether one of them could match the element. It may say so when
    /// none does, never the other way round.
    fn may_match(&self, element: &Element) -> bool {
        if self.any || self.required.is_empty() {
            return self.any;
        }
        let own = Features::default().with(element);
        self.required.iter().any(|required| own.has_all(required))
    }
}

/// The computed style of every element, indexed by [`NodeId::index`], and
/// the content their pseudo-elements generate.
#[derive(Clone, Default)]
pub(crate) struct Styles {
    /// The query containers (CSS Containment 3 §2), by [`NodeId::index`].
    containers: HashMap<usize, Container>,
    grids: HashMap<usize, Grid>,
    elements: Vec<Option<Style>>,
    /// The custom properties of each element that has any.
    custom: HashMap<usize, Custom>,
    generated: HashMap<(usize, PseudoElement), Generated>,
    /// What `generated` is resolved from, kept for [`AuthorStyles::update`]:
    /// what the elements that say so do to counters, their `quotes`, and the
    /// content of the pseudo-elements as declared.
    counters: HashMap<usize, Counters>,
    quotes: HashMap<usize, Quotes>,
    pending: HashMap<(usize, PseudoElement), Pending>,
    /// How many of `pending` have a counter or a quote in their content:
    /// those depend on everything before them in the document.
    flowing: usize,
}

/// The custom properties of an element (CSS Variables §2), by name with the
/// dashes, with the `var()` in their values already replaced. Elements share
/// the map of their parent unless they set a property themselves.
type Custom = Rc<HashMap<String, String>>;

/// What `container-type` and `container-name` make of an element.
#[derive(Clone, PartialEq)]
struct Container {
    names: Vec<String>,
    /// `container-type: size`: the height can be queried too.
    both_axes: bool,
}

/// The content-box sizes of the query containers, by [`NodeId::index`]:
/// what container queries are evaluated against.
pub(crate) type ContainerSizes = HashMap<usize, (f32, f32)>;

/// A `::before`, `::after` or `::marker` that has content (CSS Content §2).
#[derive(Clone, PartialEq)]
pub(crate) struct Generated {
    pub style: Style,
    pub pieces: Vec<Piece>,
    /// The content is strings and `attr()` only: no counter, quote or image.
    pub plain: bool,
}

/// One part of generated content. Chromium makes a text of its own for each.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    /// The text of `counter()` or `counters()`. Chromium leaves it out of
    /// accessible names.
    Counter(String),
    /// `url()` or a gradient.
    Image,
}

impl Styles {
    /// The style of an element. Other nodes have no style of their own.
    pub fn get(&self, node: NodeId) -> Option<&Style> {
        self.elements.get(node.index()).and_then(Option::as_ref)
    }

    /// The query containers of the document.
    pub fn containers(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.containers.keys().map(|index| NodeId::from_index(*index))
    }

    /// The tracks of a grid container.
    pub fn grid(&self, node: NodeId) -> Option<&Grid> {
        self.grids.get(&node.index())
    }

    /// The text of every pseudo-element that has a box, by [`NodeId::index`].
    pub fn generated_text(&self) -> impl Iterator<Item = (usize, PseudoElement, String)> + '_ {
        self.generated.iter().map(|((node, pseudo), generated)| {
            let text = generated.pieces.iter().filter_map(|piece| match piece {
                Piece::Text(text) | Piece::Counter(text) => Some(text.as_str()),
                Piece::Image => None,
            });
            (*node, *pseudo, text.collect())
        })
    }

    /// The generated content of a pseudo-element of `node`, if it has a box.
    pub fn generated(&self, node: NodeId, pseudo: PseudoElement) -> Option<&Generated> {
        self.generated.get(&(node.index(), pseudo))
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

/// A set of ids, classes and types that may say an element is in it when it
/// is not, but never the other way round (a Bloom filter).
#[derive(Clone, Copy, Default, PartialEq)]
struct Features([u64; 8]);

impl Features {
    fn add(&mut self, key: Key) {
        let hash = hash_of(key);
        self.0[(hash >> 6) as usize % 8] |= 1 << (hash % 64);
    }

    fn has_all(&self, other: &Features) -> bool {
        self.0.iter().zip(&other.0).all(|(have, need)| need & !have == 0)
    }

    /// With the features of the element itself: those its children inherit.
    fn with(mut self, element: &Element) -> Features {
        if let Some(id) = element.attribute("id") {
            self.add(Key::Id(id));
        }
        for class in element.attribute("class").unwrap_or("").split_ascii_whitespace() {
            self.add(Key::Class(class));
        }
        self.add(Key::Type(element.name.as_str()));
        self
    }
}

fn hash_of(key: Key) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// One selector of a rule, and what it needs of the ancestors of an element.
struct Entry {
    rule: u32,
    selector: u32,
    ancestors: Features,
}

/// The rules of a style sheet, by what their selectors need of an element
/// to match it, so that an element is only tested against rules that could.
/// The buckets are by the hash of a [`Key`]: the index borrows nothing, and
/// is kept with the rules it is of.
#[derive(Default)]
pub(crate) struct Index {
    buckets: HashMap<u64, Vec<Entry>>,
}

/// The rules an [`Index`] is of.
#[derive(Clone, Copy)]
enum Rules<'a> {
    UserAgent(&'a [Rule]),
    Author(&'a AuthorStyles),
}

impl<'a> Rules<'a> {
    /// The rule at a place among them, and the layer of the document the
    /// rule is in.
    #[inline]
    fn at(self, place: u32) -> (&'a Rule, Option<usize>) {
        match self {
            Rules::UserAgent(rules) => (&rules[place as usize], None),
            Rules::Author(author) => author.rule(place),
        }
    }
}

#[derive(Default)]
struct Counts {
    candidates: usize,
    excluded: usize,
    unfiltered: bool,
}

impl Index {
    fn new<'a>(rules: impl Iterator<Item = &'a Rule>) -> Self {
        let mut buckets: HashMap<u64, Vec<Entry>> = HashMap::new();
        for (rule_index, rule) in rules.enumerate() {
            for (selector_index, selector) in rule.selectors.iter().enumerate() {
                let mut ancestors = Features::default();
                selector.of_ancestors().for_each(|key| ancestors.add(key));
                let entry =
                    Entry { rule: rule_index as u32, selector: selector_index as u32, ancestors };
                buckets.entry(hash_of(selector.key())).or_default().push(entry);
            }
        }
        Index { buckets }
    }

    /// Calls `found` with each selector of the rules the index is of that
    /// could match the element, with its rule and the layer of the rule.
    /// `rules` gives those for the place of a rule among them. `above` has the features
    /// of the element's ancestors: a selector that needs one they lack is
    /// passed over without walking up to them.
    fn candidates<'a>(
        &self,
        rules: Rules<'a>,
        element: &Element,
        above: &Features,
        stats: &mut Counts,
        mut found: impl FnMut(u32, &'a Rule, Option<usize>, &'a css::Selector),
    ) {
        let id = element.attribute("id").map(Key::Id);
        let classes = element.attribute("class").unwrap_or("").split_ascii_whitespace();
        let keys = id
            .into_iter()
            .chain(classes.map(Key::Class))
            .chain([Key::Type(element.name.as_str()), Key::Any]);
        for key in keys {
            for entry in self.buckets.get(&hash_of(key)).map_or(&[][..], Vec::as_slice) {
                stats.candidates += 1;
                if !stats.unfiltered && !above.has_all(&entry.ancestors) {
                    stats.excluded += 1;
                } else {
                    let (rule, layer) = rules.at(entry.rule);
                    found(entry.rule, rule, layer, &rule.selectors[entry.selector as usize]);
                }
            }
        }
    }
}

fn user_agent_rules() -> &'static (Vec<Rule>, Index) {
    static RULES: OnceLock<(Vec<Rule>, Index)> = OnceLock::new();
    RULES.get_or_init(|| {
        let rules = css::parse_stylesheet(UA_STYLE_SHEET).rules;
        let index = Index::new(rules.iter());
        (rules, index)
    })
}

/// A declaration that applies, with what orders it in the cascade
/// (CSS Cascade 5 §6.1): origin and importance, layer, specificity, order.
type Matched<'a> = ((Level, u32, u32, u32), &'a Declaration);

/// What an element's counters are told to do (CSS Lists §4).
#[derive(Clone, Default)]
struct Counters {
    reset: Vec<(String, i64)>,
    increment: Vec<(String, i64)>,
}

/// Content as declared: counters are resolved once all styles are known.
#[derive(Clone)]
enum Content {
    Piece(Piece),
    /// `counter(name, style)`, or with a separator `counters(name, separator, style)`.
    Counter {
        name: String,
        style: String,
        separator: Option<String>,
    },
    /// `open-quote` and `close-quote`; `silent` for the `no-` forms, which
    /// only change the depth.
    Quote {
        open: bool,
        silent: bool,
    },
}

/// The `quotes` property (CSS Content §4.1), where it is declared.
#[derive(Clone)]
enum Quotes {
    None,
    /// Pairs of opening and closing marks, by depth.
    Pairs(Vec<(String, String)>),
}

impl AuthorStyles {
    /// Names the layers of a style sheet after those the sheets before it
    /// have named. Returns where each of them is in the document.
    pub fn name_layers(&mut self, sheet: &css::Stylesheet) -> Vec<usize> {
        self.layers.merge(&sheet.layers)
    }

    /// Adds the rules of a style sheet after those added so far. `layers`
    /// is what [`Self::name_layers`] returned for the sheet: the sheets it
    /// imports are added between the two.
    pub fn add_rules(&mut self, sheet: &Rc<css::Stylesheet>, layers: Vec<usize>) {
        if !sheet.rules.is_empty() {
            let part = self.parts.len() as u32;
            self.part_of.extend(std::iter::repeat_n(part, sheet.rules.len()));
            self.parts.push(Part { sheet: sheet.clone(), first: self.count, layers });
            self.count += sheet.rules.len() as u32;
        }
    }

    fn rules(&self) -> impl Iterator<Item = &Rule> {
        self.parts.iter().flat_map(|part| &part.sheet.rules)
    }

    pub fn outline(&self) -> Outline {
        let part =
            |part: &Part| (part.sheet.serial, part.sheet.rules.len() as u32, part.layers.clone());
        Outline {
            serial: self.serial.0,
            parts: self.parts.iter().map(part).collect(),
            layers: self.layers.clone(),
            since: self.since.clone(),
            unrelated: self.unrelated,
        }
    }

    /// Works out which rules these sheets add to `old`, the sheets the
    /// document had before them, so that styles computed with those can be
    /// brought up to date ([`Self::update`]). To be called once all sheets
    /// are added.
    ///
    /// That can be told when nothing is lost: every sheet of `old` is still
    /// there with the rules it had, and the layers are the same. A sheet
    /// that is elsewhere in the order counts as added: the rules that are
    /// not added are in the order they were in.
    ///
    /// `grown`: the sheets that were parsed anew from text that has only
    /// gained rules, by their serial, with the serial of the sheet they
    /// replace and which rules are new ([`css::Stylesheet::grown_from`]).
    /// `used`: the serial of the sheets the styles of the document were last
    /// computed with. If those are not `old`, what `old` had added to them
    /// counts as added here too.
    pub fn follow(&mut self, old: &Outline, grown: &HashMap<u64, (u64, Vec<u32>)>, used: u64) {
        let (base, earlier) = match &old.since {
            _ if old.serial == used => (old.serial, &[][..]),
            Some(since) => (since.base, &since.added[..]),
            None => {
                self.unrelated = old.unrelated;
                return;
            }
        };
        // Naming a layer can reorder the rules of other sheets.
        if self.layers != old.layers {
            self.unrelated = "layers-changed";
            return;
        }
        // Which sheet of `old` each sheet is, or has grown from.
        let mut by_serial: HashMap<u64, Vec<usize>> = HashMap::new();
        for (index, part) in old.parts.iter().enumerate().rev() {
            by_serial.entry(part.0).or_default().push(index);
        }
        let mut origins = Vec::with_capacity(self.parts.len());
        let mut found = 0;
        for part in &self.parts {
            let serial = part.sheet.serial;
            let replaced = grown.get(&serial).map_or(serial, |(replaced, _)| *replaced);
            let origin = by_serial.get_mut(&replaced).and_then(|indices| {
                let known = &old.parts[*indices.last()?];
                let holds =
                    part.sheet.rules.len() as u32 >= known.1 && part.layers.starts_with(&known.2);
                holds.then(|| indices.pop()).flatten()
            });
            found += usize::from(origin.is_some());
            origins.push(origin);
        }
        if found < old.parts.len() {
            self.unrelated = "rules-removed";
            return;
        }
        // The sheets that stay where they are among each other: as many
        // rules as can be, in ascending order of where they were.
        let known: Vec<(usize, usize)> = origins
            .iter()
            .enumerate()
            .filter_map(|(index, origin)| origin.map(|origin| (index, origin)))
            .collect();
        let mut kept = vec![false; self.parts.len()];
        if known.windows(2).all(|pair| pair[0].1 < pair[1].1) {
            known.iter().for_each(|(index, _)| kept[*index] = true);
        } else {
            // The most rules a run ending with each sheet has, and the
            // sheet before it in that run.
            let mut runs: Vec<(u32, Option<usize>)> = Vec::with_capacity(known.len());
            for (at, (_, origin)) in known.iter().enumerate() {
                let before = (0..at)
                    .filter(|before| known[*before].1 < *origin)
                    .max_by_key(|before| runs[*before].0);
                let rules = old.parts[*origin].1 + before.map_or(0, |before| runs[before].0);
                runs.push((rules, before));
            }
            let mut last = (0..known.len()).max_by_key(|at| runs[*at].0);
            while let Some(at) = last {
                kept[known[at].0] = true;
                last = runs[at].1;
            }
        }
        // Where the rules of each sheet of `old` began.
        let mut firsts = Vec::with_capacity(old.parts.len());
        let mut count = 0;
        for part in &old.parts {
            firsts.push(count);
            count += part.1;
        }
        let mut added = Vec::new();
        for (index, part) in self.parts.iter().enumerate() {
            let count = part.sheet.rules.len() as u32;
            let Some(origin) = origins[index].filter(|_| kept[index]) else {
                added.extend(part.first..part.first + count);
                continue;
            };
            let (was, first) = (old.parts[origin].1, firsts[origin]);
            // The rules the sheet has gained, and where those it had are now.
            let tail: Vec<u32>;
            let new = match grown.get(&part.sheet.serial) {
                Some((_, new)) => new,
                None => {
                    tail = (was..count).collect();
                    &tail
                }
            };
            added.extend(new.iter().map(|at| part.first + at));
            let within: Vec<u32> = earlier
                .iter()
                .filter(|place| (first..first + was).contains(*place))
                .map(|place| place - first)
                .collect();
            if !within.is_empty() {
                let stayed: Vec<u32> =
                    (0..count).filter(|at| new.binary_search(at).is_err()).collect();
                added.extend(within.iter().map(|at| part.first + stayed[*at as usize]));
            }
        }
        added.sort_unstable();
        self.since = Some(Since { base, added });
    }

    /// The rule at this place among the rules of all sheets, and the layer
    /// of the document it is in.
    #[inline]
    fn rule(&self, place: u32) -> (&Rule, Option<usize>) {
        let part = &self.parts[self.part_of[place as usize] as usize];
        let rule = &part.sheet.rules[(place - part.first) as usize];
        (rule, rule.layer.map(|layer| part.layers[layer]))
    }

    /// Only the cache key is reduced. Matching and accessibility still see
    /// the actual state of the window.
    pub fn state_key(&self, document: &Document, state: State) -> State {
        if trace_mode() == "full-state" {
            return State { keyboard: state.keyboard && state.focused.is_some(), ..state };
        }
        self.input_rules().dependencies.key(document, state)
    }

    fn input_rules(&self) -> &InputRules {
        self.dependencies.get_or_init(|| {
            let mut input = InputRules::default();
            let structure = &mut input.structure;
            let sibling_bound = &mut input.sibling_bound;
            let (has, has_deep, stateful) =
                (&mut input.has, &mut input.has_deep, &mut input.stateful);
            let mut found = |reach: css::Reach, keys: Vec<Key>| match reach {
                css::Reach::Siblings => sibling_bound.add(keys),
                css::Reach::Has => has.add(keys),
                css::Reach::HasDeep => has_deep.add(keys),
                css::Reach::State => stateful.add(keys),
            };
            for selector in user_agent_rules().0.iter().flat_map(|r| &r.selectors) {
                selector.survey(structure, &mut found);
                if input.dependencies.include(selector) {
                    // The incremental check below indexes only author rules.
                    input.dependencies.nonlocal = true;
                }
            }
            for (i, rule) in self.rules().enumerate() {
                input.containers |= !rule.container.is_empty();
                for (j, selector) in rule.selectors.iter().enumerate() {
                    selector.survey(structure, &mut found);
                    if input.dependencies.include(selector) {
                        input.selectors.push((i as u32, j));
                    }
                }
            }
            input
        })
    }

    /// Whether any rule is in an `@container` rule.
    pub fn queries_containers(&self) -> bool {
        self.input_rules().containers
    }

    /// If the changed matches only set color, recascade their subtrees in
    /// tree order. A different property can affect boxes, counters or even
    /// other elements through container queries, so take the full path.
    pub fn update_colors(
        &self,
        document: &Document,
        old: State,
        new: State,
        styles: &mut Styles,
        stale: &mut Vec<NodeId>,
    ) -> bool {
        let started = trace().then(std::time::Instant::now);
        let input = self.input_rules();
        if input.dependencies.nonlocal
            || input.containers
            || old.target != new.target
            || trace_mode() == "full-state"
        {
            return false;
        }
        let mut candidates = Vec::new();
        for (before, after, changed) in [
            (old.hovered, new.hovered, old.hovered != new.hovered),
            (old.active, new.active, old.active != new.active),
            (old.focused, new.focused, old.focused != new.focused || old.keyboard != new.keyboard),
        ] {
            if changed {
                for node in [before, after].into_iter().flatten() {
                    let mut current = Some(node);
                    while let Some(id) = current {
                        if candidates.contains(&id) {
                            break;
                        }
                        candidates.push(id);
                        current = document.parent_element(id);
                    }
                }
            }
        }
        let mut changed = 0;
        let mut roots = Vec::new();
        for node in candidates {
            for &(i, j) in &input.selectors {
                let (rule, _) = self.rule(i);
                let selector = &rule.selectors[j];
                if selector.matches(document, old, node) == selector.matches(document, new, node) {
                    continue;
                }
                if rule.declarations.iter().any(|d| d.name != "color") {
                    return false;
                }
                changed += 1;
                if !roots.iter().any(|&root| document.is_inclusive_ancestor(root, node)) {
                    roots.retain(|&root| !document.is_inclusive_ancestor(node, root));
                    roots.push(node);
                }
            }
        }
        let nodes: Vec<_> = roots
            .into_iter()
            .flat_map(|root| document.descendants(root))
            .filter(|&id| document.element(id).is_some())
            .collect();
        let count = nodes.len();
        let restyled = nodes.clone();
        // What is about to be overwritten: if more than colors turn out to
        // change, the styles go back to what they were, for `update`.
        let kept: Vec<(NodeId, Option<Style>, [Option<Style>; 3])> = nodes
            .iter()
            .map(|node| {
                let pseudo = |pseudo| styles.generated(*node, pseudo).map(|made| made.style);
                (*node, styles.get(*node).copied(), PSEUDOS.map(pseudo))
            })
            .collect();
        if count > 0 && !compute_elements(document, self, new, None, styles, Some(nodes), "") {
            for (node, style, pseudos) in kept {
                styles.elements[node.index()] = style;
                for (pseudo, style) in PSEUDOS.into_iter().zip(pseudos) {
                    if let (Some(made), Some(style)) =
                        (styles.generated.get_mut(&(node.index(), pseudo)), style)
                    {
                        made.style = style;
                    }
                }
            }
            return false;
        }
        stale.extend(restyled);
        if let Some(start) = started {
            eprintln!(
                "style update revision={} changed={changed} elements={count} total_us={}",
                document.revision(),
                start.elapsed().as_micros()
            );
        }
        true
    }
}

/// `sizes`: the sizes of the query containers, from a layout made with the
/// styles of a first pass. Without them, rules in `@container` do not apply.
/// `reason`: why the whole document is computed, for the measuring builds.
pub(crate) fn compute(
    document: &Document,
    author: &AuthorStyles,
    state: State,
    sizes: Option<&ContainerSizes>,
    reason: &str,
) -> Styles {
    let mut styles = Styles { elements: vec![None; document.len()], ..Styles::default() };
    compute_elements(document, author, state, sizes, &mut styles, None, reason);
    styles
}

/// What an update of the styles means for a layout that was made before it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Damage {
    /// Nothing a layout reads is different.
    None,
    /// Only the colors the boxes are painted with: every box, and every
    /// rectangle of it, is where it was.
    Paint,
    /// Boxes may be elsewhere, or be other boxes.
    Layout,
}

impl Damage {
    /// What the step from one style of an element to another means.
    fn of(old: Option<&Style>, new: Option<&Style>) -> Damage {
        // What a layout does not read, and the hue of what it paints: a
        // color that is not there at all has no rectangle (`same_coverage`).
        let plain = |style: &Style| {
            let hue = |color: Color| Color { a: color.a, ..Color::TRANSPARENT };
            let mut style = *style;
            style.border_color =
                style.border_color.map(|side| Some(hue(side.unwrap_or(style.color))));
            style.color = hue(style.color);
            style.background = hue(style.background);
            style.shadow = style.shadow.map(|shadow| Shadow { color: hue(shadow.color), ..shadow });
            (style.cursor_pointer, style.pointer_events) = (false, true);
            style
        };
        match (old, new) {
            (None, None) => Damage::None,
            (Some(old), Some(new)) if old == new => Damage::None,
            (Some(old), Some(new)) if plain(old) == plain(new) => Damage::Paint,
            _ => Damage::Layout,
        }
    }
}

impl Damage {
    /// What the step from one content of a pseudo-element to another means.
    fn of_generated(old: Option<&Generated>, new: Option<&Generated>) -> Damage {
        match (old, new) {
            (None, None) => Damage::None,
            (Some(old), Some(new)) if (&old.pieces, old.plain) == (&new.pieces, new.plain) => {
                Damage::of(Some(&old.style), Some(&new.style))
            }
            _ => Damage::Layout,
        }
    }
}

/// Whether a layout does not get to see a node: something around it has no
/// box. `from`: the node, or its parent if the node may have no box itself.
/// A `select` is sized by the texts of its options, whatever their styles.
fn unseen(document: &Document, styles: &Styles, from: Option<NodeId>) -> bool {
    let mut unseen = false;
    let mut current = from;
    while let Some(id) = current {
        if let Some(element) = document.element(id) {
            match styles.get(id) {
                Some(style) if style.display != Display::None => {
                    unseen &= element.name != "select";
                }
                _ => unseen = true,
            }
        }
        current = document.node(id).parent;
    }
    unseen
}

// currentColor can affect whether a background or shadow produces a box.
// A change in coverage requires a fresh layout even for a color rule.
fn same_coverage(old: &Style, new: &Style) -> bool {
    old.color.a == new.color.a
        && old.background.a == new.background.a
        && old.shadow.map(|s| s.color.a) == new.shadow.map(|s| s.color.a)
}

/// A subset is only supplied when the changed rules set color alone.
/// Custom properties, grids and generated text then remain valid.
/// On false the caller must discard the partial result.
fn compute_elements(
    document: &Document,
    author: &AuthorStyles,
    state: State,
    sizes: Option<&ContainerSizes>,
    styles: &mut Styles,
    subset: Option<Vec<NodeId>>,
    reason: &str,
) -> bool {
    let colors = subset.is_some();
    let mut cascade = Cascade::new(document, author, state, sizes);
    // What the ancestors of each element are, by `NodeId::index`.
    let mut above: Vec<Features> =
        vec![Features::default(); if colors { 0 } else { document.len() }];
    // Tree order guarantees that a parent is computed before its children.
    for node in subset.unwrap_or_else(|| document.elements()) {
        let ancestors = if colors {
            let mut parent = document.parent_element(node);
            let mut features = Features::default();
            while let Some(id) = parent {
                if let Some(e) = document.element(id) {
                    features = features.with(e);
                }
                parent = document.parent_element(id);
            }
            features
        } else {
            let ancestors = match document.parent_element(node) {
                Some(parent) => {
                    let parent_element = document.element(parent);
                    parent_element.map_or(above[parent.index()], |e| above[parent.index()].with(e))
                }
                None => Features::default(),
            };
            above[node.index()] = ancestors;
            ancestors
        };
        if !cascade.element(styles, node, &ancestors, colors) {
            return false;
        }
    }
    if colors {
        return true;
    }
    styles.generated = resolve_generated(document, styles);
    if let Some(start) = cascade.started {
        eprintln!(
            "style compute elements={} candidates={} excluded={} tested={} matched={} index_us={} match_us={} total_us={} reason={reason}",
            cascade.elements,
            cascade.counts.candidates,
            cascade.counts.excluded,
            cascade.tested,
            cascade.matched,
            cascade.index_us,
            cascade.matching.as_micros(),
            start.elapsed().as_micros()
        );
    }
    true
}

/// Unlayered rules are in a layer after all others (CSS Cascade 5 §6.4.3),
/// and for important declarations the order of the layers is reversed.
const UNLAYERED: u32 = u32::MAX / 2;

const PSEUDOS: [PseudoElement; 3] =
    [PseudoElement::Before, PseudoElement::After, PseudoElement::Marker];

/// The cascade of the elements of a document, one at a time, and what it
/// has cost so far (for the measuring builds).
struct Cascade<'a> {
    document: &'a Document,
    author: &'a AuthorStyles,
    author_index: &'a Index,
    state: State,
    sizes: Option<&'a ContainerSizes>,
    ranks: Vec<u32>,
    started: Option<std::time::Instant>,
    index_us: u128,
    counts: Counts,
    elements: usize,
    tested: usize,
    matched: usize,
    matching: std::time::Duration,
}

impl<'a> Cascade<'a> {
    fn new(
        document: &'a Document,
        author: &'a AuthorStyles,
        state: State,
        sizes: Option<&'a ContainerSizes>,
    ) -> Self {
        let started = trace().then(std::time::Instant::now);
        let indexing =
            started.filter(|_| author.index.get().is_none()).map(|_| std::time::Instant::now());
        let author_index = author.index.get_or_init(|| Index::new(author.rules()));
        Cascade {
            document,
            author,
            author_index,
            state,
            sizes,
            ranks: author.layers.ranks(),
            started,
            index_us: indexing.map_or(0, |start| start.elapsed().as_micros()),
            counts: Counts { unfiltered: trace_mode() == "unfiltered", ..Counts::default() },
            elements: 0,
            tested: 0,
            matched: 0,
            matching: std::time::Duration::ZERO,
        }
    }

    /// Computes the style of one element, and everything else `styles` has
    /// of it but the resolved content of its pseudo-elements. Its parent
    /// must be up to date. `ancestors`: the features of its ancestors.
    ///
    /// `colors`: only the colors are taken from the result, and false is
    /// returned if more than those would have to change.
    fn element(
        &mut self,
        styles: &mut Styles,
        node: NodeId,
        ancestors: &Features,
        colors: bool,
    ) -> bool {
        let (document, author, state, sizes) = (self.document, self.author, self.state, self.sizes);
        let author_index = self.author_index;
        let ranks = &self.ranks;
        let (user_agent_rules, user_agent) = user_agent_rules();
        let Some(element) = document.element(node) else {
            return true;
        };
        let mut matched: Vec<Matched> = Vec::new();
        let mut generated: [Vec<Matched>; 3] = Default::default();
        let sheets = [
            (
                user_agent,
                Rules::UserAgent(user_agent_rules),
                Level::UserAgent,
                Level::UserAgentImportant,
            ),
            (author_index, Rules::Author(author), Level::Author, Level::AuthorImportant),
        ];
        self.elements += 1;
        let before = self.started.map(|_| std::time::Instant::now());
        for (index, rules, normal, important) in sheets {
            // The UA style sheet is for HTML elements only (HTML §15.3 opens
            // with `@namespace "http://www.w3.org/1999/xhtml"`).
            if normal == Level::UserAgent && element.namespace != Namespace::Html {
                continue;
            }
            index.candidates(
                rules,
                element,
                ancestors,
                &mut self.counts,
                |order, rule, layer, selector| {
                    let target = match selector.pseudo_element {
                        None => &mut matched,
                        Some(PseudoElement::Before) => &mut generated[0],
                        Some(PseudoElement::After) => &mut generated[1],
                        Some(PseudoElement::Marker) => &mut generated[2],
                        Some(PseudoElement::Other) => return,
                    };
                    self.tested += 1;
                    if !selector.matches(document, state, node) {
                        return;
                    }
                    self.matched += 1;
                    // CSS Containment 3 §3.1: each query is answered by the
                    // nearest ancestor that is a container it can ask.
                    let holds = |query: &css::ContainerQuery| {
                        let mut ancestor = document.parent_element(node);
                        while let Some(candidate) = ancestor {
                            let container = styles.containers.get(&candidate.index());
                            let fits = container.is_some_and(|container| {
                                query
                                    .name
                                    .as_ref()
                                    .is_none_or(|name| container.names.contains(name))
                                    && (container.both_axes || !query.needs_height())
                            });
                            if fits {
                                let size = sizes.and_then(|sizes| sizes.get(&candidate.index()));
                                return size
                                    .is_some_and(|(width, height)| query.holds(*width, *height));
                            }
                            ancestor = document.parent_element(candidate);
                        }
                        false
                    };
                    if !rule.container.iter().all(holds) {
                        return;
                    }
                    let layer = layer.map_or(UNLAYERED, |layer| ranks[layer]);
                    for declaration in &rule.declarations {
                        let key = match declaration.important {
                            true => (important, u32::MAX - layer, selector.specificity, order),
                            false => (normal, layer, selector.specificity, order),
                        };
                        target.push((key, declaration));
                    }
                },
            );
        }
        if let Some(before) = before {
            self.matching += before.elapsed();
        }
        let hints = presentational_hints(element);
        matched.extend(hints.iter().map(|declaration| ((Level::Hint, 0, 0, 0), declaration)));
        let inline = element.attribute("style").map(css::parse_declarations).unwrap_or_default();
        for declaration in &inline {
            let level = if declaration.important { Level::InlineImportant } else { Level::Inline };
            matched.push(((level, 0, 0, 0), declaration));
        }

        let parent = document.parent_element(node);
        // Stable order also breaks ties between declarations in the same rule.
        // Custom properties and the ordinary cascade use the same order.
        matched.sort_by_key(|(key, _)| *key);
        let custom = if colors {
            styles.custom.get(&node.index()).cloned()
        } else {
            let inherited = parent.and_then(|parent| styles.custom.get(&parent.index()));
            custom_properties(&matched, inherited)
        };
        let substituted = substitute_declarations(&matched, custom.as_deref());
        for (index, declaration) in &substituted {
            matched[*index].1 = declaration;
        }
        if !colors && let Some(custom) = &custom {
            styles.custom.insert(node.index(), Rc::clone(custom));
        }

        let inherited = parent.and_then(|parent| styles.get(parent)).unwrap_or(&Style::INITIAL);
        let style = cascade(&matched, inherited);
        if colors && !styles.get(node).is_some_and(|old| same_coverage(old, &style)) {
            return false;
        }
        styles.elements[node.index()] = Some(style);

        if !colors {
            let mut container = Container { names: Vec::new(), both_axes: false };
            let mut is_container = false;
            for (_, declaration) in &matched {
                let value = declaration.value.trim();
                let kind = |kind: &str| match kind.trim().to_ascii_lowercase().as_str() {
                    "size" => Some((true, true)),
                    "inline-size" => Some((true, false)),
                    "normal" => Some((false, false)),
                    _ => None,
                };
                let names = |names: &str| -> Vec<String> {
                    names
                        .split_ascii_whitespace()
                        .filter(|name| *name != "none")
                        .map(str::to_owned)
                        .collect()
                };
                match declaration.name.as_str() {
                    "container-type" => {
                        if let Some(kind) = kind(value) {
                            (is_container, container.both_axes) = kind;
                        }
                    }
                    "container-name" => container.names = names(value),
                    // The shorthand: `name / type`.
                    "container" => {
                        let (name, type_) = value.split_once('/').unwrap_or((value, "normal"));
                        container.names = names(name);
                        (is_container, container.both_axes) = kind(type_).unwrap_or((false, false));
                    }
                    _ => {}
                }
            }
            if is_container {
                styles.containers.insert(node.index(), container);
            }

            if style.inner == Inner::Grid {
                let mut grid = Grid {
                    columns: Vec::new(),
                    auto_repeat: false,
                    rows: Vec::new(),
                    auto_rows: Vec::new(),
                    auto_columns: Vec::new(),
                    flow_column: false,
                    dense: false,
                    names: [Vec::new(), Vec::new()],
                };
                let mut areas = Vec::new();
                for (_, declaration) in &matched {
                    // Names keep their case.
                    let value = declaration.value.as_str();
                    let font_size = style.font_size;
                    match declaration.name.as_str() {
                        "grid-template-columns" => {
                            (grid.columns, grid.auto_repeat, grid.names[0]) =
                                tracks(value, font_size);
                        }
                        "grid-template-rows" => {
                            (grid.rows, _, grid.names[1]) = tracks(value, font_size);
                        }
                        "grid-auto-rows" => grid.auto_rows = tracks(value, font_size).0,
                        "grid-auto-columns" => grid.auto_columns = tracks(value, font_size).0,
                        "grid-auto-flow" => {
                            let value = value.to_ascii_lowercase();
                            grid.flow_column = value.contains("column");
                            grid.dense = value.contains("dense");
                        }
                        "grid-template-areas" => areas = grid_areas(value),
                        _ => {}
                    }
                }
                for (name, [row, column, row_end, column_end]) in areas {
                    grid.names[0].push((format!("{name}-start"), column));
                    grid.names[0].push((format!("{name}-end"), column_end));
                    grid.names[1].push((format!("{name}-start"), row));
                    grid.names[1].push((format!("{name}-end"), row_end));
                }
                styles.grids.insert(node.index(), grid);
            }
        }
        // An item of a grid may be placed by the names of its container.
        let mut container = document.parent_element(node);
        while let Some(ancestor) = container.filter(|ancestor| {
            styles.get(*ancestor).is_some_and(|style| style.display == Display::Contents)
        }) {
            container = document.parent_element(ancestor);
        }
        if let Some(grid) = container.and_then(|container| styles.grids.get(&container.index())) {
            let placed = grid_placement(&matched, grid);
            if let Some(style) = &mut styles.elements[node.index()] {
                style.grid_area = placed;
            }
        }

        if !colors {
            let own = Counters::declared(&matched);
            for (_, declaration) in matched.iter().filter(|(_, d)| d.name == "quotes") {
                match quotes_of(&declaration.value) {
                    Some(declared) => drop(styles.quotes.insert(node.index(), declared)),
                    // `auto`, or not valid: the language decides.
                    None => drop(styles.quotes.remove(&node.index())),
                }
            }
            if !own.reset.is_empty() || !own.increment.is_empty() {
                styles.counters.insert(node.index(), own);
            }
        }
        let pseudos = [PseudoElement::Before, PseudoElement::After, PseudoElement::Marker];
        for (pseudo, mut matched) in pseudos.into_iter().zip(generated) {
            // Replaced elements and controls generate no content (CSS Content §2).
            const NO_CONTENT: [&str; 13] = [
                "img", "input", "br", "textarea", "select", "iframe", "video", "audio", "canvas",
                "object", "embed", "meter", "progress",
            ];
            if matched.is_empty()
                || element.namespace != Namespace::Html
                || NO_CONTENT.contains(&element.name.as_str())
            {
                continue;
            }
            // A pseudo-element sees the custom properties of its element.
            let substituted = substitute_declarations(&matched, custom.as_deref());
            for (index, declaration) in &substituted {
                matched[*index].1 = declaration;
            }
            matched.sort_by_key(|(key, _)| *key);
            let pseudo_style = cascade(&matched, &style);
            if colors {
                if let Some(existing) = styles.generated.get_mut(&(node.index(), pseudo)) {
                    if !same_coverage(&existing.style, &pseudo_style) {
                        return false;
                    }
                    existing.style = pseudo_style;
                }
                continue;
            }
            // The winning declaration is the last valid one.
            let content = matched
                .iter()
                .rev()
                .filter(|(_, declaration)| declaration.name == "content")
                .find_map(|(_, declaration)| content(&declaration.value, element));
            // Content that is empty still makes a box, which may be styled.
            if let Some(content) = content.flatten() {
                let counters = Counters::declared(&matched);
                styles.hold(Pending { node, pseudo, style: pseudo_style, content, counters });
            }
        }
        true
    }
}

impl Pending {
    /// Whether the content has a counter or a quote: what it comes to
    /// depends on the elements before this one.
    fn flows(&self) -> bool {
        self.content.iter().any(|item| !matches!(item, Content::Piece(_)))
    }
}

impl Styles {
    /// Keeps the declared content of a pseudo-element.
    fn hold(&mut self, pending: Pending) {
        self.flowing += usize::from(pending.flows());
        if let Some(old) = self.pending.insert((pending.node.index(), pending.pseudo), pending) {
            self.flowing -= usize::from(old.flows());
        }
    }

    /// Forgets what the declarations of an element made of it, besides its
    /// style and the resolved content of its pseudo-elements.
    fn forget(&mut self, index: usize) {
        self.custom.remove(&index);
        self.containers.remove(&index);
        self.grids.remove(&index);
        self.counters.remove(&index);
        self.quotes.remove(&index);
        for pseudo in PSEUDOS {
            if let Some(old) = self.pending.remove(&(index, pseudo)) {
                self.flowing -= usize::from(old.flows());
            }
        }
    }

    /// The content of a pseudo-element that has no counter and no quote:
    /// what [`resolve_generated`] makes of it.
    fn settle(&mut self, node: NodeId, pseudo: PseudoElement) {
        let key = (node.index(), pseudo);
        let Some(pending) = self.pending.get(&key) else {
            self.generated.remove(&key);
            return;
        };
        let texts = pending.content.iter().filter_map(|item| match item {
            Content::Piece(Piece::Text(text)) if text.is_empty() => None,
            Content::Piece(piece) => Some(piece.clone()),
            _ => None,
        });
        let pieces: Vec<Piece> = texts.collect();
        let plain =
            pending.content.iter().all(|item| matches!(item, Content::Piece(Piece::Text(_))));
        let generated = Generated { style: pending.style, pieces, plain };
        self.generated.insert(key, generated);
    }

    /// Where these styles differ from `other`, if they do: for the check of
    /// [`AuthorStyles::update`] against a computation of the whole document.
    pub fn difference(&self, other: &Styles) -> Option<String> {
        fn keys<K: Copy + Ord + Hash + std::fmt::Debug, V: PartialEq>(
            what: &str,
            ours: &HashMap<K, V>,
            theirs: &HashMap<K, V>,
        ) -> Option<String> {
            let mut all: Vec<K> = ours.keys().chain(theirs.keys()).copied().collect();
            all.sort();
            all.dedup();
            let differs = all.into_iter().find(|key| ours.get(key) != theirs.get(key))?;
            Some(format!("{what} of {differs:?}"))
        }
        let length = self.elements.len().max(other.elements.len());
        let style = |styles: &Styles, index: usize| styles.elements.get(index).copied().flatten();
        if let Some(index) = (0..length).find(|index| style(self, *index) != style(other, *index)) {
            return Some(format!(
                "style of {index}: {:?} / {:?}",
                style(self, index),
                style(other, index)
            ));
        }
        let generated = |styles: &Styles| -> HashMap<(usize, u8), Generated> {
            let entries = styles.generated.iter();
            entries.map(|((node, pseudo), value)| ((*node, *pseudo as u8), value.clone())).collect()
        };
        keys("custom properties", &self.custom, &other.custom)
            .or_else(|| keys("container", &self.containers, &other.containers))
            .or_else(|| keys("grid", &self.grids, &other.grids))
            .or_else(|| keys("generated content", &generated(self), &generated(other)))
    }
}

/// The elements to compute again after a change, while they are collected.
struct Marking<'a> {
    document: &'a Document,
    input: &'a InputRules,
    /// By depth and then by [`NodeId::index`], so that parents come before
    /// their children: whether the descendants are to follow whatever comes
    /// of the element.
    queue: BTreeMap<(usize, usize), bool>,
}

impl Marking<'_> {
    fn add(&mut self, node: NodeId, subtree: bool) {
        let parent = |node: &NodeId| self.document.node(*node).parent;
        let depth = std::iter::successors(parent(&node), parent).count();
        *self.queue.entry((depth, node.index())).or_default() |= subtree;
    }

    /// A sibling of what changed: its own matches may be different, and
    /// those of its descendants if a selector looks at its siblings from
    /// further down.
    fn sibling(&mut self, node: NodeId) {
        if let Some(element) = self.document.element(node) {
            self.add(node, self.input.sibling_bound.may_match(element));
        }
    }

    fn following(&mut self, node: NodeId) {
        let Some(parent) = self.document.node(node).parent else { return };
        let siblings = &self.document.node(parent).children;
        let after = siblings.iter().position(|sibling| *sibling == node).map_or(0, |at| at + 1);
        for sibling in &siblings[after..] {
            self.sibling(*sibling);
        }
    }

    /// The attributes or the state of an element may be different.
    fn touch(&mut self, element: NodeId) {
        self.add(element, true);
        if self.input.structure.siblings {
            self.following(element);
        }
        self.has(self.document.parent_element(element));
    }

    /// Something changed below `from`: `:has()` may say otherwise of it
    /// and its ancestors.
    fn has(&mut self, mut from: Option<NodeId>) {
        if self.input.has.is_empty() && self.input.has_deep.is_empty() {
            return;
        }
        while let Some(node) = from {
            if let Some(element) = self.document.element(node) {
                if self.input.has_deep.may_match(element) {
                    self.add(node, true);
                } else if self.input.has.may_match(element) {
                    self.add(node, false);
                }
            }
            from = self.document.parent_element(node);
        }
    }

    /// The input state may be different for `from` and its ancestors
    /// (`:hover` and the like hold for the ancestors too).
    fn path(&mut self, from: NodeId) {
        let mut current = Some(from);
        while let Some(node) = current {
            let Some(element) = self.document.element(node) else { return };
            let deep =
                self.input.stateful.may_match(element) || self.input.has_deep.may_match(element);
            self.add(node, deep);
            if self.input.structure.state_siblings {
                self.following(node);
            }
            current = self.document.parent_element(node);
        }
    }
}

/// The features of the ancestors of an element. `known` remembers, by
/// [`NodeId::index`], what the children of the elements asked so far inherit.
fn features_above(
    document: &Document,
    node: NodeId,
    known: &mut HashMap<usize, Features>,
) -> Features {
    let Some(parent) = document.parent_element(node) else {
        return Features::default();
    };
    if let Some(features) = known.get(&parent.index()) {
        return *features;
    }
    let above = features_above(document, parent, known);
    let features = document.element(parent).map_or(above, |element| above.with(element));
    known.insert(parent.index(), features);
    features
}

impl AuthorStyles {
    /// A number that tells these style sheets from all others a document has had.
    pub fn serial(&self) -> u64 {
        self.serial.0
    }

    /// Brings `styles` up to date after changes to the document, computing
    /// only the elements that the changes can reach. `styles` are those of
    /// the document before `changes`, with these style sheets. `old` and
    /// `new`: the state the cache keys of then and now have (what of the
    /// input state the sheets depend on). `state`: the state as it is.
    /// `with`: the serial of the style sheets `styles` were computed with.
    /// If those are not these, the elements that the rules these add to
    /// them match are computed again too.
    ///
    /// An error: it cannot be told what the changes reach, or they reach
    /// most of the document, and the styles are to be computed afresh. It
    /// says why, for the measuring builds. Else, what the changes mean for
    /// a layout of the document as it was before them, and in `stale` the
    /// nodes that a layout may see a difference at: those whose own box,
    /// text or children are not what they were. (An error may leave some
    /// there: the layout is then made anew.)
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        document: &Document,
        changes: &[Change],
        (old, new): (State, State),
        state: State,
        styles: &mut Styles,
        with: u64,
        stale: &mut Vec<NodeId>,
    ) -> Result<Damage, &'static str> {
        let started = trace().then(std::time::Instant::now);
        let added = match &self.since {
            _ if with == self.serial.0 => &[][..],
            Some(since) if since.base == with => &since.added[..],
            Some(_) => return Err("sheets-unrelated"),
            None if self.unrelated.is_empty() => return Err("sheets-unknown"),
            None => return Err(self.unrelated),
        };
        let input = self.input_rules();
        let structure = &input.structure;
        // Container queries need a layout, validity looks across the whole
        // tree, and such a `:has()` outside the subtree of its element.
        if input.containers {
            return Err("container-rules");
        }
        if structure.validity {
            return Err("validity-rules");
        }
        if structure.has_unbounded {
            return Err("unbounded-has");
        }
        if old.target != new.target {
            return Err("target");
        }
        let connected = |node: NodeId| document.is_inclusive_ancestor(Document::ROOT, node);
        let is_element = |node: NodeId| document.element(node).is_some();
        let mut marking = Marking { document, input, queue: BTreeMap::new() };
        // The elements the input state is about, then and now.
        let pointed: Vec<NodeId> =
            [old.hovered, old.active, old.focused, new.hovered, new.active, new.focused]
                .into_iter()
                .flatten()
                .collect();
        let mut seen = HashSet::new();
        // Subtrees that are out of the document, and parents whose list of
        // element children is different.
        let (mut gone, mut parents) = (Vec::new(), Vec::new());
        for change in changes.iter().filter(|change| seen.insert(**change)) {
            match *change {
                Change::Element(element) => {
                    if is_element(element) && connected(element) {
                        marking.touch(element);
                    }
                }
                Change::Emptiness(parent) => {
                    if structure.empty && is_element(parent) && connected(parent) {
                        marking.touch(parent);
                    }
                }
                // Nothing a selector asks about.
                Change::Shown(_) => {}
                Change::Inserted(parent, child) | Change::Removed(parent, child) => {
                    let removal = matches!(change, Change::Removed(..));
                    if removal && !connected(child) {
                        gone.push(child);
                    }
                    if !is_element(child) || !connected(parent) {
                        continue;
                    }
                    // The root element: `:root`, and what everything inherits.
                    if !is_element(parent) {
                        return Err("root");
                    }
                    if !removal && connected(child) {
                        marking.add(child, true);
                    }
                    if !parents.contains(&parent) {
                        parents.push(parent);
                    }
                    // `:hover` and the like hold for the ancestors of the
                    // element the pointer is on.
                    if pointed.iter().any(|node| document.is_inclusive_ancestor(child, *node)) {
                        marking.path(parent);
                    }
                }
            }
        }
        for parent in &parents {
            if structure.siblings || structure.positions {
                for child in &document.node(*parent).children {
                    marking.sibling(*child);
                }
            }
            marking.has(Some(*parent));
        }
        if old != new {
            for node in pointed.into_iter().filter(|node| connected(*node)) {
                marking.path(node);
            }
        }
        // The elements a new rule matches, or whose pseudo-elements it
        // matches. Nothing else is different for the rule being there: the
        // rules that were there are in the order and the layers they were
        // in, and what the descendants inherit follows from the elements.
        if !added.is_empty() {
            let mut selectors: HashMap<u64, Vec<&css::Selector>> = HashMap::new();
            for place in added {
                for selector in &self.rule(*place).0.selectors {
                    if selector.pseudo_element != Some(PseudoElement::Other) {
                        selectors.entry(hash_of(selector.key())).or_default().push(selector);
                    }
                }
            }
            for node in document.elements() {
                let Some(element) = document.element(node) else { continue };
                let id = element.attribute("id").map(Key::Id);
                let classes = element.attribute("class").unwrap_or("").split_ascii_whitespace();
                let mut keys = id
                    .into_iter()
                    .chain(classes.map(Key::Class))
                    .chain([Key::Type(element.name.as_str()), Key::Any]);
                let matches = |key| {
                    let list = selectors.get(&hash_of(key));
                    list.is_some_and(|list| list.iter().any(|s| s.matches(document, state, node)))
                };
                if keys.any(matches) {
                    marking.add(node, false);
                }
            }
        }

        // Following the changes costs more for each element than computing
        // them all in order: it is not worth it for most of a document.
        let most = styles.elements.iter().flatten().count() / 2;
        let mut marked = 0;
        for ((_, index), subtree) in &marking.queue {
            marked += 1;
            if *subtree {
                let inside = document.descendants(NodeId::from_index(*index));
                marked += inside.iter().filter(|node| document.element(**node).is_some()).count();
            }
            if marked > most {
                return Err("most-marked");
            }
        }

        if styles.elements.len() < document.len() {
            styles.elements.resize(document.len(), None);
        }
        for root in gone {
            for node in document.descendants(root) {
                let index = node.index();
                if styles.elements[index].take().is_some() {
                    styles.forget(index);
                    for pseudo in PSEUDOS {
                        styles.generated.remove(&(index, pseudo));
                    }
                }
            }
        }
        let mut damage = Damage::None;
        let mut cascade = Cascade::new(document, self, state, None);
        let mut above = HashMap::new();
        let mut restyled = Vec::new();
        let (mut changed, mut shown) = (0, false);
        while let Some(((depth, index), mut subtree)) = marking.queue.pop_first() {
            let node = NodeId::from_index(index);
            if !is_element(node) {
                continue;
            }
            let ancestors = features_above(document, node, &mut above);
            let old_style = styles.elements[index];
            let old_custom = styles.custom.get(&index).cloned();
            let old_grid = styles.grids.get(&index).cloned();
            styles.forget(index);
            cascade.element(styles, node, &ancestors, false);
            restyled.push(node);
            let style = styles.elements[index];
            let is = |style: &Option<Style>, display| style.is_some_and(|s| s.display == display);
            // The pseudo-elements of the descendants come and go with it.
            shown |=
                old_style.is_some() && is(&old_style, Display::None) != is(&style, Display::None);
            // Where a grid item goes is decided by the container, which is
            // past any ancestors with `display: contents`.
            subtree |= old_grid.as_ref() != styles.grids.get(&index)
                || is(&old_style, Display::Contents) != is(&style, Display::Contents);
            let custom = styles.custom.get(&index);
            let same_custom = match (&old_custom, custom) {
                (None, None) => true,
                (Some(old), Some(new)) => Rc::ptr_eq(old, new) || old == new,
                _ => false,
            };
            changed += usize::from(old_style != style);
            if old_style != style || old_grid.as_ref() != styles.grids.get(&index) {
                stale.push(node);
            }
            if damage < Damage::Layout {
                let new_grid = styles.grids.get(&index);
                let own = match old_grid.as_ref() == new_grid {
                    true => Damage::of(old_style.as_ref(), style.as_ref()),
                    false => Damage::Layout,
                };
                // The ancestors come first: their styles are the new ones.
                if own > damage && !unseen(document, styles, document.node(node).parent) {
                    damage = own;
                }
            }
            // What the children inherit.
            if subtree || old_style != style || !same_custom {
                for child in &document.node(node).children {
                    if is_element(*child) {
                        *marking.queue.entry((depth + 1, child.index())).or_default() |= subtree;
                    }
                }
            }
        }
        // Counters and quotes run through the document in tree order.
        let moved = !parents.is_empty();
        let walked = shown || (styles.flowing > 0 && (moved || !restyled.is_empty()));
        if walked {
            let generated = resolve_generated(document, styles);
            let old = std::mem::replace(&mut styles.generated, generated);
            if old.len() != styles.generated.len() {
                damage = Damage::Layout;
            }
            for (key, old) in &old {
                let own = Damage::of_generated(Some(old), styles.generated.get(key));
                if own != Damage::None {
                    stale.push(NodeId::from_index(key.0));
                }
                damage = damage.max(own);
            }
            let added = styles.generated.keys().filter(|key| !old.contains_key(key));
            stale.extend(added.map(|key| NodeId::from_index(key.0)));
        } else if !styles.pending.is_empty() || !styles.generated.is_empty() {
            // Whether an element and all its ancestors have a box. The
            // elements come parents first, so mostly the parent is known.
            let mut boxes: HashMap<usize, bool> = HashMap::new();
            for node in &restyled {
                let mut path = vec![*node];
                let mut known = None;
                while known.is_none() {
                    let parent = path.last().and_then(|last| document.parent_element(*last));
                    known = match parent {
                        Some(parent) => boxes.get(&parent.index()).copied(),
                        None => Some(true),
                    };
                    path.extend(parent.filter(|_| known.is_none()));
                }
                let mut rendered = known == Some(true);
                for element in path.into_iter().rev() {
                    let shown = styles.get(element).is_some_and(|s| s.display != Display::None);
                    rendered = rendered && shown;
                    boxes.insert(element.index(), rendered);
                }
                for pseudo in PSEUDOS {
                    let key = (node.index(), pseudo);
                    let old = styles.generated.get(&key).cloned();
                    match rendered {
                        true => styles.settle(*node, pseudo),
                        false => drop(styles.generated.remove(&key)),
                    }
                    let new = styles.generated.get(&key);
                    let own = Damage::of_generated(old.as_ref(), new);
                    if own != Damage::None {
                        stale.push(*node);
                    }
                    damage = damage.max(own);
                }
            }
        }
        // What a layout reads of the document besides the styles: the nodes
        // that have boxes, the texts, and some attributes of the elements.
        for change in changes {
            match *change {
                Change::Element(_) | Change::Emptiness(_) => {}
                Change::Shown(node) => stale.push(node),
                // The subtree that has moved is as it was, unless its styles
                // are not, which is told above.
                Change::Inserted(parent, _) | Change::Removed(parent, _) => stale.push(parent),
            }
        }
        for change in changes {
            if damage == Damage::Layout {
                break;
            }
            let seen = match *change {
                Change::Element(_) | Change::Emptiness(_) => false,
                Change::Shown(node) => connected(node) && !unseen(document, styles, Some(node)),
                Change::Inserted(parent, child) | Change::Removed(parent, child) => {
                    !matches!(document.node(child).data, NodeData::Comment(_))
                        && connected(parent)
                        && !unseen(document, styles, Some(parent))
                }
            };
            if seen {
                damage = Damage::Layout;
            }
        }
        if let Some(start) = started {
            eprintln!(
                "style partial revision={} changes={} restyled={} changed={changed} walked={walked} damage={damage:?} total_us={} rules={}",
                document.revision(),
                changes.len(),
                restyled.len(),
                start.elapsed().as_micros(),
                added.len()
            );
        }
        Ok(damage)
    }
}

/// The content of a pseudo-element, until its counters and quotes are resolved.
#[derive(Clone)]
struct Pending {
    node: NodeId,
    pseudo: PseudoElement,
    style: Style,
    content: Vec<Content>,
    /// What the pseudo-element itself does to counters.
    counters: Counters,
}

impl Counters {
    fn declared(matched: &[Matched]) -> Counters {
        let mut own = Counters::default();
        for (_, declaration) in matched {
            match declaration.name.as_str() {
                "counter-reset" => own.reset = counter_list(&declaration.value, 0),
                "counter-increment" => own.increment = counter_list(&declaration.value, 1),
                _ => {}
            }
        }
        own
    }
}

/// `quotes`: `none`, or pairs of strings. `None` for `auto` and what is not valid.
fn quotes_of(value: &str) -> Option<Quotes> {
    if value.trim().eq_ignore_ascii_case("none") {
        return Some(Quotes::None);
    }
    let chars: Vec<char> = value.trim().chars().collect();
    let mut strings = Vec::new();
    let mut position = 0;
    while position < chars.len() {
        if chars[position].is_whitespace() {
            position += 1;
            continue;
        }
        let (string, end) = css_string(&chars, position)?;
        strings.push(string);
        position = end;
    }
    let pairs: Vec<(String, String)> = strings
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[open, close]| (open.clone(), close.clone()))
        .collect();
    (!pairs.is_empty() && strings.len() % 2 == 0).then_some(Quotes::Pairs(pairs))
}

/// The quotation marks of a language (CLDR), outer and inner: what
/// `quotes: auto` uses.
fn language_quotes(language: &str) -> [(&'static str, &'static str); 2] {
    match language.split('-').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "fr" => [("\u{AB}", "\u{BB}"), ("\u{AB}", "\u{BB}")],
        "de" => [("\u{201E}", "\u{201C}"), ("\u{201A}", "\u{2018}")],
        "ja" => [("\u{300C}", "\u{300D}"), ("\u{300E}", "\u{300F}")],
        _ => [("\u{201C}", "\u{201D}"), ("\u{2018}", "\u{2019}")],
    }
}

/// CSS Counter Styles §6, for the predefined styles that pages use. A value
/// the style cannot represent falls back to decimal.
fn counter_text(value: i64, style: &str) -> String {
    let alphabetic = |first: char, letters: i64| {
        let mut text = Vec::new();
        let mut rest = value;
        while rest > 0 {
            rest -= 1;
            text.push(char::from_u32(first as u32 + (rest % letters) as u32).unwrap_or(first));
            rest /= letters;
        }
        text.iter().rev().collect::<String>()
    };
    let roman = || {
        const SYMBOLS: [(i64, &str); 13] = [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ];
        let mut rest = value;
        let mut text = String::new();
        for (worth, symbol) in SYMBOLS {
            while rest >= worth {
                text.push_str(symbol);
                rest -= worth;
            }
        }
        text
    };
    match style {
        "none" => String::new(),
        "disc" => "\u{2022}".into(),
        "circle" => "\u{25E6}".into(),
        "square" => "\u{25A0}".into(),
        "decimal-leading-zero" if (0..10).contains(&value) => format!("0{value}"),
        "lower-roman" if (1..4000).contains(&value) => roman(),
        "upper-roman" if (1..4000).contains(&value) => roman().to_uppercase(),
        "lower-alpha" | "lower-latin" if value >= 1 => alphabetic('a', 26),
        "upper-alpha" | "upper-latin" if value >= 1 => alphabetic('A', 26),
        // α to ω without the final sigma.
        "lower-greek" if value >= 1 => {
            let text = alphabetic('\u{3B1}', 24);
            text.chars()
                .map(|c| if c >= '\u{3C2}' { char::from_u32(c as u32 + 1).unwrap_or(c) } else { c })
                .collect()
        }
        _ => value.to_string(),
    }
}

/// Turns the declared content of the pseudo-elements into pieces. Counters
/// (CSS Lists §4) and the depth of quotes (CSS Content §4.2) are state that
/// runs through the document in tree order: a counter is in scope for the
/// element that made it, its descendants, and its following siblings and
/// their descendants.
fn resolve_generated(
    document: &Document,
    styles: &Styles,
) -> HashMap<(usize, PseudoElement), Generated> {
    struct Walk<'a> {
        document: &'a Document,
        styles: &'a Styles,
        counters: &'a HashMap<usize, Counters>,
        quotes: &'a HashMap<usize, Quotes>,
        pending: &'a HashMap<(usize, PseudoElement), Pending>,
        /// The counters in scope: name, value, and the depth of the element that made it.
        scope: Vec<(String, i64, usize)>,
        quote_depth: usize,
        resolved: HashMap<(usize, PseudoElement), Generated>,
    }
    impl<'a> Walk<'a> {
        fn apply(&mut self, own: &Counters, depth: usize) {
            for (name, value) in &own.reset {
                let sibling = self.scope.iter_mut().rev().find(|c| c.0 == *name && c.2 == depth);
                match sibling {
                    Some(counter) => counter.1 = *value,
                    None => self.scope.push((name.clone(), *value, depth)),
                }
            }
            for (name, by) in &own.increment {
                match self.scope.iter_mut().rev().find(|counter| counter.0 == *name) {
                    Some(counter) => counter.1 += by,
                    None => self.scope.push((name.clone(), *by, depth)),
                }
            }
        }

        /// The marks of the element at a depth of quotes: its `quotes`, or
        /// its ancestors', or those of its language.
        fn marks(&self, node: NodeId, depth: usize) -> (String, String) {
            let mut ancestor = Some(node);
            while let Some(current) = ancestor {
                match self.quotes.get(&current.index()) {
                    Some(Quotes::None) => return (String::new(), String::new()),
                    Some(Quotes::Pairs(pairs)) => return pairs[depth.min(pairs.len() - 1)].clone(),
                    None => ancestor = self.document.parent_element(current),
                }
            }
            let mut ancestor = Some(node);
            let mut language = "";
            while let Some(current) = ancestor {
                if let Some(lang) = self.document.element(current).and_then(|e| e.attribute("lang"))
                {
                    language = lang;
                    break;
                }
                ancestor = self.document.parent_element(current);
            }
            let (open, close) = language_quotes(language)[depth.min(1)];
            (open.to_owned(), close.to_owned())
        }

        fn resolve(&mut self, node: NodeId, pseudo: PseudoElement, depth: usize) {
            let pending: &'a Pending = match self.pending.get(&(node.index(), pseudo)) {
                Some(pending) => pending,
                None => return,
            };
            // The counters of a pseudo-element are those of a child of its
            // element: one it makes is gone after it.
            let outer = self.scope.len();
            self.apply(&pending.counters, depth + 1);
            let mut pieces: Vec<Piece> = Vec::new();
            let plain =
                pending.content.iter().all(|item| matches!(item, Content::Piece(Piece::Text(_))));
            for item in &pending.content {
                match item {
                    Content::Piece(Piece::Text(text)) if text.is_empty() => {}
                    Content::Piece(piece) => pieces.push(piece.clone()),
                    Content::Counter { name, style, separator } => {
                        let mut values = self.scope.iter().filter(|c| c.0 == *name).map(|c| c.1);
                        let text = match separator {
                            None => counter_text(values.next_back().unwrap_or(0), style),
                            Some(separator) => {
                                let mut all: Vec<String> =
                                    values.map(|value| counter_text(value, style)).collect();
                                if all.is_empty() {
                                    all.push(counter_text(0, style));
                                }
                                all.join(separator)
                            }
                        };
                        if !text.is_empty() {
                            pieces.push(Piece::Counter(text));
                        }
                    }
                    Content::Quote { open, silent } => {
                        let (open, silent) = (*open, *silent);
                        // Closing leaves the depth first: the mark is that of
                        // the level it closes.
                        if !open {
                            self.quote_depth = self.quote_depth.saturating_sub(1);
                        }
                        let (opening, closing) = self.marks(node, self.quote_depth);
                        if open {
                            self.quote_depth += 1;
                        }
                        let mark = if open { opening } else { closing };
                        if !silent && !mark.is_empty() {
                            pieces.push(Piece::Text(mark));
                        }
                    }
                }
            }
            self.scope.truncate(outer);
            self.resolved
                .insert((node.index(), pseudo), Generated { style: pending.style, pieces, plain });
        }

        fn element(&mut self, node: NodeId, depth: usize) {
            // An element without a box does not touch counters.
            if self.styles.get(node).is_none_or(|style| style.display == Display::None) {
                return;
            }
            // HTML §15.3.7.3: lists count their items with `list-item`. An ol
            // starts where it says, and counts down when it is reversed.
            if let Some(element) = self.document.element(node) {
                let items = || {
                    let children = self.document.node(node).children.iter();
                    children.filter(|child| self.document.is_element(**child, "li")).count() as i64
                };
                let reversed = |element: &Element| element.attribute("reversed").is_some();
                match element.name.as_str() {
                    "ol" | "ul" | "menu" | "dir" => {
                        let start = element.attribute("start").and_then(|v| v.trim().parse().ok());
                        let before = match (reversed(element) && element.name == "ol", start) {
                            (true, start) => start.unwrap_or_else(items) + 1,
                            (false, start) => {
                                start.filter(|_| element.name == "ol").unwrap_or(1) - 1
                            }
                        };
                        self.scope.push(("list-item".to_owned(), before, depth));
                    }
                    "li" => {
                        let list = self.document.parent_element(node);
                        let down = list
                            .and_then(|list| self.document.element(list))
                            .is_some_and(|list| list.name == "ol" && reversed(list));
                        let own = Counters {
                            reset: Vec::new(),
                            increment: vec![("list-item".to_owned(), if down { -1 } else { 1 })],
                        };
                        self.apply(&own, depth);
                    }
                    _ => {}
                }
            }
            if let Some(own) = self.counters.get(&node.index()) {
                self.apply(own, depth);
            }
            self.resolve(node, PseudoElement::Marker, depth);
            self.resolve(node, PseudoElement::Before, depth);
            for child in &self.document.node(node).children {
                if matches!(self.document.node(*child).data, NodeData::Element(_)) {
                    self.element(*child, depth + 1);
                }
            }
            self.resolve(node, PseudoElement::After, depth);
            self.scope.retain(|counter| counter.2 <= depth);
        }
    }
    let mut walk = Walk {
        document,
        styles,
        counters: &styles.counters,
        quotes: &styles.quotes,
        pending: &styles.pending,
        scope: Vec::new(),
        quote_depth: 0,
        resolved: HashMap::new(),
    };
    if !walk.pending.is_empty() {
        for child in &document.node(Document::ROOT).children {
            if matches!(document.node(*child).data, NodeData::Element(_)) {
                walk.element(*child, 0);
            }
        }
    }
    walk.resolved
}

/// CSS Variables §2: the custom properties of an element are those of its
/// parent, and what its own declarations set. Takes declarations in
/// cascade order. `None` if there are none at all.
fn custom_properties(matched: &[Matched], inherited: Option<&Custom>) -> Option<Custom> {
    if !matched.iter().any(|(_, declaration)| declaration.name.starts_with("--")) {
        return inherited.cloned();
    }
    let mut all = inherited.map(|inherited| (**inherited).clone()).unwrap_or_default();
    let own: Vec<&Declaration> =
        matched.iter().map(|(_, d)| *d).filter(|d| d.name.starts_with("--")).collect();
    for declaration in &own {
        all.insert(declaration.name.clone(), declaration.value.clone());
    }
    // A property may refer to others of the same element, in any order.
    for declaration in own {
        match substitute(&declaration.value, Some(&all), SUBSTITUTION_DEPTH) {
            Some(value) => all.insert(declaration.name.clone(), value),
            // Invalid at computed-value time: as if it had not been set.
            None => all.remove(&declaration.name),
        };
    }
    Some(Rc::new(all))
}

/// How deep `var()` may lead to further `var()`: enough for real style
/// sheets, and an end for properties that refer to each other in a cycle.
const SUBSTITUTION_DEPTH: u8 = 16;

/// CSS Variables §3 `var()`: the value with every `var()` replaced by the
/// custom property it names, or else by its fallback. `None` if one has neither.
fn substitute(value: &str, custom: Option<&HashMap<String, String>>, depth: u8) -> Option<String> {
    let Some(start) = value.to_ascii_lowercase().find("var(") else {
        return Some(value.to_owned());
    };
    let depth = depth.checked_sub(1)?;
    let open = start + "var".len();
    let mut level = 0;
    let close = open
        + value[open..].char_indices().find_map(|(index, c)| {
            level += i32::from(c == '(') - i32::from(c == ')');
            (level == 0).then_some(index)
        })?;
    let arguments = &value[open + 1..close];
    let (name, fallback) = match arguments.split_once(',') {
        Some((name, fallback)) => (name.trim(), Some(fallback.trim())),
        None => (arguments.trim(), None),
    };
    let replacement = custom
        .and_then(|custom| custom.get(name))
        .and_then(|value| substitute(value, custom, depth))
        .or_else(|| substitute(fallback?, custom, depth))?;
    let rest = substitute(&value[close + 1..], custom, depth + 1)?;
    Some(format!("{}{replacement}{rest}", &value[..start]))
}

/// The declarations that use `var()`, by their index in `matched`, with the
/// custom properties filled in. One that cannot be filled in is invalid at
/// computed-value time, and behaves as `unset` (CSS Variables §3.1).
fn substitute_declarations(
    matched: &[Matched],
    custom: Option<&HashMap<String, String>>,
) -> Vec<(usize, Declaration)> {
    let uses_var = |declaration: &Declaration| {
        !declaration.name.starts_with("--")
            && declaration.value.as_bytes().windows(4).any(|s| s.eq_ignore_ascii_case(b"var("))
    };
    matched
        .iter()
        .enumerate()
        .filter(|(_, (_, declaration))| uses_var(declaration))
        .map(|(index, (_, declaration))| {
            let value = substitute(&declaration.value, custom, SUBSTITUTION_DEPTH)
                .unwrap_or_else(|| "unset".into());
            let name = declaration.name.clone();
            (index, Declaration { name, value, important: declaration.important })
        })
        .collect()
}

/// Applies declarations in cascade order on top of what is inherited.
fn cascade(matched: &[Matched], inherited: &Style) -> Style {
    let mut style = Style::inherit(inherited);
    // Resolve em against the final font size. Keep the rest of each shorthand
    // for its turn in the cascade, without parsing it twice.
    let mut fonts = Vec::new();
    for (_, declaration) in matched {
        match declaration.name.as_str() {
            "font-size" | "font-family" => {
                apply(&mut style, &declaration.name, &declaration.value, inherited)
            }
            "font" => {
                let font = font_shorthand(&declaration.value);
                if let Some(font) = &font {
                    apply(&mut style, "font-size", &font.size, inherited);
                    apply(&mut style, "font-family", &font.family, inherited);
                }
                fonts.push(font);
            }
            _ => {}
        }
    }
    // Chromium: text whose family is just `monospace` is smaller by default.
    // A size that is a keyword is looked up for that default; one that is
    // relative to such a size is scaled when the family changes to or from
    // monospace; a length is left alone.
    match style.size_origin {
        SizeOrigin::Keyword(index) => {
            style.font_size = KEYWORD_SIZES[usize::from(style.fixed_default)][usize::from(index)];
        }
        SizeOrigin::Relative if style.fixed_default != inherited.fixed_default => {
            let scale = if style.fixed_default { 13.0 / 16.0 } else { 16.0 / 13.0 };
            style.font_size *= scale;
        }
        _ => {}
    }
    let mut fonts = fonts.into_iter();
    for (_, declaration) in matched {
        match declaration.name.as_str() {
            "font-size" | "font-family" => {}
            "font" => {
                if let Some(Some(font)) = fonts.next() {
                    apply(&mut style, "font-weight", &font.weight, inherited);
                    apply(&mut style, "line-height", &font.line_height, inherited);
                }
            }
            name => apply(&mut style, name, &declaration.value, inherited),
        }
    }
    // CSS 2 §10.8.1: a line height that is a number is inherited as the
    // number, and is that many times the font size of each element.
    if let Some(factor) = style.line_factor {
        style.line_height = Some(factor * style.font_size);
    }
    style
}

/// Where a font size comes from, as far as Chromium's rule for the size of
/// monospace text cares.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SizeOrigin {
    /// `xx-small` to `xx-large`, by index: the size is looked up again when
    /// the family becomes monospace or stops being it.
    Keyword(u8),
    /// Relative to a size that is itself a keyword or relative: scaled by
    /// 13/16 when the family becomes monospace.
    Relative,
    /// A length. It stays what it is, also for descendants.
    Absolute,
}

/// The font sizes of the keywords, for the default sizes 16px and 13px.
const KEYWORD_SIZES: [[f32; 7]; 2] =
    [[9.0, 10.0, 13.0, 16.0, 18.0, 24.0, 32.0], [9.0, 10.0, 12.0, 13.0, 16.0, 20.0, 26.0]];

/// The parts of the `font` shorthand (CSS Fonts §4.7) that are used.
struct Font {
    size: String,
    line_height: String,
    weight: String,
    family: String,
}

/// `font: [style variant weight stretch] size[/line-height] family`. `None`
/// if it is not valid, which leaves every font property as it was.
fn font_shorthand(value: &str) -> Option<Font> {
    let lower = value.trim().to_ascii_lowercase();
    let font = |size: &str, weight: &str, family: &str| Font {
        size: size.to_owned(),
        line_height: "normal".to_owned(),
        weight: weight.to_owned(),
        family: family.to_owned(),
    };
    match lower.as_str() {
        "inherit" | "unset" => {
            return Some(Font {
                line_height: "inherit".into(),
                ..font("inherit", "inherit", "inherit")
            });
        }
        "initial" => return Some(font("medium", "normal", "serif")),
        // The fonts of the system: what they are depends on the platform.
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar" => {
            return Some(font("medium", "normal", "sans-serif"));
        }
        _ => {}
    }
    // `size / line-height` may be written with spaces around the slash.
    let joined = lower.replace(" /", "/").replace("/ ", "/");
    let parts = tokens(&joined);
    let mut weight = "normal";
    for (index, part) in parts.iter().enumerate() {
        let (size, line_height) = part.split_once('/').unwrap_or((part, "normal"));
        const SIZES: [&str; 9] = [
            "xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "smaller",
            "larger",
        ];
        // A number without a unit before the size is a weight.
        let is_size = SIZES.contains(&size)
            || (size.parse::<f32>().is_err() && length(size, 16.0).is_some())
            || size == "0";
        if is_size {
            let family = parts[index + 1..].join(" ");
            return (!family.is_empty()).then(|| Font {
                size: size.to_owned(),
                line_height: line_height.to_owned(),
                weight: weight.to_owned(),
                family,
            });
        }
        match *part {
            "bold" | "bolder" | "lighter" => weight = part,
            _ if part.parse::<f32>().is_ok() => weight = part,
            "normal" | "italic" | "oblique" | "small-caps" => {}
            _ if part.ends_with("condensed") || part.ends_with("expanded") => {}
            // An angle after `oblique`.
            _ if part.ends_with("deg") => {}
            _ => return None,
        }
    }
    None
}

/// The value of `counter-reset` or `counter-increment`: names, each with an
/// optional number.
fn counter_list(value: &str, default: i64) -> Vec<(String, i64)> {
    let mut list: Vec<(String, i64)> = Vec::new();
    for word in value.split_ascii_whitespace() {
        match (word.parse::<i64>(), list.last_mut()) {
            (Ok(number), Some(last)) => last.1 = number,
            (Ok(_), None) => return Vec::new(),
            (Err(_), _) if word.eq_ignore_ascii_case("none") => return Vec::new(),
            (Err(_), _) => list.push((word.to_owned(), default)),
        }
    }
    list
}

/// The value of `content` (CSS Content §2). `None` when it is not valid, and
/// `Some(None)` when it is `none` or `normal`: no box is generated.
fn content(value: &str, element: &Element) -> Option<Option<Vec<Content>>> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("none") || value.eq_ignore_ascii_case("normal") {
        return Some(None);
    }
    let mut items: Vec<Content> = Vec::new();
    let text = |items: &mut Vec<Content>, text: &str| match items.last_mut() {
        Some(Content::Piece(Piece::Text(last))) => last.push_str(text),
        _ => items.push(Content::Piece(Piece::Text(text.to_owned()))),
    };
    let chars: Vec<char> = value.chars().collect();
    let mut position = 0;
    while position < chars.len() {
        let c = chars[position];
        if c.is_whitespace() {
            position += 1;
        } else if c == '"' || c == '\'' {
            let (string, end) = css_string(&chars, position)?;
            text(&mut items, &string);
            position = end;
        } else if c == '/' {
            // CSS Content §2.3: what follows is the text alternative, which
            // is what the accessibility tree and the name get instead.
            let rest: String = chars[position + 1..].iter().collect();
            let rest = rest.trim();
            let (alternative, end) = css_string(&rest.chars().collect::<Vec<char>>(), 0)?;
            if end != rest.chars().count() {
                return None;
            }
            items.clear();
            text(&mut items, &alternative);
            break;
        } else {
            let start = position;
            while position < chars.len()
                && !chars[position].is_whitespace()
                && chars[position] != '('
            {
                position += 1;
            }
            let word: String =
                chars[start..position].iter().collect::<String>().to_ascii_lowercase();
            let mut argument = String::new();
            if chars.get(position) == Some(&'(') {
                let mut depth = 0;
                loop {
                    match chars.get(position)? {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    position += 1;
                    if depth == 0 {
                        break;
                    }
                    argument.push(chars[position - 1]);
                }
                argument.remove(0);
            }
            let argument = argument.trim();
            match word.as_str() {
                "open-quote" | "close-quote" | "no-open-quote" | "no-close-quote" => {
                    let (open, silent) = (word.contains("open"), word.starts_with("no-"));
                    items.push(Content::Quote { open, silent });
                }
                "attr" => text(&mut items, element.attribute(argument).unwrap_or("")),
                "counter" | "counters" => {
                    let mut parts = css::split_top_level(argument, ',').into_iter().map(str::trim);
                    let name = parts.next().unwrap_or("").to_owned();
                    let separator = match word.as_str() {
                        "counters" => {
                            let quoted: Vec<char> = parts.next()?.chars().collect();
                            Some(css_string(&quoted, 0)?.0)
                        }
                        _ => None,
                    };
                    let style = parts.next().unwrap_or("decimal").to_ascii_lowercase();
                    items.push(Content::Counter { name, style, separator });
                }
                "url" | "image-set" | "linear-gradient" | "radial-gradient" | "conic-gradient" => {
                    items.push(Content::Piece(Piece::Image));
                }
                _ => return None,
            }
        }
    }
    items.retain(|item| !matches!(item, Content::Piece(Piece::Text(text)) if text.is_empty()));
    Some(Some(items))
}

/// CSS Syntax §4.3.5 Consume a string token that starts at `start`: the
/// string, and the position after its closing quote.
fn css_string(chars: &[char], start: usize) -> Option<(String, usize)> {
    let quote = *chars.get(start).filter(|c| matches!(c, '"' | '\''))?;
    let mut string = String::new();
    let mut position = start + 1;
    loop {
        let c = *chars.get(position)?;
        position += 1;
        if c == quote {
            return Some((string, position));
        }
        if c != '\\' {
            string.push(c);
            continue;
        }
        // CSS Syntax §4.3.7 Consume an escaped code point.
        let hex_start = position;
        while position - hex_start < 6 && chars.get(position).is_some_and(char::is_ascii_hexdigit) {
            position += 1;
        }
        if position > hex_start {
            let hex: String = chars[hex_start..position].iter().collect();
            let code = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
            string.push(code.unwrap_or('\u{FFFD}'));
            if chars.get(position).is_some_and(|c| c.is_whitespace()) {
                position += 1;
            }
        } else {
            match *chars.get(position)? {
                '\n' => {}
                c => string.push(c),
            }
            position += 1;
        }
    }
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
fn apply(style: &mut Style, name: &str, value: &str, inherited: &Style) {
    let lower;
    let value = if value.bytes().any(|b| b.is_ascii_uppercase()) {
        lower = value.to_ascii_lowercase();
        lower.as_str()
    } else {
        value
    };
    match name {
        "display" => {
            style.inner = match value {
                "flex" | "inline-flex" => Inner::Flex,
                "grid" | "inline-grid" => Inner::Grid,
                "table" | "inline-table" => Inner::Table,
                "table-row-group" | "table-header-group" | "table-footer-group" => {
                    Inner::TableRowGroup
                }
                "table-row" => Inner::TableRow,
                "table-cell" => Inner::TableCell,
                "table-caption" => Inner::TableCaption,
                "inherit" => inherited.inner,
                _ => Inner::Flow,
            };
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
        "cursor" => {
            // The keyword comes last, after the images to try first.
            style.cursor_pointer = match value.rsplit(',').next().unwrap_or("").trim() {
                "inherit" | "unset" => inherited.cursor_pointer,
                keyword => keyword == "pointer",
            };
        }
        "pointer-events" => {
            style.pointer_events = match value {
                "none" => false,
                "inherit" | "unset" => inherited.pointer_events,
                _ => true,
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
            style.pre_line = match value {
                "pre-line" => true,
                "inherit" | "unset" => inherited.pre_line,
                _ => false,
            };
        }
        "text-transform" => {
            style.text_transform = match value {
                "none" | "initial" => TextTransform::None,
                "uppercase" => TextTransform::Uppercase,
                "lowercase" => TextTransform::Lowercase,
                "capitalize" => TextTransform::Capitalize,
                "inherit" | "unset" => inherited.text_transform,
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
            const KEYWORDS: [&str; 7] =
                ["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large"];
            let keyword = if value == "initial" { "medium" } else { value };
            // What is relative to the parent's size is as absolute as that is.
            let relative = match inherited.size_origin {
                SizeOrigin::Absolute => SizeOrigin::Absolute,
                _ => SizeOrigin::Relative,
            };
            let ems = value.ends_with("em") && !value.ends_with("rem");
            (style.font_size, style.size_origin) = match value {
                _ if KEYWORDS.contains(&keyword) => {
                    let index = KEYWORDS.iter().position(|known| *known == keyword).unwrap_or(3);
                    // The size itself is settled in `cascade`, with the family.
                    (KEYWORD_SIZES[0][index], SizeOrigin::Keyword(index as u8))
                }
                "smaller" => (parent / 1.2, relative),
                "larger" => (parent * 1.2, relative),
                "inherit" | "unset" => (parent, inherited.size_origin),
                _ => match length(value, parent) {
                    Some(Size::Px(px)) if px >= 0.0 => (
                        px,
                        if ems || value.ends_with("ex") { relative } else { SizeOrigin::Absolute },
                    ),
                    Some(Size::Fraction(fraction)) => (parent * fraction, relative),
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
            style.fixed_default = match value {
                "inherit" | "unset" => inherited.fixed_default,
                _ => value == "monospace",
            };
            style.serif = !style.monospace && !sans.iter().any(|family| value.contains(family));
        }
        "line-height" => {
            style.line_factor = match value {
                "inherit" | "unset" => inherited.line_factor,
                _ => value.parse::<f32>().ok().filter(|factor| *factor >= 0.0),
            };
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
        "width" | "height" | "max-width" | "min-width" | "min-height" | "max-height"
        | "flex-basis" => {
            let size = match value {
                "auto" | "none" | "initial" | "unset" | "max-content" | "min-content"
                | "fit-content" => Size::Auto,
                _ => match length(value, style.font_size) {
                    Some(size) => size,
                    None => return,
                },
            };
            match name {
                "width" => style.width = size,
                "height" => style.height = size,
                "min-width" => style.min_width = size,
                "min-height" => style.min_height = size,
                "max-height" => style.max_height = size,
                "flex-basis" => style.flex_basis = size,
                _ => style.max_width = size,
            }
        }
        "box-sizing" => style.border_box = value == "border-box",
        "z-index" => match value.parse::<i32>() {
            Ok(z) => style.z_index = Some(z),
            Err(_) if value == "auto" || value == "initial" => style.z_index = None,
            Err(_) => {}
        },
        "opacity" => {
            let number = match value.strip_suffix('%') {
                Some(percent) => percent.parse::<f32>().map(|percent| percent / 100.0),
                None => value.parse::<f32>(),
            };
            if let Ok(number) = number {
                style.opacity = number.clamp(0.0, 1.0);
            }
        }
        "border-radius" => {
            // CSS Backgrounds §5.1. The vertical radii after "/" are not kept apart.
            let horizontal = value.split('/').next().unwrap_or("");
            let radii: Option<Vec<Size>> =
                tokens(horizontal).into_iter().map(|t| length(t, style.font_size)).collect();
            match radii.as_deref() {
                Some([all]) => style.radius = [*all; 4],
                Some([a, b]) => style.radius = [*a, *b, *a, *b],
                Some([a, b, c]) => style.radius = [*a, *b, *c, *b],
                Some([a, b, c, d]) => style.radius = [*a, *b, *c, *d],
                _ => {}
            }
        }
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            let corner = match name {
                "border-top-left-radius" => 0,
                "border-top-right-radius" => 1,
                "border-bottom-right-radius" => 2,
                _ => 3,
            };
            let first = tokens(value).into_iter().next().unwrap_or("");
            if let Some(radius) = length(first, style.font_size) {
                style.radius[corner] = radius;
            }
        }
        "box-shadow" => style.shadow = shadow(value, style),
        "grid-column" => style.grid_area[0] = grid_line(value),
        "grid-row" => style.grid_area[1] = grid_line(value),
        "grid-column-start" | "grid-row-start" | "grid-column-end" | "grid-row-end" => {
            let axis = usize::from(name.starts_with("grid-row"));
            let parsed = grid_line(value);
            let line = &mut style.grid_area[axis];
            if name.ends_with("start") {
                (line.start, line.span) = (parsed.start, parsed.span.max(line.span));
            } else {
                // A lone value parses as a start line.
                (line.end, line.span) = (parsed.start, parsed.span.max(line.span));
            }
        }
        "text-decoration" | "text-decoration-line" => {
            let mut lines = (false, false);
            let mut known = false;
            for token in tokens(value) {
                match token {
                    "underline" => (lines.0, known) = (true, true),
                    "line-through" => (lines.1, known) = (true, true),
                    "none" | "initial" => known = true,
                    _ => {}
                }
            }
            if known {
                (style.underline, style.line_through) = lines;
            }
        }
        "text-decoration-thickness" => {
            style.decoration_thickness = match length(value, style.font_size) {
                Some(Size::Px(px)) => Some(px),
                _ => None,
            };
        }
        "vertical-align" => {
            style.vertical_align = match value {
                "baseline" | "initial" | "sub" | "super" => VerticalAlign::Baseline,
                "top" => VerticalAlign::Top,
                "text-top" => VerticalAlign::TextTop,
                "middle" => VerticalAlign::Middle,
                "bottom" => VerticalAlign::Bottom,
                "text-bottom" => VerticalAlign::TextBottom,
                _ => match length(value, style.font_size) {
                    Some(Size::Px(px)) => VerticalAlign::Length(px),
                    _ => return,
                },
            };
        }
        "position" => {
            style.position = match value {
                "relative" | "sticky" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                _ => Position::Static,
            };
        }
        "top" | "right" | "bottom" | "left" => {
            if let (Some(side), Some(size)) =
                (side_index(name), edge_length(value, style.font_size))
            {
                style.inset[side] = size;
            }
        }
        "float" => {
            style.float = match value {
                "left" | "inline-start" => Float::Left,
                "right" | "inline-end" => Float::Right,
                _ => Float::None,
            };
        }
        "clear" => style.clear = value != "none",
        "overflow" | "overflow-x" | "overflow-y" => {
            style.clips = !value.starts_with("visible");
            style.hides = value.starts_with("hidden") || value.starts_with("clip");
        }
        "flex-direction" => style.flex_column = value.starts_with("column"),
        "flex-wrap" => style.flex_wrap = value.starts_with("wrap"),
        "flex-flow" => {
            style.flex_column = value.contains("column");
            style.flex_wrap = value.split_ascii_whitespace().any(|token| token.starts_with("wrap"));
        }
        "place-items" | "place-self" => {
            let parts = tokens(value);
            let (Some(block), Some(inline)) =
                (parts.first().and_then(|v| alignment(v)), parts.last().and_then(|v| alignment(v)))
            else {
                return;
            };
            if name == "place-items" {
                (style.align_items, style.justify_items) = (block, inline);
            } else {
                (style.align_self, style.justify_self) = (Some(block), Some(inline));
            }
        }
        "justify-items" | "justify-self" => {
            // `legacy` keeps what is inherited, which is nothing here.
            let Some(align) = alignment(value) else { return };
            match name {
                "justify-items" => style.justify_items = align,
                // `auto` is the container's `justify-items`.
                _ => style.justify_self = (value != "auto").then_some(align),
            }
        }
        "justify-content" | "align-items" | "align-self" => {
            let Some(align) = alignment(value) else { return };
            match name {
                // The initial value of justify-content behaves as flex-start.
                "justify-content" => {
                    style.justify_content =
                        if align == Align::Stretch { Align::Start } else { align }
                }
                "align-items" => style.align_items = align,
                _ => style.align_self = Some(align),
            }
        }
        "gap" | "row-gap" | "column-gap" => {
            let Some(sizes) = tokens(value)
                .iter()
                .map(|token| match length(token, style.font_size) {
                    Some(Size::Px(px)) => Some(px),
                    _ => None,
                })
                .collect::<Option<Vec<f32>>>()
            else {
                return;
            };
            match (name, sizes.as_slice()) {
                ("gap", [both]) => style.gap = [*both, *both],
                ("gap", [row, column]) => style.gap = [*row, *column],
                ("row-gap", [row]) => style.gap[0] = *row,
                ("column-gap", [column]) => style.gap[1] = *column,
                _ => {}
            }
        }
        "flex-grow" | "flex-shrink" => {
            let Ok(factor) = value.parse::<f32>() else { return };
            if name == "flex-grow" { style.flex_grow = factor } else { style.flex_shrink = factor }
        }
        // CSS Flexbox §7.1: the flex shorthand.
        "flex" => {
            let (grow, shrink, basis) = match tokens(value)[..] {
                ["none"] => (0.0, 0.0, Size::Auto),
                ["auto"] => (1.0, 1.0, Size::Auto),
                ["initial"] => (0.0, 1.0, Size::Auto),
                [grow] => match grow.parse() {
                    Ok(grow) => (grow, 1.0, Size::Px(0.0)),
                    Err(_) => match length(grow, style.font_size) {
                        Some(basis) => (1.0, 1.0, basis),
                        None => return,
                    },
                },
                [grow, second] => {
                    match (grow.parse(), second.parse(), length(second, style.font_size)) {
                        (Ok(grow), Ok(shrink), _) => (grow, shrink, Size::Px(0.0)),
                        (Ok(grow), _, Some(basis)) => (grow, 1.0, basis),
                        _ => return,
                    }
                }
                [grow, shrink, basis] => {
                    let basis = if basis == "auto" {
                        Some(Size::Auto)
                    } else {
                        length(basis, style.font_size)
                    };
                    match (grow.parse(), shrink.parse(), basis) {
                        (Ok(grow), Ok(shrink), Some(basis)) => (grow, shrink, basis),
                        _ => return,
                    }
                }
                _ => return,
            };
            style.flex_grow = grow;
            style.flex_shrink = shrink;
            style.flex_basis = basis;
        }
        "border-collapse" => style.border_collapse = value == "collapse",
        "border-spacing" => {
            if let Some(Size::Px(px)) =
                tokens(value).first().and_then(|token| length(token, style.font_size))
            {
                style.border_spacing = px;
            }
        }
        // `inset` (CSS Positioning §3.2) takes its sides like `margin`.
        "margin" | "padding" | "inset" => {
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
            match name {
                "margin" => style.margin = sides,
                "padding" => style.padding = sides,
                _ => style.inset = sides,
            }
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
        // CSS Lists §3.4: the shorthand sets all three longhands, so a type
        // that is left out goes back to its initial value. Only the type is
        // kept; a position or an image is checked and dropped.
        "list-style" => {
            let mut kind = None;
            let valid =
                value.split_ascii_whitespace().all(|part| match list_style(part, inherited) {
                    Some(found) => {
                        // A second `none` is the image.
                        kind.get_or_insert(found);
                        true
                    }
                    None => matches!(part, "inside" | "outside") || part.starts_with("url("),
                });
            if valid {
                style.list_style = kind.unwrap_or(ListStyle::Disc);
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

/// The values of the alignment properties (CSS Align §4-6), as far as they
/// are told apart.
fn alignment(value: &str) -> Option<Align> {
    Some(match value {
        "stretch" | "normal" | "auto" => Align::Stretch,
        "flex-start" | "start" | "self-start" | "left" | "baseline" => Align::Start,
        "center" => Align::Center,
        "flex-end" | "end" | "self-end" | "right" => Align::End,
        "space-between" => Align::SpaceBetween,
        "space-around" => Align::SpaceAround,
        "space-evenly" => Align::SpaceEvenly,
        _ => return None,
    })
}

/// `grid-template-areas` (CSS Grid §7.3): each named area with the lines
/// around it, counted from 0: row, column, end row, end column.
fn grid_areas(value: &str) -> Vec<(String, [usize; 4])> {
    let chars: Vec<char> = value.trim().chars().collect();
    let mut areas: Vec<(String, [usize; 4])> = Vec::new();
    let (mut position, mut row) = (0, 0);
    while position < chars.len() {
        if chars[position].is_whitespace() {
            position += 1;
            continue;
        }
        let Some((cells, end)) = css_string(&chars, position) else { return Vec::new() };
        for (column, name) in cells.split_ascii_whitespace().enumerate() {
            if name.starts_with('.') {
                continue;
            }
            match areas.iter_mut().find(|(known, _)| known == name) {
                Some((_, area)) => {
                    area[1] = area[1].min(column);
                    (area[2], area[3]) = (row + 1, area[3].max(column + 1));
                }
                None => areas.push((name.to_owned(), [row, column, row + 1, column + 1])),
            }
        }
        (position, row) = (end, row + 1);
    }
    areas
}

/// Where an item of `grid` goes (CSS Grid §8.3): `grid-area`, `grid-column`,
/// `grid-row` and their longhands, with names looked up in the container.
fn grid_placement(matched: &[Matched], grid: &Grid) -> [GridLine; 2] {
    // Column start and end, row start and end.
    let mut declared: [&str; 4] = ["auto"; 4];
    for (_, declaration) in matched {
        let slots: &[usize] = match declaration.name.as_str() {
            "grid-area" => &[2, 0, 3, 1],
            "grid-column" => &[0, 1],
            "grid-row" => &[2, 3],
            "grid-column-start" => &[0],
            "grid-column-end" => &[1],
            "grid-row-start" => &[2],
            "grid-row-end" => &[3],
            _ => continue,
        };
        let given: Vec<&str> = declaration.value.split('/').map(str::trim).collect();
        let is_name = |value: &str| {
            value != "auto"
                && !value.starts_with("span")
                && value.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
        };
        for (index, slot) in slots.iter().enumerate() {
            declared[*slot] = match given.get(index) {
                Some(value) => value,
                // §8.4: what is left out repeats a name before it. In
                // grid-area, the column start repeats the row start, and
                // each end its start.
                None => {
                    let from = match (slots.len(), index) {
                        (4, 3) => given.get(1).or(given.first()),
                        _ => given.first(),
                    };
                    from.copied().filter(|value| is_name(value)).unwrap_or("auto")
                }
            };
        }
    }
    let line = |axis: usize| {
        let mut line = GridLine::AUTO;
        for (end, value) in [(false, declared[axis * 2]), (true, declared[axis * 2 + 1])] {
            let value = value.trim();
            if let Some(span) = value.strip_prefix("span") {
                line.span = span.trim().parse().unwrap_or(1).max(1);
                continue;
            }
            let number = match value.parse::<i32>() {
                Ok(number) => Some(number).filter(|number| *number != 0),
                Err(_) if value == "auto" => None,
                Err(_) => grid.line(axis, value, end),
            };
            if end {
                line.end = number;
            } else {
                line.start = number;
            }
        }
        line
    };
    [line(0), line(1)]
}

/// CSS Grid §7.2: a track list, whether it repeats to fill the container,
/// and the names of its lines, counted from 0.
fn tracks(value: &str, font_size: f32) -> (Vec<Track>, bool, Vec<(String, usize)>) {
    fn track(token: &str, font_size: f32) -> Track {
        let token = token.to_ascii_lowercase();
        let token = token.as_str();
        let sized = |token: &str| match length(token, font_size) {
            Some(Size::Px(px)) => Some(Track::Px(px)),
            Some(Size::Fraction(fraction)) => Some(Track::Fraction(fraction)),
            _ if token == "min-content" => Some(Track::MinContent),
            _ if token == "max-content" => Some(Track::MaxContent),
            _ => None,
        };
        if let Some(limit) =
            token.strip_prefix("fit-content(").and_then(|rest| rest.strip_suffix(')'))
        {
            return match length(limit.trim(), font_size) {
                Some(Size::Px(px)) => Track::FitContent(px),
                _ => Track::MaxContent,
            };
        }
        let fr = |token: &str| token.strip_suffix("fr").and_then(|n| n.parse::<f32>().ok());
        if let Some(inner) = token.strip_prefix("minmax(").and_then(|rest| rest.strip_suffix(')')) {
            let (min, max) = inner.split_once(',').unwrap_or((inner, "auto"));
            let min = match sized(min.trim()) {
                Some(Track::Px(px)) => px,
                _ => 0.0,
            };
            return match fr(max.trim()) {
                Some(share) => Track::Fr(share, min),
                None => sized(max.trim()).unwrap_or(Track::Auto),
            };
        }
        fr(token).map(|share| Track::Fr(share, 0.0)).or_else(|| sized(token)).unwrap_or(Track::Auto)
    }
    let mut list = Vec::new();
    let mut names = Vec::new();
    let mut auto_repeat = false;
    let mut naming = false;
    for token in tokens(value) {
        // `[first second]` names the line before the next track.
        if naming || token.starts_with('[') {
            naming = !token.ends_with(']');
            let name = token.trim_start_matches('[').trim_end_matches(']');
            if !name.is_empty() {
                names.push((name.to_owned(), list.len()));
            }
            continue;
        }
        if token == "none" {
            continue;
        }
        match token.strip_prefix("repeat(").and_then(|rest| rest.strip_suffix(')')) {
            Some(inner) => {
                let (count, repeated) = inner.split_once(',').unwrap_or((inner, ""));
                let repeated: Vec<Track> =
                    tokens(repeated).into_iter().map(|token| track(token, font_size)).collect();
                match count.trim().parse::<usize>() {
                    Ok(count) => (0..count.min(1000)).for_each(|_| list.extend(&repeated)),
                    Err(_) => {
                        auto_repeat = true;
                        list.extend(&repeated);
                    }
                }
            }
            None => list.push(track(token, font_size)),
        }
    }
    (list, auto_repeat, names)
}

/// CSS Grid §8.3: `grid-column` / `grid-row`, as `start / end`.
fn grid_line(value: &str) -> GridLine {
    let mut line = GridLine::AUTO;
    for (index, part) in value.split('/').map(str::trim).enumerate() {
        let number = part.parse::<i32>().ok().filter(|number| *number != 0);
        match (part.strip_prefix("span").map(str::trim), index) {
            (Some(span), _) => line.span = span.parse().unwrap_or(1).max(1),
            (None, 0) => line.start = number,
            (None, _) => line.end = number,
        }
    }
    line
}

/// CSS Backgrounds §6.1 `box-shadow`: the first shadow, unless it is inset.
fn shadow(value: &str, style: &Style) -> Option<Shadow> {
    let first = css::split_top_level(value, ',').into_iter().next()?;
    let mut lengths = Vec::new();
    let mut shadow_color = style.color;
    for token in tokens(first) {
        match (length(token, style.font_size), color(token, style.color)) {
            _ if token == "inset" || token == "none" => return None,
            (Some(Size::Px(px)), _) => lengths.push(px),
            (_, Some(found)) => shadow_color = found,
            _ => return None,
        }
    }
    let at = |index: usize| lengths.get(index).copied().unwrap_or(0.0);
    (lengths.len() >= 2).then(|| Shadow {
        x: at(0),
        y: at(1),
        blur: at(2).max(0.0),
        spread: at(3),
        color: shadow_color,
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
    // `border-width` with a value for each side (CSS Backgrounds §4.3).
    if name == "border-width" {
        let widths: Option<Vec<f32>> = tokens(value)
            .into_iter()
            .map(|token| match (token, length(token, style.font_size)) {
                ("thin", _) => Some(1.0),
                ("medium", _) => Some(3.0),
                ("thick", _) => Some(5.0),
                (_, Some(Size::Px(px))) => Some(px),
                _ => None,
            })
            .collect();
        let sides: [usize; 4] = match widths.as_deref().map(<[f32]>::len) {
            Some(1) => [0, 0, 0, 0],
            Some(2) => [0, 1, 0, 1],
            Some(3) => [0, 1, 2, 1],
            Some(4) => [0, 1, 2, 3],
            _ => return,
        };
        let widths = widths.unwrap_or_default();
        for (side, index) in sides.into_iter().enumerate() {
            style.border[side] = widths[index];
        }
        return;
    }
    // `border-color` with a value for each side (CSS Backgrounds §4.1).
    if name == "border-color" {
        let colors: Option<Vec<Color>> =
            tokens(value).into_iter().map(|token| color(token, style.color)).collect();
        let sides: [usize; 4] = match colors.as_deref().map(<[Color]>::len) {
            Some(1) => [0, 0, 0, 0],
            Some(2) => [0, 1, 0, 1],
            Some(3) => [0, 1, 2, 1],
            Some(4) => [0, 1, 2, 3],
            _ => return,
        };
        let colors = colors.unwrap_or_default();
        for (side, index) in sides.into_iter().enumerate() {
            style.border_color[side] = Some(colors[index]);
        }
        return;
    }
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
    let mut ink = None;
    for token in tokens(value) {
        match token {
            "none" | "hidden" => none = true,
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
                width.get_or_insert(3.0);
                // The share of a line that its dashes, dots or two lines cover.
                ink = Some(match token {
                    "dashed" => 0.6,
                    "dotted" => 0.4,
                    "double" => 0.67,
                    _ => 1.0,
                });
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
                style.border_ink[side] = ink.unwrap_or(1.0);
            }
            Some("style") if !none => style.border_ink[side] = ink.unwrap_or(1.0),
            Some("width") => style.border[side] = width.unwrap_or(style.border[side]),
            Some("color") => style.border_color[side] = line_color.or(style.border_color[side]),
            Some("style") if none => style.border[side] = 0.0,
            _ => {}
        }
    }
}

/// The resolved value of a property, as `getComputedStyle` gives it (CSSOM
/// §9): `None` for a property that is not computed here. `size`: the border
/// box of the element, if it has one.
pub(crate) fn resolved(style: &Style, property: &str, size: Option<(f32, f32)>) -> Option<String> {
    fn px(value: f32) -> String {
        let rounded = (value * 10000.0).round() / 10000.0;
        format!("{rounded}px")
    }
    fn rgb(color: Color) -> String {
        match color.a {
            255 => format!("rgb({}, {}, {})", color.r, color.g, color.b),
            alpha => {
                let alpha = (f32::from(alpha) / 255.0 * 1000.0).round() / 1000.0;
                format!("rgba({}, {}, {}, {alpha})", color.r, color.g, color.b)
            }
        }
    }
    let length = |size: Size| match size {
        Size::Auto => "auto".to_owned(),
        Size::Px(value) => px(value),
        Size::Fraction(fraction) => format!("{}%", fraction * 100.0),
    };
    let side = |name: &str| {
        ["top", "right", "bottom", "left"]
            .iter()
            .position(|side| name.split('-').any(|part| part == *side))
    };
    // The content box, which `width` and `height` are of unless box-sizing says otherwise.
    let extent = |total: f32, sides: [usize; 2]| {
        let edges: f32 =
            sides.iter().map(|side| style.padding[*side].resolve(0.0) + style.border[*side]).sum();
        px(if style.border_box { total } else { (total - edges).max(0.0) })
    };
    let boxed = size.filter(|_| style.display != Display::None && style.display != Display::Inline);
    Some(match property {
        "display" => match (style.display, style.inner) {
            (Display::None, _) => "none",
            (Display::Contents, _) => "contents",
            (Display::ListItem, _) => "list-item",
            (Display::InlineBlock, Inner::Flex) => "inline-flex",
            (Display::InlineBlock, Inner::Grid) => "inline-grid",
            (Display::InlineBlock, Inner::Table) => "inline-table",
            (Display::InlineBlock, _) => "inline-block",
            (_, Inner::Flex) => "flex",
            (_, Inner::Grid) => "grid",
            (_, Inner::Table) => "table",
            (_, Inner::TableRowGroup) => "table-row-group",
            (_, Inner::TableRow) => "table-row",
            (_, Inner::TableCell) => "table-cell",
            (_, Inner::TableCaption) => "table-caption",
            (Display::Inline, _) => "inline",
            _ => "block",
        }
        .to_owned(),
        "position" => match style.position {
            Position::Static => "static",
            Position::Relative => "relative",
            Position::Absolute => "absolute",
            Position::Fixed => "fixed",
        }
        .to_owned(),
        "visibility" => if style.visible { "visible" } else { "hidden" }.to_owned(),
        "opacity" => format!("{}", style.opacity),
        "color" => rgb(style.color),
        "background-color" => rgb(style.background),
        "font-size" => px(style.font_size),
        "font-weight" => if style.bold { "700" } else { "400" }.to_owned(),
        "text-transform" => match style.text_transform {
            TextTransform::None => "none",
            TextTransform::Uppercase => "uppercase",
            TextTransform::Lowercase => "lowercase",
            TextTransform::Capitalize => "capitalize",
        }
        .to_owned(),
        "text-align" => match style.text_align {
            TextAlign::Start => "start",
            TextAlign::Center => "center",
            TextAlign::End => "end",
        }
        .to_owned(),
        "float" => match style.float {
            Float::None => "none",
            Float::Left => "left",
            Float::Right => "right",
        }
        .to_owned(),
        "box-sizing" => if style.border_box { "border-box" } else { "content-box" }.to_owned(),
        "z-index" => style.z_index.map_or("auto".to_owned(), |z| z.to_string()),
        "line-height" => style.line_height.map_or("normal".to_owned(), px),
        "width" => boxed.map_or(length(style.width), |(width, _)| extent(width, [LEFT, RIGHT])),
        "height" => boxed.map_or(length(style.height), |(_, height)| extent(height, [TOP, BOTTOM])),
        "top" | "right" | "bottom" | "left" => length(style.inset[side(property)?]),
        name if name.starts_with("margin-") => length(style.margin[side(name)?]),
        name if name.starts_with("padding-") => length(style.padding[side(name)?]),
        name if name.starts_with("border-") && name.ends_with("-width") => {
            px(style.border[side(name)?])
        }
        name if name.starts_with("border-") && name.ends_with("-color") => {
            rgb(style.border_color[side(name)?].unwrap_or(style.color))
        }
        _ => return None,
    })
}

/// A color value on its own, as the value of a color input.
pub(crate) fn parse_color(value: &str) -> Option<Color> {
    color(&value.trim().to_ascii_lowercase(), Color::BLACK)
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

/// Diagnostics for the local BiDi benchmarks, compiled out of normal releases.
pub(crate) fn trace_mode() -> &'static str {
    static MODE: OnceLock<String> = OnceLock::new();
    if cfg!(any(debug_assertions, feature = "style-trace")) {
        MODE.get_or_init(|| std::env::var("KASUMI_STYLE_TRACE").unwrap_or_default())
    } else {
        ""
    }
}

pub(crate) fn trace() -> bool {
    !trace_mode().is_empty()
}

/// In a measuring build with `KASUMI_STYLE_CHECK`, compares styles that
/// [`AuthorStyles::update`] has brought up to date with those `whole`
/// computes for the whole document, says whether they are the same, and
/// goes on with the latter if not. The variable names a file to add the
/// verdicts to, or `stderr`.
///
/// False if they were not the same.
pub(crate) fn check(styles: &mut Styles, whole: impl FnOnce() -> Styles) -> bool {
    static WHERE: OnceLock<String> = OnceLock::new();
    if !cfg!(any(debug_assertions, feature = "style-trace")) {
        return true;
    }
    let target = WHERE.get_or_init(|| std::env::var("KASUMI_STYLE_CHECK").unwrap_or_default());
    if target.is_empty() {
        return true;
    }
    let whole = whole();
    let difference = styles.difference(&whole);
    let verdict = match &difference {
        Some(difference) => format!("style check differs: {difference}\n"),
        None => "style check same\n".to_owned(),
    };
    if difference.is_some() {
        *styles = whole;
    }
    report(target, &verdict);
    difference.is_none()
}

/// Adds a verdict of a check to the file the variable of the check names,
/// or writes it to standard error for `stderr`.
pub(crate) fn report(target: &str, verdict: &str) {
    if target == "stderr" {
        eprint!("{verdict}");
    } else if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(target)
    {
        use std::io::Write;
        let _ = file.write_all(verdict.as_bytes());
    }
}

#[cfg(any(debug_assertions, feature = "style-trace"))]
impl Drop for AuthorStyles {
    fn drop(&mut self) {
        if trace() && self.count > 0 {
            eprintln!("style drop {}", self.count);
        }
    }
}
