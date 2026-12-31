//! Roles, states and values: what each element is, from its tag, its
//! attributes and its place in the tree.

use super::controls;
use super::name::is_labelable;
use super::text::collapse;
use super::{
    AxNode, AxProperty, Builder, Context, Table, attribute_is, format_number, name, text_content,
};
use crate::dom::{Document, Element, NodeId};
use crate::style::{Display, Inner};

/// ARIA roles (WAI-ARIA 1.2 §5.4) that Chromium exposes under the same name.
const ARIA_ROLES: &[&str] = &[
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
    "insertion",
    "link",
    "list",
    "listbox",
    "listitem",
    "log",
    "main",
    "marquee",
    "math",
    "menu",
    "menubar",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "meter",
    "navigation",
    "note",
    "option",
    "paragraph",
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

/// What an element is by virtue of its tag, before the `role` attribute.
pub(super) struct Native {
    /// `None`: the element is transparent and contributes only its children.
    pub role: Option<&'static str>,
    pub value: Option<String>,
    /// `Some`: the children are synthesized instead of built from the DOM children.
    pub children: Option<Vec<AxNode>>,
}

impl Native {
    fn role(role: &'static str) -> Native {
        Native { role: Some(role), value: None, children: None }
    }

    fn leaf(role: &'static str) -> Native {
        Native { role: Some(role), value: None, children: Some(Vec::new()) }
    }

    /// A control whose value is also its only content.
    fn with_value(role: &'static str, value: &str) -> Native {
        let value = (!value.is_empty()).then(|| value.to_owned());
        let children =
            value.iter().map(|value| AxNode::named("StaticText", value.as_str())).collect();
        Native { role: Some(role), value, children: Some(children) }
    }
}

/// The first recognized token of the `role` attribute (ARIA §8.1), in Chromium's vocabulary.
pub(super) fn explicit(element: &Element) -> Option<&'static str> {
    element.attribute("role")?.split_ascii_whitespace().find_map(|token| {
        let token = token.to_ascii_lowercase();
        match token.as_str() {
            "img" | "image" => Some("image"),
            // Presentational: the element keeps no semantics of its own.
            "none" | "presentation" => Some("generic"),
            _ => ARIA_ROLES.iter().find(|role| **role == token).copied(),
        }
    })
}

fn is_presentational(element: &Element) -> bool {
    element.attribute("role").is_some_and(|role| {
        matches!(role.split_ascii_whitespace().next(), Some("none" | "presentation"))
    })
}

/// HTML-AAM §4: the role an element has by default.
pub(super) fn native(
    builder: &Builder,
    id: NodeId,
    element: &Element,
    context: &Context,
) -> Native {
    let document = builder.document;
    let has_ancestor = |names: &[&str]| {
        let mut ancestor = document.parent_element(id);
        while let Some(node) = ancestor {
            if document.element(node).is_some_and(|e| names.contains(&e.name.as_str())) {
                return true;
            }
            ancestor = document.parent_element(node);
        }
        false
    };
    let sectioning = ["article", "aside", "main", "nav", "section"];
    let in_table = |data: &'static str, layout: Option<&'static str>| match context.table {
        Table::Layout => Native { role: layout, value: None, children: None },
        _ => Native::role(data),
    };

    match element.name.as_str() {
        "a" if element.attribute("href").is_some() => Native::role("link"),
        "button" => Native::role("button"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Native::role("heading"),
        // Chromium exposes a paragraph only where text is laid out directly in it.
        "p" if builder.has_inline_children(id) => Native::role("paragraph"),
        "ul" | "ol" | "menu" => Native::role("list"),
        "li" => {
            let presentational = document
                .parent_element(id)
                .and_then(|parent| document.element(parent))
                .is_some_and(is_presentational);
            Native::role(if presentational { "generic" } else { "listitem" })
        }
        "nav" => Native::role("navigation"),
        "main" => Native::role("main"),
        // Chromium: inside sectioning content, an aside is a landmark only
        // when it has a name; a title counts. (Inside `main` it always is.)
        "aside"
            if !has_ancestor(&["article", "aside", "nav", "section"])
                || name::has_author_name(element)
                || element.attribute("title").is_some_and(|title| !title.trim().is_empty()) =>
        {
            Native::role("complementary")
        }
        "article" => Native::role("article"),
        // A section is a landmark only when it has a name; a title counts.
        "section"
            if name::has_author_name(element)
                || element.attribute("title").is_some_and(|title| !title.trim().is_empty()) =>
        {
            Native::role("region")
        }
        "header" => {
            Native::role(if has_ancestor(&sectioning) { "sectionheader" } else { "banner" })
        }
        "footer" => {
            Native::role(if has_ancestor(&sectioning) { "sectionfooter" } else { "contentinfo" })
        }
        "form" => Native::role("form"),
        "search" => Native::role("search"),
        "address" | "fieldset" | "details" => Native::role("group"),
        "summary" => Native::role("DisclosureTriangle"),
        "legend" => Native::role("Legend"),
        "label" => Native::role("LabelText"),
        "output" => Native::role("status"),
        "hr" => Native::leaf("separator"),
        // The document inside is a tree of its own (and loaded only on demand).
        "iframe" => Native::leaf("Iframe"),
        "br" => Native::leaf("LineBreak"),
        "blockquote" => Native::role("blockquote"),
        "figure" => Native::role("figure"),
        "figcaption" => Native::role("Figcaption"),
        "dl" => Native::role("DescriptionList"),
        "dt" => Native::role("term"),
        "dd" => Native::role("definition"),
        "em" => Native::role("emphasis"),
        "strong" => Native::role("strong"),
        "code" => Native::role("code"),
        "mark" => Native::role("mark"),
        "del" => Native::role("deletion"),
        "ins" => Native::role("insertion"),
        "sub" => Native::role("subscript"),
        "sup" => Native::role("superscript"),
        "abbr" => Native::role("Abbr"),
        "time" => Native::role("time"),
        "dialog" => Native::role("dialog"),
        "img" => {
            // An empty alt marks the image as decorative: it is not exposed at all.
            let decorative = element.attribute("alt") == Some("")
                && !name::has_author_name(element)
                && element.attribute("title").is_none();
            if decorative {
                Native { role: None, value: None, children: Some(Vec::new()) }
            } else {
                Native::leaf("image")
            }
        }
        "table" => in_table("table", Some("LayoutTable")),
        "caption" => in_table("caption", Some("generic")),
        "thead" | "tfoot" => in_table("rowgroup", None),
        // Chromium keeps a tbody only when something could refer to it.
        "tbody" if context.table == Table::Data && element.attribute("id").is_some() => {
            Native::role("rowgroup")
        }
        "tbody" => Native { role: None, value: None, children: None },
        "tr" => in_table("row", Some("LayoutTableRow")),
        "td" => in_table("cell", Some("LayoutTableCell")),
        "th" => in_table(header_role(document, id, element), Some("LayoutTableCell")),
        "input" => input(builder, element, context),
        "s" => Native::role("deletion"),
        // kasumi plays no media, which is how Chromium shows a video without a source.
        "video" => Native::leaf("Video"),
        "canvas" => Native::role("Canvas"),
        "textarea" => {
            let text = element.value.clone().unwrap_or_else(|| text_content(document, id));
            // Each line of the text is a text node of its own.
            let lines = text.split('\n').filter(|line| !line.is_empty());
            Native {
                children: Some(lines.map(|line| AxNode::named("StaticText", line)).collect()),
                ..Native::with_value("textbox", &text)
            }
        }
        "select" => select(builder, id, element),
        "option" => Native::leaf("option"),
        "progress" => Native {
            value: element.attribute("value").and_then(format_number),
            ..Native::leaf("progressbar")
        },
        "meter" => Native {
            value: element.attribute("value").and_then(format_number),
            ..Native::leaf("meter")
        },
        // Anything laid out as a list item is one (e.g. `display: list-item` on a span).
        _ if builder.box_display(id) == Display::ListItem => Native::role("listitem"),
        _ => Native::role(css_table_role(builder, id).unwrap_or("generic")),
    }
}

/// Chromium exposes the boxes of a table made with CSS (`display: table` on
/// an element without a role of its own) as a layout table. Rows and cells
/// count only where the author wrote the whole chain: a row in a table box,
/// a cell in such a row. Anonymous boxes, captions and row groups do not show.
fn css_table_role(builder: &Builder, id: NodeId) -> Option<&'static str> {
    let inner = |node: NodeId| builder.styles.get(node).map(|style| style.inner);
    let parent = |node: NodeId| builder.document.parent_element(node);
    let row_in_table = |row: NodeId| {
        let outer = parent(row).filter(|group| inner(*group) != Some(Inner::TableRowGroup));
        let outer = outer.or_else(|| parent(row).and_then(parent));
        outer.and_then(inner) == Some(Inner::Table)
    };
    match inner(id)? {
        Inner::Table => Some("LayoutTable"),
        Inner::TableRow if row_in_table(id) => Some("LayoutTableRow"),
        Inner::TableCell
            if parent(id)
                .is_some_and(|row| inner(row) == Some(Inner::TableRow) && row_in_table(row)) =>
        {
            Some("LayoutTableCell")
        }
        _ => None,
    }
}

/// HTML-AAM: `th` is a column header or a row header depending on where it is.
fn header_role(document: &Document, id: NodeId, element: &Element) -> &'static str {
    match element.attribute("scope").map(str::to_ascii_lowercase).as_deref() {
        Some("row" | "rowgroup") => return "rowheader",
        Some("col" | "colgroup") => return "columnheader",
        _ => {}
    }
    let Some(row) = document.parent_element(id) else {
        return "columnheader";
    };
    let in_thead =
        document.parent_element(row).is_some_and(|section| document.is_element(section, "thead"));
    let only_headers =
        document.element_siblings(id).iter().all(|cell| document.is_element(*cell, "th"));
    if in_thead || only_headers { "columnheader" } else { "rowheader" }
}

/// The option a drop-down shows: the last one marked selected, else the
/// first one (HTML §4.10.7).
pub(super) fn shown_option(document: &Document, select: NodeId) -> Option<NodeId> {
    document.selected_options(select).first().copied()
}

fn input(builder: &Builder, element: &Element, context: &Context) -> Native {
    let value = element.current_value().unwrap_or("");
    let kind = controls::input_type(element);
    let disabled = element.attribute("disabled").is_some() || context.disabled;
    // An input with suggestions is a combo box (HTML-AAM).
    let has_list = element
        .attribute("list")
        .and_then(|list| builder.document.element_by_id(list))
        .is_some_and(|list| builder.document.is_element(list, "datalist"));
    match kind.as_str() {
        kind if controls::is_date_like(kind) => controls::date_like(kind, element, disabled),
        "file" => Native { value: Some("No file chosen".into()), ..Native::leaf("button") },
        "color" => {
            // HTML §4.10.5.1.14: what is not a color becomes black.
            let color = crate::style::parse_color(value).unwrap_or(crate::style::Color::BLACK);
            let value = format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b);
            Native { value: Some(value), ..Native::leaf("ColorWell") }
        }
        "hidden" => Native { role: None, value: None, children: Some(Vec::new()) },
        "checkbox" => Native::leaf("checkbox"),
        "radio" => Native::leaf("radio"),
        "range" => {
            let value = controls::range_value(element).to_string();
            Native { value: format_number(&value), ..Native::leaf("slider") }
        }
        kind @ ("submit" | "reset" | "button" | "image") => {
            let default = match kind {
                "submit" => "Submit",
                "reset" => "Reset",
                _ => "",
            };
            let label = element.attribute("value").unwrap_or(default);
            Native { value: None, ..Native::with_value("button", label) }
        }
        // HTML §4.10.5.1.12: what is not a number is no value.
        "number" => {
            let value = if value.trim().parse::<f64>().is_ok() { value } else { "" };
            Native::with_value("spinbutton", value)
        }
        "text" | "email" | "tel" | "url" if has_list => Native::with_value("combobox", value),
        "search" => Native::with_value("searchbox", value),
        "password" => Native::with_value("textbox", &"•".repeat(value.chars().count())),
        _ => Native::with_value("textbox", value),
    }
}

/// A `select` is a combobox with a popup of options, or a listbox when it
/// shows several rows (HTML-AAM).
pub(super) fn select(builder: &Builder, id: NodeId, element: &Element) -> Native {
    let document = builder.document;
    let multiple = element.attribute("multiple").is_some();
    let rows: u32 = element.attribute("size").and_then(|size| size.parse().ok()).unwrap_or(0);
    let is_listbox = multiple || rows > 1;

    let options: Vec<(NodeId, &Element)> = document
        .descendants(id)
        .into_iter()
        .filter_map(|node| document.element(node).filter(|e| e.name == "option").map(|e| (node, e)))
        .collect();
    let chosen = document.selected_options(id);

    let mut value = None;
    let mut index = 0;
    // The popup mirrors the structure of the select: options, groups of
    // options, and separators.
    fn items(
        document: &Document,
        parent: NodeId,
        disabled: bool,
        option_node: &mut impl FnMut(NodeId, &Element, bool) -> AxNode,
    ) -> Vec<AxNode> {
        let mut nodes = Vec::new();
        for child in &document.node(parent).children {
            let Some(element) = document.element(*child) else { continue };
            match element.name.as_str() {
                "option" => nodes.push(option_node(*child, element, disabled)),
                "optgroup" => {
                    let mut group = AxNode::new("group");
                    group.name = element.attribute("label").map(str::to_owned);
                    let disabled = disabled || element.attribute("disabled").is_some();
                    group.children = items(document, *child, disabled, option_node);
                    nodes.push(group);
                }
                "hr" => nodes.push(AxNode::new("separator")),
                _ => nodes.extend(items(document, *child, disabled, option_node)),
            }
        }
        nodes
    }
    let _ = &options;
    let mut option_node = |node: NodeId, option: &Element, in_disabled_group: bool| {
        let label = match option.attribute("label") {
            Some(label) => label.to_owned(),
            None => collapse(&text_content(document, node)).trim().to_owned(),
        };
        let selected = chosen.contains(&node);
        index += 1;
        if selected && !is_listbox {
            value = Some(label.clone());
        }
        let mut ax = AxNode::named("option", label);
        if selected {
            ax.set("selected");
        }
        if option.attribute("disabled").is_some() || in_disabled_group {
            ax.set("disabled");
        }
        ax
    };
    let nodes = items(document, id, false, &mut option_node);
    if is_listbox {
        return Native { role: Some("listbox"), value: None, children: Some(nodes) };
    }
    let popup = AxNode { children: nodes, ..AxNode::new("MenuListPopup") };
    Native { role: Some("combobox"), value, children: Some(vec![popup]) }
}

/// Whether the element is an editing host (HTML §6.8.1): what is in it can be
/// edited because of its own `contenteditable` attribute.
pub(super) fn is_editing_host(element: &Element) -> bool {
    ["", "true", "plaintext-only"]
        .iter()
        .any(|value| attribute_is(element, "contenteditable", value))
}

/// The value of an element that takes its role from the `role` attribute.
pub(super) fn aria_value(
    builder: &Builder,
    id: NodeId,
    element: &Element,
    role: &str,
) -> Option<String> {
    match role {
        "slider" | "progressbar" | "spinbutton" | "scrollbar" | "meter" => {
            element.attribute("aria-valuenow").and_then(format_number)
        }
        "textbox" | "searchbox" => {
            let text = name::from_content(builder, id, None).trim().to_owned();
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

/// States and properties (Core-AAM §5.6), limited to those in the golden format.
pub(super) fn properties(
    builder: &Builder,
    id: NodeId,
    element: &Element,
    role: &str,
    context: &Context,
    node: &mut AxNode,
) {
    let document = builder.document;
    let tag = element.name.as_str();
    let aria_true = |name: &str| attribute_is(element, name, "true");
    let is_control = matches!(tag, "button" | "input" | "select" | "textarea");

    match role {
        "heading" => {
            let level = match element.attribute("aria-level").and_then(|level| level.parse().ok()) {
                Some(level) => level,
                None if tag.len() == 2 && tag.starts_with('h') => {
                    i64::from(tag.as_bytes()[1] - b'0')
                }
                None => 2,
            };
            node.properties.push(("level", AxProperty::Number(level)));
        }
        "listitem" => {
            node.properties.push(("level", AxProperty::Number(context.list_depth.max(1))))
        }
        _ => {}
    }

    let tri_state =
        |name: &str| match element.attribute(name).map(str::to_ascii_lowercase).as_deref() {
            Some("true") => Some(AxProperty::Bool(true)),
            Some("mixed") => Some(AxProperty::Text("mixed")),
            _ => None,
        };
    let native_checked =
        tag == "input" && matches!(role, "checkbox" | "radio") && element.is_checked();
    if native_checked {
        node.set("checked");
    } else if matches!(role, "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio")
        && let Some(checked) = tri_state("aria-checked")
    {
        node.properties.push(("checked", checked));
    }
    if role == "button"
        && let Some(pressed) = tri_state("aria-pressed")
    {
        node.properties.push(("pressed", pressed));
    }

    let details_open = tag == "summary"
        && document.parent_element(id).and_then(|parent| document.element(parent)).is_some_and(
            |details| details.name == "details" && details.attribute("open").is_some(),
        );
    if aria_true("aria-expanded") || details_open {
        node.set("expanded");
    }
    if aria_true("aria-selected") {
        node.set("selected");
    }
    if (is_control && (element.attribute("disabled").is_some() || context.disabled))
        || aria_true("aria-disabled")
    {
        node.set("disabled");
    }
    // Chromium reports the required attribute for text fields only.
    let text_field = matches!(role, "textbox" | "searchbox" | "spinbutton");
    if (is_control && text_field && element.attribute("required").is_some())
        || aria_true("aria-required")
    {
        node.set("required");
    }
    let date_like = matches!(role, "Date" | "DateTime" | "InputTime");
    if (matches!(tag, "input" | "textarea")
        && !date_like
        && element.attribute("readonly").is_some())
        // Chromium does not report an editing host as read-only.
        || (aria_true("aria-readonly") && !is_editing_host(element))
    {
        node.set("readonly");
    }
    if controls::is_invalid(builder, id, element, context) {
        node.set("invalid");
    }
    if tag == "video" {
        node.set("disabled");
    }
    // A text box that is an editing host has lines unless it says otherwise.
    let editable_box = role == "textbox"
        && is_editing_host(element)
        && !attribute_is(element, "aria-multiline", "false");
    if tag == "textarea" || aria_true("aria-multiline") || editable_box {
        node.set("multiline");
    }
    if (tag == "select" && element.attribute("multiple").is_some())
        || aria_true("aria-multiselectable")
    {
        node.set("multiselectable");
    }
    if aria_true("aria-modal") {
        node.set("modal");
    }
}

/// Whether a `label` only repeats the name of a checkbox or radio button.
/// Chromium does not expose such a label or its text.
pub(super) fn labels_checkable(document: &Document, label: NodeId) -> bool {
    let control = match document.element(label).and_then(|label| label.attribute("for")) {
        Some(target) => document.element_by_id(target),
        None => document
            .descendants(label)
            .into_iter()
            .find(|node| document.element(*node).is_some_and(is_labelable)),
    };
    control.and_then(|control| document.element(control)).is_some_and(|control| {
        control.name == "input"
            && (attribute_is(control, "type", "checkbox") || attribute_is(control, "type", "radio"))
    })
}

/// Chromium's heuristic for telling data tables from layout tables: markup
/// that only data tables have, or cells that are visibly set apart.
pub(super) fn is_data_table(builder: &Builder, table: NodeId) -> bool {
    let document = builder.document;
    let Some(element) = document.element(table) else { return false };
    if element.attribute("role").is_some()
        || element.attribute("summary").is_some()
        || element.attribute("rules").is_some()
    {
        return true;
    }
    let table_background = builder.styles.get(table).map(|style| style.background);
    let (mut rows, mut cells, mut bordered, mut colored) = (0, 0, 0, 0);
    let mut stack: Vec<NodeId> = document.node(table).children.clone();
    while let Some(node) = stack.pop() {
        let Some(element) = document.element(node) else { continue };
        match element.name.as_str() {
            // A nested table is judged on its own.
            "table" => continue,
            "caption" | "thead" | "tfoot" | "colgroup" | "col" | "th" => return true,
            "td" if ["headers", "abbr", "axis", "scope"]
                .iter()
                .any(|name| element.attribute(name).is_some()) =>
            {
                return true;
            }
            "td" => {
                cells += 1;
                if let Some(style) = builder.styles.get(node) {
                    bordered += usize::from(style.border.iter().any(|width| *width > 0.0));
                    colored += usize::from(
                        style.background.a > 0 && Some(style.background) != table_background,
                    );
                }
            }
            "tr" => rows += 1,
            _ => {}
        }
        stack.extend(&document.node(node).children);
    }
    // Borders or backgrounds on at least half of the cells suggest tabular data.
    rows >= 20 || (cells > 1 && (bordered * 2 >= cells || colored * 2 >= cells))
}

/// The ordinal value of a list item (HTML §4.4.8).
pub(super) fn list_ordinal(builder: &Builder, item: NodeId) -> i64 {
    let document = builder.document;
    let siblings: Vec<NodeId> = document
        .element_siblings(item)
        .into_iter()
        .filter(|sibling| builder.box_display(*sibling) == Display::ListItem)
        .collect();
    let list = document
        .parent_element(item)
        .and_then(|list| document.element(list))
        .filter(|list| list.name == "ol");
    let reversed = list.is_some_and(|list| list.attribute("reversed").is_some());
    let start =
        list.and_then(|list| list.attribute("start")).and_then(|start| start.trim().parse().ok());
    let mut ordinal = start.unwrap_or(if reversed { siblings.len() as i64 } else { 1 });
    for (index, sibling) in siblings.iter().enumerate() {
        let explicit = document
            .element(*sibling)
            .filter(|_| list.is_some())
            .and_then(|li| li.attribute("value"))
            .and_then(|value| value.trim().parse().ok());
        ordinal = match explicit {
            Some(value) => value,
            None if index == 0 => ordinal,
            None if reversed => ordinal - 1,
            None => ordinal + 1,
        };
        if *sibling == item {
            break;
        }
    }
    ordinal
}

/// CSS Counter Styles §6: the `lower-alpha` system (a, b, ..., z, aa, ab, ...).
pub(super) fn alphabetic(mut ordinal: i64) -> String {
    if ordinal < 1 {
        return ordinal.to_string();
    }
    let mut letters = Vec::new();
    while ordinal > 0 {
        ordinal -= 1;
        letters.push(b'a' + (ordinal % 26) as u8);
        ordinal /= 26;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default()
}

/// CSS Counter Styles §6: `upper-roman`, defined for 1 to 3999.
pub(super) fn roman(mut ordinal: i64) -> String {
    if !(1..=3999).contains(&ordinal) {
        return ordinal.to_string();
    }
    const SYMBOLS: [(i64, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut output = String::new();
    for (value, symbol) in SYMBOLS {
        while ordinal >= value {
            output.push_str(symbol);
            ordinal -= value;
        }
    }
    output
}
