//! Selectors Level 4: parsing, specificity and matching against the DOM.

use super::split_top_level;
use crate::dom::{Document, NodeId};

#[derive(PartialEq)]
pub(crate) struct Selector {
    /// Compound selectors from left to right, each with the combinator that
    /// joins it to the previous one.
    compounds: Vec<(Combinator, Vec<Simple>)>,
    /// (ids, classes, types) packed so that comparing integers compares specificity.
    pub specificity: u32,
    /// The pseudo-element the selector ends with: it then selects that part
    /// of the elements it matches.
    pub pseudo_element: Option<PseudoElement>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum PseudoElement {
    Before,
    After,
    Marker,
    /// One that is valid but generates nothing here, such as `::selection`.
    Other,
}

/// What selectors can see of the document's state besides its tree.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct State {
    pub hovered: Option<NodeId>,
    pub active: Option<NodeId>,
    /// The element that has the focus.
    pub focused: Option<NodeId>,
    pub keyboard: bool,
    /// The element the fragment of the document's URL points to (HTML §7.4.6.3).
    pub target: Option<NodeId>,
}

/// What a selector is matched against.
#[derive(Clone, Copy)]
struct Matching<'a> {
    document: &'a Document,
    state: State,
    /// The element `:has()` is being evaluated for.
    scope: Option<NodeId>,
}

#[derive(Clone, Copy, PartialEq)]
enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(PartialEq)]
enum Simple {
    Universal,
    Type(String),
    Class(String),
    Id(String),
    Attribute {
        name: String,
        operator: char,
        value: String,
        ignore_case: bool,
    },
    /// `:is()`, `:where()` (match any) and `:not()` (match none).
    Any(Vec<Selector>, bool),
    /// `:has()`: relative selectors, each starting at [`Simple::Scope`].
    Has(Vec<Selector>),
    /// The element a relative selector is anchored to.
    Scope,
    Focus,
    FocusVisible,
    FocusWithin,
    Target,
    /// `:nth-child(an+b)` and its relatives.
    Nth {
        a: i32,
        b: i32,
        of_type: bool,
        from_end: bool,
    },
    Empty,
    Root,
    /// `:link` / `:any-link`
    Link,
    Checked,
    Required(bool),
    Valid(bool),
    Disabled,
    Enabled,
    Hover,
    Active,
    /// Valid but never exposed: `:visited`.
    Never,
}

/// State that can affect a sheet. A direct focus pseudo-class can only
/// match the focused element, so a type in its compound constrains it.
/// :focus-within can match an ancestor of any type.
#[derive(Default)]
pub(crate) struct Dependencies {
    focus: Focus,
    focus_visible: bool,
    pub nonlocal: bool,
    hover: bool,
    active: bool,
}

#[derive(Default)]
enum Focus {
    #[default]
    None,
    Type(String),
    Any,
}

impl Dependencies {
    /// Whether this selector depends on input. Only a direct state test in
    /// the subject compound can be checked on the two input paths alone.
    pub fn include(&mut self, selector: &Selector) -> bool {
        let mut depends = false;
        for (index, (_, compound)) in selector.compounds.iter().enumerate() {
            for simple in compound {
                match simple {
                    Simple::Hover => self.hover = true,
                    Simple::Active => self.active = true,
                    Simple::FocusWithin => self.focus = Focus::Any,
                    Simple::Focus | Simple::FocusVisible => {
                        self.focus_visible |= matches!(simple, Simple::FocusVisible);
                        let name = compound.iter().find_map(|part| match part {
                            Simple::Type(name) => Some(name),
                            _ => None,
                        });
                        match (&self.focus, name) {
                            (Focus::None, Some(name)) => self.focus = Focus::Type(name.clone()),
                            (Focus::Type(previous), Some(name)) if previous == name => {}
                            _ => self.focus = Focus::Any,
                        }
                    }
                    Simple::Any(nested, _) | Simple::Has(nested) => {
                        for selector in nested {
                            if self.include(selector) {
                                depends = true;
                                self.nonlocal = true;
                            }
                        }
                        continue;
                    }
                    _ => continue,
                }
                depends = true;
                self.nonlocal |= index + 1 != selector.compounds.len();
            }
        }
        depends
    }

    pub fn key(&self, document: &Document, mut state: State) -> State {
        if !self.hover {
            state.hovered = None;
        }
        if !self.active {
            state.active = None;
        }
        state.focused = state.focused.filter(|node| match &self.focus {
            Focus::None => false,
            Focus::Type(name) => document.element(*node).is_some_and(|e| e.name == *name),
            Focus::Any => true,
        });
        state.keyboard &= self.focus_visible && state.focused.is_some();
        state
    }
}

/// What the selectors of a document need of the tree around an element,
/// beyond the element itself and its ancestors: what decides which other
/// elements a change to the tree can reach.
#[derive(Default)]
pub(crate) struct Structure {
    /// A sibling combinator: an element depends on those before it.
    pub siblings: bool,
    /// `:nth-child()` and its relatives: an element depends on how many
    /// siblings it has on either side.
    pub positions: bool,
    pub empty: bool,
    /// `:valid` and `:invalid`, which look far across the tree.
    pub validity: bool,
    /// A `:has()` whose answer a change outside the subtree of its element
    /// can alter, or whose element decides for more than its own subtree.
    pub has_unbounded: bool,
    /// A pseudo-class of the input state left of a sibling combinator.
    pub state_siblings: bool,
}

/// A compound selector that makes more than its own element depend on a
/// change, as [`Selector::survey`] reports it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Reach {
    /// It is not the subject, and depends on the siblings of its element:
    /// so do the descendants of that element.
    Siblings,
    /// It is the subject and has `:has()`: its element depends on its descendants.
    Has,
    /// It has `:has()` and is not the subject: the subtree of its element
    /// depends on the descendants of the element.
    HasDeep,
    /// It tests the input state and is not the subject.
    State,
}

/// What a compound selector tests, with what `:is()` and the like in it
/// test of the same element.
#[derive(Default)]
struct Traits {
    /// It depends on the siblings of its element.
    siblings: bool,
    has: bool,
    state: bool,
}

impl Combinator {
    fn is_sibling(self) -> bool {
        matches!(self, Combinator::NextSibling | Combinator::SubsequentSibling)
    }
}

impl Selector {
    /// Adds what the selector needs of the tree to `structure`, and calls
    /// `found` with each compound selector that extends the reach of a
    /// change, with the ids, classes and types it requires of its element
    /// (none: any element may match it).
    pub fn survey<'a>(
        &'a self,
        structure: &mut Structure,
        found: &mut dyn FnMut(Reach, Vec<Key<'a>>),
    ) {
        self.survey_within(structure, found, None);
    }

    /// `outer`: the selector is an argument of `:is()` and the like, and
    /// these are the traits of the compound selector that is in: its subject
    /// is the same element.
    fn survey_within<'a>(
        &'a self,
        structure: &mut Structure,
        found: &mut dyn FnMut(Reach, Vec<Key<'a>>),
        mut outer: Option<&mut Traits>,
    ) {
        let last = self.compounds.len() - 1;
        for (index, (combinator, compound)) in self.compounds.iter().enumerate() {
            let after_sibling = index > 0 && combinator.is_sibling();
            let before_sibling = self.compounds[index + 1..].iter().any(|(c, _)| c.is_sibling());
            structure.siblings |= after_sibling;
            let mut own = Traits::default();
            let traits = match (&mut outer, index == last) {
                (Some(outer), true) => &mut **outer,
                _ => &mut own,
            };
            traits.siblings |= after_sibling;
            for simple in compound {
                simple.survey(structure, found, traits);
            }
            let keys = || {
                compound
                    .iter()
                    .filter_map(|simple| match simple {
                        Simple::Id(id) => Some(Key::Id(id)),
                        Simple::Class(class) => Some(Key::Class(class)),
                        Simple::Type(name) => Some(Key::Type(name)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            if index == last {
                // The subject of an argument is judged with the compound
                // selector the argument is in.
                if outer.is_none() && own.has {
                    found(Reach::Has, keys());
                }
                continue;
            }
            if own.siblings {
                found(Reach::Siblings, keys());
            }
            if own.has {
                match before_sibling {
                    true => structure.has_unbounded = true,
                    false => found(Reach::HasDeep, keys()),
                }
            }
            if own.state {
                structure.state_siblings |= before_sibling;
                found(Reach::State, keys());
            }
        }
    }

    /// For a relative selector of `:has()`: what is in it is inside the
    /// subtree of the element `:has()` is asked of, so only what it tests
    /// matters, not whom.
    fn survey_relative(&self, structure: &mut Structure) {
        // `:has(+ a)` looks at what follows the element.
        if self.compounds.get(1).is_some_and(|(combinator, _)| combinator.is_sibling()) {
            structure.has_unbounded = true;
        }
        for simple in self.compounds.iter().flat_map(|(_, simples)| simples) {
            match simple {
                Simple::Empty => structure.empty = true,
                Simple::Valid(_) => structure.validity = true,
                Simple::Any(selectors, _) => {
                    for selector in selectors {
                        // What is left of a combinator there may be outside
                        // the subtree.
                        structure.has_unbounded |= selector.compounds.len() > 1;
                        selector.survey_relative(structure);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Simple {
    fn survey<'a>(
        &'a self,
        structure: &mut Structure,
        found: &mut dyn FnMut(Reach, Vec<Key<'a>>),
        traits: &mut Traits,
    ) {
        match self {
            Simple::Nth { .. } => {
                structure.positions = true;
                traits.siblings = true;
            }
            Simple::Empty => structure.empty = true,
            Simple::Valid(_) => structure.validity = true,
            Simple::Hover
            | Simple::Active
            | Simple::Focus
            | Simple::FocusVisible
            | Simple::FocusWithin => traits.state = true,
            Simple::Has(relatives) => {
                traits.has = true;
                for relative in relatives {
                    relative.survey_relative(structure);
                }
            }
            Simple::Any(selectors, _) => {
                for selector in selectors {
                    selector.survey_within(structure, found, Some(&mut *traits));
                }
            }
            _ => {}
        }
    }
}

impl Selector {
    /// Returns `None` for selectors that are invalid or not supported.
    pub fn parse(source: &str) -> Option<Selector> {
        Selector::parse_from(source, Vec::new(), Combinator::Descendant)
    }

    /// Selectors §4.5: a relative selector, as in `:has(> a)`. It starts with
    /// an optional combinator, and is anchored to the element it is evaluated for.
    fn parse_relative(source: &str) -> Option<Selector> {
        let source = source.trim();
        let (combinator, rest) = match source.chars().next()? {
            '>' => (Combinator::Child, &source[1..]),
            '+' => (Combinator::NextSibling, &source[1..]),
            '~' => (Combinator::SubsequentSibling, &source[1..]),
            _ => (Combinator::Descendant, source),
        };
        let scope = vec![(Combinator::Descendant, vec![Simple::Scope])];
        Selector::parse_from(rest, scope, combinator)
    }

    fn parse_from(
        source: &str,
        mut compounds: Vec<(Combinator, Vec<Simple>)>,
        mut combinator: Combinator,
    ) -> Option<Selector> {
        let mut parser =
            Parser { chars: source.trim().chars().collect(), position: 0, pseudo_element: None };
        loop {
            let compound = parser.compound()?;
            compounds.push((combinator, compound));
            // Selectors §3.6: a pseudo-element ends the selector.
            if parser.pseudo_element.is_some() && parser.peek().is_some() {
                return None;
            }
            let had_space = parser.skip_whitespace();
            combinator = match parser.peek() {
                None => break,
                Some('>') => Combinator::Child,
                Some('+') => Combinator::NextSibling,
                Some('~') => Combinator::SubsequentSibling,
                Some(_) if had_space => Combinator::Descendant,
                Some(_) => return None,
            };
            if combinator != Combinator::Descendant {
                parser.position += 1;
                parser.skip_whitespace();
            }
        }
        let specificity: u32 =
            compounds.iter().flat_map(|(_, simples)| simples).map(Simple::specificity).sum();
        // A pseudo-element counts like a type selector.
        let specificity = specificity + u32::from(parser.pseudo_element.is_some());
        Some(Selector { compounds, specificity, pseudo_element: parser.pseudo_element })
    }

    /// Whether the selector matches the element, or, when it ends with a
    /// pseudo-element, the element that pseudo-element belongs to.
    pub fn matches(&self, document: &Document, state: State, element: NodeId) -> bool {
        let matching = Matching { document, state, scope: None };
        self.matches_from(&matching, element, self.compounds.len() - 1)
    }

    fn uses_has(&self) -> bool {
        self.compounds.iter().flat_map(|(_, simples)| simples).any(|simple| match simple {
            Simple::Has(_) => true,
            Simple::Any(selectors, _) => selectors.iter().any(Selector::uses_has),
            _ => false,
        })
    }

    /// What tells the elements the selector can match apart most cheaply:
    /// a feature of its rightmost compound.
    pub fn key(&self) -> Key<'_> {
        let compound = self.compounds.last().map_or(&[][..], |(_, simples)| simples);
        let find = |pick: fn(&Simple) -> Option<Key<'_>>| compound.iter().find_map(pick);
        find(|simple| match simple {
            Simple::Id(id) => Some(Key::Id(id)),
            _ => None,
        })
        .or_else(|| {
            find(|simple| match simple {
                Simple::Class(class) => Some(Key::Class(class)),
                _ => None,
            })
        })
        .or_else(|| {
            find(|simple| match simple {
                Simple::Type(name) => Some(Key::Type(name)),
                _ => None,
            })
        })
        .unwrap_or(Key::Any)
    }

    /// The ids, classes and types the selector needs of ancestors of an
    /// element to match it: those of the compounds that a child or descendant
    /// combinator follows. (What such a compound matches is an ancestor of the
    /// element, even where a sibling combinator comes further right: siblings
    /// have the same ancestors.)
    pub fn of_ancestors(&self) -> impl Iterator<Item = Key<'_>> {
        let above = |index: &usize| {
            let next = self.compounds.get(index + 1);
            next.is_some_and(|(c, _)| matches!(c, Combinator::Child | Combinator::Descendant))
        };
        (0..self.compounds.len()).filter(above).flat_map(|index| {
            self.compounds[index].1.iter().filter_map(|simple| match simple {
                Simple::Id(id) => Some(Key::Id(id)),
                Simple::Class(class) => Some(Key::Class(class)),
                Simple::Type(name) => Some(Key::Type(name)),
                _ => None,
            })
        })
    }

    /// Whether `element` matches the compound at `index` and everything left of it.
    fn matches_from(&self, matching: &Matching, element: NodeId, index: usize) -> bool {
        let document = matching.document;
        let (combinator, compound) = &self.compounds[index];
        if !compound.iter().all(|simple| simple.matches(matching, element)) {
            return false;
        }
        if index == 0 {
            return true;
        }
        match combinator {
            Combinator::Child => document
                .parent_element(element)
                .is_some_and(|parent| self.matches_from(matching, parent, index - 1)),
            Combinator::Descendant => {
                let mut ancestor = document.parent_element(element);
                while let Some(node) = ancestor {
                    if self.matches_from(matching, node, index - 1) {
                        return true;
                    }
                    ancestor = document.parent_element(node);
                }
                false
            }
            Combinator::NextSibling | Combinator::SubsequentSibling => {
                let siblings = document.element_siblings(element);
                let position = siblings.iter().position(|sibling| *sibling == element).unwrap_or(0);
                let candidates = match combinator {
                    Combinator::NextSibling => &siblings[position.saturating_sub(1)..position],
                    _ => &siblings[..position],
                };
                candidates.iter().any(|sibling| self.matches_from(matching, *sibling, index - 1))
            }
        }
    }
}

impl Simple {
    /// Selectors §17 Calculating a selector's specificity.
    fn specificity(&self) -> u32 {
        match self {
            Simple::Universal | Simple::Never => 0,
            Simple::Type(_) => 1,
            Simple::Id(_) => 1 << 16,
            // `:where()` contributes nothing; `:is()` and `:not()` their most specific argument.
            Simple::Any(selectors, _) | Simple::Has(selectors) => {
                selectors.iter().map(|s| s.specificity).max().unwrap_or(0)
            }
            Simple::Scope => 0,
            _ => 1 << 8,
        }
    }

    fn matches(&self, matching: &Matching, node: NodeId) -> bool {
        let document = matching.document;
        let Some(element) = document.element(node) else {
            return false;
        };
        match self {
            Simple::Universal => true,
            Simple::Never => false,
            Simple::Type(name) => element.name == *name,
            Simple::Class(class) => element
                .attribute("class")
                .is_some_and(|value| value.split_ascii_whitespace().any(|c| c == class)),
            Simple::Id(id) => element.attribute("id") == Some(id),
            Simple::Attribute { name, operator, value, ignore_case } => {
                let Some(actual) = element.attribute(name) else {
                    return false;
                };
                let (actual, value) = match ignore_case {
                    true => (actual.to_ascii_lowercase(), value.to_ascii_lowercase()),
                    false => (actual.to_owned(), value.clone()),
                };
                match operator {
                    ' ' => true,
                    '=' => actual == value,
                    '~' => {
                        !value.is_empty()
                            && actual.split_ascii_whitespace().any(|word| word == value)
                    }
                    '|' => {
                        actual == value
                            || actual.strip_prefix(&value).is_some_and(|rest| rest.starts_with('-'))
                    }
                    '^' => !value.is_empty() && actual.starts_with(&value),
                    '$' => !value.is_empty() && actual.ends_with(&value),
                    _ => !value.is_empty() && actual.contains(&value),
                }
            }
            Simple::Any(selectors, expected) => {
                let last = |selector: &Selector| selector.compounds.len() - 1;
                selectors
                    .iter()
                    .any(|selector| selector.matches_from(matching, node, last(selector)))
                    == *expected
            }
            Simple::Has(selectors) => {
                let anchored = Matching { scope: Some(node), ..*matching };
                selectors.iter().any(|selector| {
                    // What is right of a sibling combinator is outside of the anchor.
                    let outside = selector.compounds.iter().any(|(combinator, _)| {
                        matches!(
                            combinator,
                            Combinator::NextSibling | Combinator::SubsequentSibling
                        )
                    });
                    let mut roots = vec![node];
                    if outside {
                        let siblings = document.element_siblings(node);
                        let position = siblings.iter().position(|sibling| *sibling == node);
                        roots.extend(&siblings[position.map_or(siblings.len(), |p| p + 1)..]);
                    }
                    roots.iter().any(|root| {
                        let inside = document.descendants(*root);
                        let candidates = (*root != node).then_some(*root).into_iter().chain(inside);
                        candidates.into_iter().any(|candidate| {
                            selector.matches_from(
                                &anchored,
                                candidate,
                                selector.compounds.len() - 1,
                            )
                        })
                    })
                })
            }
            Simple::Scope => matching.scope == Some(node),
            Simple::Focus => matching.state.focused == Some(node),
            // Chromium shows the focus of what takes keyboard input, however it
            // was focused; elsewhere only after the keyboard was used.
            Simple::FocusVisible => {
                matching.state.focused == Some(node)
                    && (matching.state.keyboard
                        || element.name == "textarea"
                        || (element.name == "input"
                            && !matches!(
                                element
                                    .attribute("type")
                                    .unwrap_or("")
                                    .to_ascii_lowercase()
                                    .as_str(),
                                "button"
                                    | "submit"
                                    | "reset"
                                    | "image"
                                    | "checkbox"
                                    | "radio"
                                    | "range"
                                    | "color"
                                    | "file"
                            )))
            }
            Simple::FocusWithin => matching
                .state
                .focused
                .is_some_and(|focused| document.is_inclusive_ancestor(node, focused)),
            Simple::Hover => {
                matching.state.hovered.is_some_and(|id| document.is_inclusive_ancestor(node, id))
            }
            Simple::Active => {
                matching.state.active.is_some_and(|id| document.is_inclusive_ancestor(node, id))
            }
            Simple::Target => matching.state.target == Some(node),
            Simple::Nth { a, b, of_type, from_end } => {
                let mut siblings = document.element_siblings(node);
                if *of_type {
                    siblings.retain(|sibling| document.is_element(*sibling, &element.name));
                }
                if *from_end {
                    siblings.reverse();
                }
                let Some(position) = siblings.iter().position(|sibling| *sibling == node) else {
                    return false;
                };
                // Is there an n >= 0 with a*n + b == position (1-based)?
                let offset = position as i32 + 1 - b;
                if *a == 0 { offset == 0 } else { offset % a == 0 && offset / a >= 0 }
            }
            Simple::Empty => document.node(node).children.iter().all(|child| {
                matches!(document.node(*child).data, crate::dom::NodeData::Comment(_))
            }),
            Simple::Root => document.parent_element(node).is_none(),
            Simple::Link => {
                matches!(element.name.as_str(), "a" | "area") && element.attribute("href").is_some()
            }
            Simple::Checked => {
                element.is_checked() || (element.name == "option" && element.is_selected())
            }
            Simple::Required(required) => crate::js::form::required(element) == Some(*required),
            Simple::Valid(valid) => crate::js::form::matches_validity(document, node, *valid),
            Simple::Disabled => element.attribute("disabled").is_some(),
            Simple::Enabled => {
                matches!(
                    element.name.as_str(),
                    "button" | "input" | "select" | "textarea" | "option" | "fieldset"
                ) && element.attribute("disabled").is_none()
            }
        }
    }
}

/// See [`Selector::key`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key<'a> {
    Id(&'a str),
    Class(&'a str),
    Type(&'a str),
    Any,
}

struct Parser {
    chars: Vec<char>,
    position: usize,
    pseudo_element: Option<PseudoElement>,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn skip_whitespace(&mut self) -> bool {
        let start = self.position;
        while self.peek().is_some_and(char::is_whitespace) {
            self.position += 1;
        }
        self.position > start
    }

    fn identifier(&mut self) -> Option<String> {
        let start = self.position;
        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '\\')
        {
            if self.peek() == Some('\\') {
                self.position += 1;
            }
            self.position += 1;
        }
        let identifier: String = self.chars[start..self.position.min(self.chars.len())]
            .iter()
            .filter(|c| **c != '\\')
            .collect();
        // An identifier cannot start with a digit.
        (!identifier.is_empty() && !identifier.starts_with(|c: char| c.is_ascii_digit()))
            .then_some(identifier)
    }

    /// The text up to the parenthesis that closes the one just consumed.
    fn arguments(&mut self) -> Option<String> {
        let start = self.position;
        let mut depth = 1;
        while let Some(c) = self.peek() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            self.position += 1;
            if depth == 0 {
                return Some(self.chars[start..self.position - 1].iter().collect());
            }
        }
        None
    }

    fn compound(&mut self) -> Option<Vec<Simple>> {
        let mut simples = Vec::new();
        loop {
            let simple = match self.peek() {
                Some('*') => {
                    self.position += 1;
                    Simple::Universal
                }
                Some('.') => {
                    self.position += 1;
                    Simple::Class(self.identifier()?)
                }
                Some('#') => {
                    self.position += 1;
                    Simple::Id(self.identifier()?)
                }
                Some('[') => {
                    self.position += 1;
                    self.attribute()?
                }
                Some(':') => {
                    self.position += 1;
                    self.pseudo()?
                }
                Some(c) if simples.is_empty() && (c.is_alphabetic() || c == '_' || c == '-') => {
                    Simple::Type(self.identifier()?.to_ascii_lowercase())
                }
                _ => break,
            };
            simples.push(simple);
        }
        (!simples.is_empty()).then_some(simples)
    }

    fn attribute(&mut self) -> Option<Simple> {
        let inner = {
            let start = self.position;
            while self.peek()? != ']' {
                self.position += 1;
            }
            self.position += 1;
            self.chars[start..self.position - 1].iter().collect::<String>()
        };
        let Some(equals) = inner.find('=') else {
            return Some(Simple::Attribute {
                name: inner.trim().to_ascii_lowercase(),
                operator: ' ',
                value: String::new(),
                ignore_case: false,
            });
        };
        let (name, operator) = match inner[..equals].chars().last()? {
            c @ ('~' | '|' | '^' | '$' | '*') => (&inner[..equals - 1], c),
            _ => (&inner[..equals], '='),
        };
        let mut value = inner[equals + 1..].trim();
        let ignore_case = value.ends_with(" i") || value.ends_with(" I");
        if ignore_case {
            value = value[..value.len() - 2].trim_end();
        }
        let value = value.trim_matches(['"', '\'']).to_owned();
        Some(Simple::Attribute {
            name: name.trim().to_ascii_lowercase(),
            operator,
            value,
            ignore_case,
        })
    }

    fn pseudo(&mut self) -> Option<Simple> {
        let double = self.peek() == Some(':');
        if double {
            self.position += 1;
        }
        let name = self.identifier()?.to_ascii_lowercase();
        // CSS Pseudo-Elements §2: the pseudo-elements of CSS 2 also go with one colon.
        if double || matches!(name.as_str(), "before" | "after" | "first-line" | "first-letter") {
            if self.peek() == Some('(') {
                self.position += 1;
                self.arguments()?;
            }
            // Chromium knows no pseudo-elements with the prefixes of other engines.
            if self.pseudo_element.is_some()
                || ["-moz-", "-ms-", "-o-"].iter().any(|prefix| name.starts_with(prefix))
            {
                return None;
            }
            self.pseudo_element = Some(match name.as_str() {
                "before" => PseudoElement::Before,
                "after" => PseudoElement::After,
                "marker" => PseudoElement::Marker,
                _ => PseudoElement::Other,
            });
            return Some(Simple::Universal);
        }
        let arguments = match self.peek() {
            Some('(') => {
                self.position += 1;
                Some(self.arguments()?)
            }
            _ => None,
        };
        let nth = |of_type, from_end| {
            let (a, b) = parse_nth(arguments.as_deref()?)?;
            Some(Simple::Nth { a, b, of_type, from_end })
        };
        let fixed = |a, b, of_type, from_end| Some(Simple::Nth { a, b, of_type, from_end });
        match name.as_str() {
            "is" | "where" | "not" | "matches" => {
                let selectors: Option<Vec<Selector>> = split_top_level(arguments.as_deref()?, ',')
                    .into_iter()
                    .map(Selector::parse)
                    .collect();
                let mut selectors = selectors?;
                if name == "where" {
                    selectors.iter_mut().for_each(|selector| selector.specificity = 0);
                }
                Some(Simple::Any(selectors, name != "not"))
            }
            "first-child" => fixed(0, 1, false, false),
            "last-child" => fixed(0, 1, false, true),
            "first-of-type" => fixed(0, 1, true, false),
            "last-of-type" => fixed(0, 1, true, true),
            "only-child" => {
                Some(Simple::Any(vec![Selector::parse(":first-child:last-child")?], true))
            }
            "only-of-type" => {
                Some(Simple::Any(vec![Selector::parse(":first-of-type:last-of-type")?], true))
            }
            "nth-child" => nth(false, false),
            "nth-last-child" => nth(false, true),
            "nth-of-type" => nth(true, false),
            "nth-last-of-type" => nth(true, true),
            "empty" => Some(Simple::Empty),
            "root" => Some(Simple::Root),
            "link" | "any-link" => Some(Simple::Link),
            "checked" => Some(Simple::Checked),
            "required" => Some(Simple::Required(true)),
            "optional" => Some(Simple::Required(false)),
            "valid" => Some(Simple::Valid(true)),
            "invalid" => Some(Simple::Valid(false)),
            "disabled" => Some(Simple::Disabled),
            "enabled" => Some(Simple::Enabled),
            "has" => {
                let selectors: Option<Vec<Selector>> = split_top_level(arguments.as_deref()?, ',')
                    .into_iter()
                    .map(Selector::parse_relative)
                    .collect();
                // Selectors §4.5: :has() cannot be nested.
                selectors
                    .filter(|selectors| !selectors.iter().any(Selector::uses_has))
                    .map(Simple::Has)
            }
            "focus" => Some(Simple::Focus),
            "focus-visible" => Some(Simple::FocusVisible),
            "focus-within" => Some(Simple::FocusWithin),
            "target" => Some(Simple::Target),
            "hover" => Some(Simple::Hover),
            "active" => Some(Simple::Active),
            "visited" => Some(Simple::Never),
            _ => None,
        }
    }
}

/// CSS Syntax §9 The An+B microsyntax.
fn parse_nth(arguments: &str) -> Option<(i32, i32)> {
    let text: String = arguments.to_ascii_lowercase().split_whitespace().collect();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = text.split_once('n') else {
        return Some((0, text.parse().ok()?));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        _ => a.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.strip_prefix('+').unwrap_or(b).parse().ok()? };
    Some((a, b))
}
