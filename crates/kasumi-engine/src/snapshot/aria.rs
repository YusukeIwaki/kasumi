//! What an element is to assistive technology, as Playwright works it out
//! for its snapshots: the role, the states, and whether it is there at all.
//!
//! The rules are those of Playwright's `roleUtils` and `domUtils`: what it
//! takes of a page in Chromium is what the snapshot is compared with.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::layout;
use crate::style::{Display, Float, Inner, Position, Style, Styles};

pub(super) struct Page<'a> {
    pub document: &'a Document,
    pub styles: &'a Styles,
    roles: RefCell<HashMap<usize, Option<&'static str>>>,
    hidden: RefCell<HashMap<usize, bool>>,
    /// The box the layout keeps for a node, by [`NodeId::index`]: left, top,
    /// right, bottom.
    own: Vec<Option<[f32; 4]>>,
    /// The area that a node and what is in it cover.
    covered: Vec<Option<[f32; 4]>>,
    /// The `label` elements of the document, in tree order.
    pub labels: Vec<NodeId>,
    /// First element in tree order for each id. Only the target is shared:
    /// its name depends on the path and the nodes visited along it.
    pub ids: HashMap<&'a str, NodeId>,
}

/// The roles of ARIA that an author can give, in the order Playwright lists them.
const ROLES: &[&str] = &[
    "alert",
    "alertdialog",
    "application",
    "article",
    "banner",
    "blockquote",
    "button",
    "caption",
    "cell",
    "checkbox",
    "code",
    "columnheader",
    "combobox",
    "complementary",
    "contentinfo",
    "definition",
    "deletion",
    "dialog",
    "directory",
    "document",
    "emphasis",
    "feed",
    "figure",
    "form",
    "generic",
    "grid",
    "gridcell",
    "group",
    "heading",
    "img",
    "insertion",
    "link",
    "list",
    "listbox",
    "listitem",
    "log",
    "main",
    "mark",
    "marquee",
    "math",
    "meter",
    "menu",
    "menubar",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "navigation",
    "none",
    "note",
    "option",
    "paragraph",
    "presentation",
    "progressbar",
    "radio",
    "radiogroup",
    "region",
    "row",
    "rowgroup",
    "rowheader",
    "scrollbar",
    "search",
    "searchbox",
    "separator",
    "slider",
    "spinbutton",
    "status",
    "strong",
    "subscript",
    "superscript",
    "switch",
    "tab",
    "table",
    "tablist",
    "tabpanel",
    "term",
    "textbox",
    "time",
    "timer",
    "toolbar",
    "tooltip",
    "tree",
    "treegrid",
    "treeitem",
];

/// The global ARIA attributes, each with the roles it is prohibited on.
const GLOBAL_ATTRIBUTES: &[(&str, &[&str])] = &[
    ("aria-atomic", &[]),
    ("aria-busy", &[]),
    ("aria-controls", &[]),
    ("aria-current", &[]),
    ("aria-describedby", &[]),
    ("aria-details", &[]),
    ("aria-dropeffect", &[]),
    ("aria-flowto", &[]),
    ("aria-grabbed", &[]),
    ("aria-hidden", &[]),
    ("aria-keyshortcuts", &[]),
    ("aria-label", NAME_PROHIBITED),
    ("aria-labelledby", NAME_PROHIBITED),
    ("aria-live", &[]),
    ("aria-owns", &[]),
    ("aria-relevant", &[]),
    ("aria-roledescription", &["generic"]),
];

const NAME_PROHIBITED: &[&str] = &[
    "caption",
    "code",
    "deletion",
    "emphasis",
    "generic",
    "insertion",
    "paragraph",
    "presentation",
    "strong",
    "subscript",
    "superscript",
];

const INPUT_TYPES: &[&str] = &[
    "hidden",
    "text",
    "search",
    "tel",
    "url",
    "email",
    "password",
    "date",
    "month",
    "week",
    "time",
    "datetime-local",
    "number",
    "range",
    "color",
    "checkbox",
    "radio",
    "file",
    "submit",
    "image",
    "reset",
    "button",
];

/// White space as a regular expression of JavaScript has it (`\s`).
pub(super) fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// Whether `Number(text)` of JavaScript is a number.
pub(super) fn is_number(text: &str) -> bool {
    let text = text.trim_matches(is_space);
    if text.is_empty() {
        return true;
    }
    let digits =
        |text: &str, radix: u32| !text.is_empty() && text.chars().all(|c| c.is_digit(radix));
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0b", 2), ("0B", 2), ("0o", 8), ("0O", 8)] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return digits(rest, radix);
        }
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned == "Infinity" {
        return true;
    }
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let decimal = |text: &str| text.chars().all(|c| c.is_ascii_digit());
    decimal(whole)
        && decimal(fraction)
        && !(whole.is_empty() && fraction.is_empty())
        && exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e), 10))
}

/// The `type` of an input as its property reads: a known one, else `text`.
pub(super) fn input_type(element: &Element) -> &'static str {
    let given = element.attribute("type").unwrap_or("").to_ascii_lowercase();
    INPUT_TYPES.iter().find(|known| **known == given).copied().unwrap_or("text")
}

impl<'a> Page<'a> {
    pub fn new(document: &'a Document, styles: &'a Styles, rects: &'a [layout::Rect]) -> Self {
        // One pass over the layout, so that asking for a box is a lookup.
        let mut own = vec![None; document.len()];
        let mut covered = vec![None; document.len()];
        for rect in rects {
            let Some(node) = rect.area else { continue };
            let edges = [rect.x, rect.y, rect.x + rect.width, rect.y + rect.height];
            own[node.index()].get_or_insert(edges);
            if rect.width <= 0.0 {
                continue;
            }
            let mut ancestor = Some(node);
            while let Some(current) = ancestor {
                let area = covered[current.index()].get_or_insert(edges);
                *area = [
                    area[0].min(edges[0]),
                    area[1].min(edges[1]),
                    area[2].max(edges[2]),
                    area[3].max(edges[3]),
                ];
                // What is taken out of the flow does not make its parent larger.
                let out_of_flow = styles.get(current).is_some_and(|style| {
                    matches!(style.position, Position::Absolute | Position::Fixed)
                });
                ancestor = document.node(current).parent.filter(|_| !out_of_flow);
            }
        }
        let mut labels = Vec::new();
        let mut ids = HashMap::new();
        for node in document.elements() {
            if document.is_element(node, "label") {
                labels.push(node);
            }
            if let Some(id) = document.element(node).and_then(|element| element.attribute("id")) {
                ids.entry(id).or_insert(node);
            }
        }
        Page {
            document,
            styles,
            roles: RefCell::default(),
            hidden: RefCell::default(),
            own,
            covered,
            labels,
            ids,
        }
    }

    pub fn element(&self, id: NodeId) -> Option<&'a Element> {
        self.document.element(id)
    }

    /// The local name of an element. Playwright goes by the name alone,
    /// whatever the namespace.
    pub fn tag(&self, id: NodeId) -> &'a str {
        self.element(id).map_or("", |element| element.name.as_str())
    }

    pub fn attribute(&self, id: NodeId, name: &str) -> Option<&'a str> {
        self.element(id).and_then(|element| element.attribute(name))
    }

    pub fn style(&self, id: NodeId) -> Option<&'a Style> {
        self.styles.get(id)
    }

    fn display(&self, id: NodeId) -> Display {
        // What SVG never renders: it describes the graphic or is kept for reference.
        let unrendered = self.element(id).is_some_and(|element| {
            element.namespace == Namespace::Svg
                && matches!(
                    element.name.as_str(),
                    "title"
                        | "desc"
                        | "metadata"
                        | "defs"
                        | "symbol"
                        | "clipPath"
                        | "mask"
                        | "marker"
                        | "pattern"
                        | "filter"
                        | "linearGradient"
                        | "radialGradient"
                )
        });
        if unrendered {
            return Display::None;
        }
        self.style(id).map_or(Display::None, |style| style.display)
    }

    /// Whether the computed value of `display` is `inline`.
    pub fn is_inline(&self, id: NodeId) -> bool {
        let Some(style) = self.style(id) else { return true };
        // The boxes of a formula are of kinds of their own (`display: math`).
        if self.element(id).is_some_and(|element| element.namespace == Namespace::MathMl) {
            return false;
        }
        if style.display != Display::Inline
            || style.float != Float::None
            || matches!(style.position, Position::Absolute | Position::Fixed)
        {
            return false;
        }
        // The children of a flex or grid container are blockified (CSS Display §2.7).
        let mut parent = self.document.parent_element(id);
        while let Some(node) = parent.filter(|node| self.display(*node) == Display::Contents) {
            parent = self.document.parent_element(node);
        }
        !parent
            .and_then(|parent| self.style(parent))
            .is_some_and(|style| matches!(style.inner, Inner::Flex | Inner::Grid))
    }

    /// The inclusive ancestors of an element that are elements, nearest first.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), |node| self.document.parent_element(*node))
    }

    /// `closest` for a list of tags.
    pub fn closest(&self, id: NodeId, tags: &[&str]) -> Option<NodeId> {
        self.ancestors(id).find(|node| tags.contains(&self.tag(*node)))
    }

    pub fn child_elements(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let children = self.document.node(id).children.iter().copied();
        children.filter(|child| self.element(*child).is_some())
    }

    /// The elements an attribute names by their ids, each once.
    pub fn id_refs(&self, id: NodeId, attribute: &str) -> Vec<NodeId> {
        let mut found = Vec::new();
        let Some(value) = self.attribute(id, attribute) else { return found };
        let names = value.split(' ');
        for name in names.filter(|name| !name.is_empty()) {
            if let Some(element) = self.ids.get(name).copied()
                && !found.contains(&element)
            {
                found.push(element);
            }
        }
        found
    }

    pub fn text_content(&self, id: NodeId) -> String {
        let nodes = self.document.descendants(id).into_iter();
        nodes
            .filter_map(|node| match &self.document.node(node).data {
                NodeData::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    // Visibility.

    /// Whether the element and all it is in generate boxes (`checkVisibility`).
    fn has_box(&self, id: NodeId) -> bool {
        // What is in a replaced element is there for when it cannot be
        // shown, and what is in a drop-down is in its popup, which is not open.
        let replaces = |node: NodeId| match self.tag(node) {
            "video" | "audio" | "canvas" => true,
            "select" => self.implicit_role_of_tag(node) == Some("combobox"),
            _ => false,
        };
        self.ancestors(id).all(|node| self.display(node) != Display::None)
            && !self.ancestors(id).skip(1).any(replaces)
    }

    fn style_visible(&self, id: NodeId) -> bool {
        self.has_box(id) && self.style(id).is_some_and(|style| style.visible)
    }

    fn text_visible(&self, text: NodeId) -> bool {
        self.covered[text.index()].is_some_and(|area| area[3] > area[1])
    }

    /// Whether the element is left out of the accessibility tree.
    pub fn is_hidden(&self, id: NodeId) -> bool {
        if matches!(self.tag(id), "style" | "script" | "noscript" | "template") {
            return true;
        }
        if self.display(id) == Display::Contents {
            // It has no box of its own: it is there if something in it is.
            return !self.document.node(id).children.iter().any(|child| {
                match &self.document.node(*child).data {
                    NodeData::Element(_) => !self.is_hidden(*child),
                    NodeData::Text(_) => self.text_visible(*child),
                    _ => false,
                }
            });
        }
        let option = self.tag(id) == "option" && self.closest(id, &["select"]).is_some();
        if !option && !self.style_visible(id) {
            return true;
        }
        self.is_removed(id)
    }

    /// Whether the element or something it is in is not displayed or is
    /// hidden from assistive technology.
    fn is_removed(&self, id: NodeId) -> bool {
        if let Some(known) = self.hidden.borrow().get(&id.index()) {
            return *known;
        }
        let removed = self.display(id) == Display::None
            || self.attribute(id, "aria-hidden").is_some_and(|v| v.eq_ignore_ascii_case("true"))
            || self.document.parent_element(id).is_some_and(|parent| self.is_removed(parent));
        self.hidden.borrow_mut().insert(id.index(), removed);
        removed
    }

    /// The box of an element: whether there is something of it to see, and
    /// whether it is an inline box.
    pub fn box_of(&self, id: NodeId) -> (bool, bool) {
        if self.display(id) == Display::Contents {
            for child in &self.document.node(id).children {
                match &self.document.node(*child).data {
                    NodeData::Element(_) if self.box_of(*child).0 => return (true, false),
                    NodeData::Text(_) if self.text_visible(*child) => return (true, true),
                    _ => {}
                }
            }
            return (false, false);
        }
        if !self.style_visible(id) {
            return (false, false);
        }
        // An inline box is where its words and boxes are. So is, for want
        // of better, an element the layout keeps no box for, such as the
        // row of a table.
        let inline = self.is_inline(id);
        let own = self.own[id.index()].filter(|_| !inline);
        let area = own.or(self.covered[id.index()]);
        (area.is_some_and(|area| area[2] > area[0] && area[3] > area[1]), inline)
    }

    // Roles.

    pub fn explicit_role(&self, id: NodeId) -> Option<&'static str> {
        let given = self.attribute(id, "role")?.split(' ').map(str::trim);
        given.filter_map(|role| ROLES.iter().find(|known| **known == role)).next().copied()
    }

    fn has_global_attribute(&self, id: NodeId, role: Option<&str>) -> bool {
        GLOBAL_ATTRIBUTES.iter().any(|(attribute, prohibited)| {
            !prohibited.contains(&role.unwrap_or("")) && self.attribute(id, attribute).is_some()
        })
    }

    fn has_tab_index(&self, id: NodeId) -> bool {
        self.attribute(id, "tabindex").is_some_and(is_number)
    }

    fn is_focusable(&self, id: NodeId) -> bool {
        let natively = match self.tag(id) {
            "button" | "details" | "select" | "textarea" => true,
            "a" | "area" => self.attribute(id, "href").is_some(),
            "input" => self.attribute(id, "hidden").is_none(),
            _ => false,
        };
        !self.is_natively_disabled(id) && (natively || self.has_tab_index(id))
    }

    fn has_author_name(&self, id: NodeId) -> bool {
        self.attribute(id, "aria-label").is_some()
            || self.attribute(id, "aria-labelledby").is_some()
    }

    /// Whether the element is in something that keeps a header or a footer
    /// from being a landmark.
    fn in_sectioning(&self, id: NodeId) -> bool {
        self.ancestors(id).any(|node| {
            let role = self.attribute(node, "role");
            let sectioning =
                matches!(self.tag(node), "article" | "aside" | "main" | "nav" | "section");
            (sectioning && role.is_none())
                || matches!(
                    role,
                    Some("article" | "complementary" | "main" | "navigation" | "region")
                )
        })
    }

    fn implicit_role_of_tag(&self, id: NodeId) -> Option<&'static str> {
        let has = |attribute: &str| self.attribute(id, attribute).is_some();
        Some(match self.tag(id) {
            "a" | "area" if has("href") => "link",
            "article" => "article",
            "aside" => "complementary",
            "blockquote" => "blockquote",
            "button" => "button",
            "caption" => "caption",
            "code" => "code",
            "datalist" => "listbox",
            "dd" => "definition",
            "del" => "deletion",
            "details" | "fieldset" | "optgroup" => "group",
            "dfn" | "dt" => "term",
            "dialog" => "dialog",
            "em" => "emphasis",
            "figure" => "figure",
            "footer" if !self.in_sectioning(id) => "contentinfo",
            "form" if self.has_author_name(id) => "form",
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
            "header" if !self.in_sectioning(id) => "banner",
            "hr" => "separator",
            "html" => "document",
            "img" => {
                let decorative = self.attribute(id, "alt") == Some("")
                    && self.attribute(id, "title").is_none_or(str::is_empty)
                    && !self.has_global_attribute(id, None)
                    && !self.has_tab_index(id);
                if decorative { "presentation" } else { "img" }
            }
            "input" => match input_type(self.element(id)?) {
                "email" | "search" | "tel" | "text" | "url" => {
                    let list = self.id_refs(id, "list").first().copied();
                    if list.is_some_and(|list| self.tag(list) == "datalist") {
                        "combobox"
                    } else if input_type(self.element(id)?) == "search" {
                        "searchbox"
                    } else {
                        "textbox"
                    }
                }
                "hidden" => return None,
                "button" | "file" | "image" | "reset" | "submit" => "button",
                "checkbox" => "checkbox",
                "number" => "spinbutton",
                "radio" => "radio",
                "range" => "slider",
                _ => "textbox",
            },
            "ins" => "insertion",
            "li" => "listitem",
            "main" => "main",
            "mark" => "mark",
            "math" => "math",
            "menu" | "ol" | "ul" => "list",
            "meter" => "meter",
            "nav" => "navigation",
            "option" => "option",
            "output" => "status",
            "p" => "paragraph",
            "progress" => "progressbar",
            "search" => "search",
            "section" if self.has_author_name(id) => "region",
            "select" => {
                let rows =
                    self.attribute(id, "size").and_then(|size| size.trim().parse::<u32>().ok());
                if has("multiple") || rows.is_some_and(|rows| rows > 1) {
                    "listbox"
                } else {
                    "combobox"
                }
            }
            "strong" => "strong",
            "sub" => "subscript",
            "sup" => "superscript",
            "svg" => "img",
            "table" => "table",
            "tbody" | "tfoot" | "thead" => "rowgroup",
            "td" => {
                let table =
                    self.closest(id, &["table"]).and_then(|table| self.explicit_role(table));
                if matches!(table, Some("grid" | "treegrid")) { "gridcell" } else { "cell" }
            }
            "textarea" => "textbox",
            "th" => return self.header_role(id),
            "time" => "time",
            "tr" => "row",
            _ => return None,
        })
    }

    /// Whether a header cell is the header of a column or of a row.
    fn header_role(&self, id: NodeId) -> Option<&'static str> {
        match self.attribute(id, "scope") {
            Some("col" | "colgroup") => return Some("columnheader"),
            Some("row" | "rowgroup") => return Some("rowheader"),
            _ => {}
        }
        let siblings = self.document.element_siblings(id);
        let at = siblings.iter().position(|sibling| *sibling == id)?;
        let previous = at.checked_sub(1).map(|at| siblings[at]);
        let next = siblings.get(at + 1).copied();
        let row = self.document.parent_element(id).filter(|parent| self.tag(*parent) == "tr");
        if next.is_none() && previous.is_none() {
            let table = row.and_then(|row| self.closest(row, &["table"]));
            if let Some(table) = table {
                let rows = self.child_elements(table).flat_map(|child| match self.tag(child) {
                    "tr" => vec![child],
                    "thead" | "tbody" | "tfoot" => {
                        self.child_elements(child).filter(|row| self.tag(*row) == "tr").collect()
                    }
                    _ => Vec::new(),
                });
                if rows.count() <= 1 {
                    return None;
                }
            }
            return Some("columnheader");
        }
        let header = |cell: Option<NodeId>| cell.is_some_and(|cell| self.tag(cell) == "th");
        let data = |cell: Option<NodeId>| {
            cell.is_some_and(|cell| {
                self.tag(cell) == "td"
                    && (!self.text_content(cell).trim_matches(is_space).is_empty()
                        || self.child_elements(cell).next().is_some())
            })
        };
        if header(next) && header(previous) {
            Some("columnheader")
        } else if data(next) || data(previous) {
            Some("rowheader")
        } else {
            Some("columnheader")
        }
    }

    fn implicit_role(&self, id: NodeId) -> Option<&'static str> {
        let implicit = self.implicit_role_of_tag(id)?;
        // A list or a table that is made presentational takes what it
        // requires as its children with it.
        let mut ancestor = id;
        while let Some(parent) = self.document.parent_element(ancestor) {
            let parents: &[&str] = match self.tag(ancestor) {
                "dd" | "dt" => &["dl", "div"],
                "div" => &["dl"],
                "li" => &["ol", "ul"],
                "tbody" | "tfoot" | "thead" => &["table"],
                "td" | "th" => &["tr"],
                "tr" => &["thead", "tbody", "tfoot", "table"],
                _ => break,
            };
            if !parents.contains(&self.tag(parent)) {
                break;
            }
            let role = self.explicit_role(parent);
            if matches!(role, Some("none" | "presentation"))
                && !self.resolves_conflict(parent, role)
            {
                return role;
            }
            ancestor = parent;
        }
        Some(implicit)
    }

    /// Whether the element is too much there to be made presentational.
    fn resolves_conflict(&self, id: NodeId, role: Option<&str>) -> bool {
        self.has_global_attribute(id, role) || self.is_focusable(id)
    }

    /// The role of an element, or `None` if it has none.
    pub fn role(&self, id: NodeId) -> Option<&'static str> {
        if let Some(known) = self.roles.borrow().get(&id.index()) {
            return *known;
        }
        let role = match self.explicit_role(id) {
            None => self.implicit_role(id),
            Some(explicit @ ("none" | "presentation")) => {
                let implicit = self.implicit_role(id);
                if self.resolves_conflict(id, implicit) { implicit } else { Some(explicit) }
            }
            explicit => explicit,
        };
        self.roles.borrow_mut().insert(id.index(), role);
        role
    }

    // States.

    fn has_role(&self, id: NodeId, roles: &[&str]) -> bool {
        self.role(id).is_some_and(|role| roles.contains(&role))
    }

    pub fn is_natively_disabled(&self, id: NodeId) -> bool {
        let control = matches!(
            self.tag(id),
            "button" | "input" | "select" | "textarea" | "option" | "optgroup"
        );
        let has = |node: NodeId, attribute: &str| self.attribute(node, attribute).is_some();
        let in_group = || {
            self.tag(id) == "option"
                && self
                    .ancestors(id)
                    .any(|node| self.tag(node) == "optgroup" && has(node, "disabled"))
        };
        let in_fieldset = || {
            let fieldset = self
                .ancestors(id)
                .find(|node| self.tag(*node) == "fieldset" && has(*node, "disabled"));
            fieldset.is_some_and(|fieldset| {
                // What is in the legend of the fieldset stays enabled.
                let legend =
                    self.child_elements(fieldset).find(|child| self.tag(*child) == "legend");
                !legend.is_some_and(|legend| self.document.is_inclusive_ancestor(legend, id))
            })
        };
        control && (has(id, "disabled") || in_group() || in_fieldset())
    }

    pub fn is_disabled(&self, id: NodeId) -> bool {
        const ROLES: &[&str] = &[
            "application",
            "button",
            "composite",
            "gridcell",
            "group",
            "input",
            "link",
            "menuitem",
            "scrollbar",
            "separator",
            "tab",
            "checkbox",
            "columnheader",
            "combobox",
            "grid",
            "listbox",
            "menu",
            "menubar",
            "menuitemcheckbox",
            "menuitemradio",
            "option",
            "radio",
            "radiogroup",
            "row",
            "rowheader",
            "searchbox",
            "select",
            "slider",
            "spinbutton",
            "switch",
            "tablist",
            "textbox",
            "toolbar",
            "tree",
            "treegrid",
            "treeitem",
        ];
        let by_aria = || {
            let stated = self.ancestors(id).find_map(|node| {
                match self.attribute(node, "aria-disabled")?.to_ascii_lowercase().as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                }
            });
            stated.unwrap_or(false)
        };
        self.is_natively_disabled(id) || (self.has_role(id, ROLES) && by_aria())
    }

    /// `Some(None)` is the mixed state.
    pub fn checked(&self, id: NodeId) -> Option<Option<bool>> {
        const ROLES: &[&str] = &[
            "checkbox",
            "menuitemcheckbox",
            "option",
            "radio",
            "switch",
            "menuitemradio",
            "treeitem",
        ];
        if !self.has_role(id, ROLES) {
            return None;
        }
        let element = self.element(id)?;
        if self.tag(id) == "input" && matches!(input_type(element), "checkbox" | "radio") {
            return Some(Some(element.is_checked()));
        }
        Some(match element.attribute("aria-checked") {
            Some("true") => Some(true),
            Some("mixed") => None,
            _ => Some(false),
        })
    }

    /// `Some(None)` is the mixed state.
    pub fn pressed(&self, id: NodeId) -> Option<Option<bool>> {
        if !self.has_role(id, &["button"]) {
            return None;
        }
        Some(match self.attribute(id, "aria-pressed") {
            Some("true") => Some(true),
            Some("mixed") => None,
            _ => Some(false),
        })
    }

    pub fn expanded(&self, id: NodeId) -> bool {
        const ROLES: &[&str] = &[
            "application",
            "button",
            "checkbox",
            "combobox",
            "gridcell",
            "link",
            "listbox",
            "menuitem",
            "row",
            "rowheader",
            "tab",
            "treeitem",
            "columnheader",
            "menuitemcheckbox",
            "menuitemradio",
            "switch",
        ];
        if !self.has_role(id, ROLES) {
            return false;
        }
        if self.tag(id) == "details" {
            return self.attribute(id, "open").is_some();
        }
        self.attribute(id, "aria-expanded") == Some("true")
    }

    pub fn selected(&self, id: NodeId) -> bool {
        const ROLES: &[&str] =
            &["gridcell", "option", "row", "tab", "rowheader", "columnheader", "treeitem"];
        if !self.has_role(id, ROLES) {
            return false;
        }
        if self.tag(id) == "option" {
            let select = self.closest(id, &["select"]);
            return match select {
                Some(select) => self.document.selected_options(select).contains(&id),
                None => self.element(id).is_some_and(Element::is_selected),
            };
        }
        self.attribute(id, "aria-selected").is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }

    pub fn level(&self, id: NodeId) -> u32 {
        if !self.has_role(id, &["heading", "listitem", "row", "treeitem"]) {
            return 0;
        }
        let native = match self.tag(id) {
            "h1" => 1,
            "h2" => 2,
            "h3" => 3,
            "h4" => 4,
            "h5" => 5,
            "h6" => 6,
            _ => 0,
        };
        if native > 0 {
            return native;
        }
        let stated = self.attribute(id, "aria-level").map(|level| level.trim_matches(is_space));
        stated.and_then(|level| level.parse::<u32>().ok()).unwrap_or(0)
    }

    /// `aria-invalid`: `None` if the element is not invalid, else `true`,
    /// `grammar` or `spelling`.
    pub fn invalid(&self, id: NodeId) -> Option<&'a str> {
        const ROLES: &[&str] = &[
            "application",
            "checkbox",
            "columnheader",
            "combobox",
            "gridcell",
            "listbox",
            "radiogroup",
            "rowheader",
            "searchbox",
            "slider",
            "spinbutton",
            "switch",
            "textbox",
            "tree",
        ];
        if !self.has_role(id, ROLES) {
            return None;
        }
        match self.attribute(id, "aria-invalid")? {
            value if value.trim_matches(is_space).is_empty() => None,
            value if value.eq_ignore_ascii_case("false") => None,
            value @ ("grammar" | "spelling") => Some(value),
            _ => Some("true"),
        }
    }
}
