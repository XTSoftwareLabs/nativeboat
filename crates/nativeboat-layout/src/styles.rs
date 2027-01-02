//! Computed styles for every element of a DOM.

use crate::node_map::NodeMap;
use crate::prelude::*;

use nativeboat_css::cascade::merge_matches;
use nativeboat_css::container::QueryContainer;
use nativeboat_css::parser::{Declaration, parse_declaration_list};
use nativeboat_css::selector::{Cares, RelatedFeatures, Relations, Specificity, structure};
use nativeboat_css::types::{ContainerType, Display, Overflow};
use nativeboat_css::{
    ComputedStyle, PseudoElement, Renumbering, RuleMap, SheetRef, StyleEnvironment,
};
use nativeboat_dom::{Dom, ElementRef, Namespace, NodeId, NodeKind};

mod scrollbar;

/// SVG attributes that set the CSS property of the same name.
const PRESENTATION_ATTRIBUTES: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "marker-start",
    "marker-mid",
    "marker-end",
    "opacity",
    "clip-path",
    "color",
    "display",
    "visibility",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "text-decoration",
    "text-anchor",
    "dominant-baseline",
    "alignment-baseline",
];

/// The declarations an element's attributes imply, below author styles:
/// an SVG element's presentation attributes, the `width` and `height` of
/// an outer `<svg>` and of HTML elements that map them to their size, and
/// the presentational attributes of tables and frames.
fn presentation_hints(dom: &Dom, node: NodeId) -> Vec<Declaration> {
    let svg = dom.namespace(node) == Some(Namespace::Svg);
    let name = dom.local_name(node).unwrap_or("");
    let sized = if svg {
        name == "svg"
    } else {
        matches!(name, "img" | "video" | "iframe" | "embed" | "object")
    };
    // Table parts map their sizes too, as HTML's presentational hints do:
    // zero means no size.
    let table_part = !svg && matches!(name, "table" | "col" | "colgroup" | "td" | "th" | "tr");
    let mut hints = if svg {
        svg_presentation_hints(dom, node)
    } else {
        table_hints(dom, node, name)
            .iter()
            .chain(&direction_hint(dom, node, name))
            .chain(&frame_border_hint(dom, node, name))
            .flat_map(|hint| parse_declaration_list(hint))
            .filter(|declaration| !declaration.important)
            .collect()
    };
    if sized || table_part {
        for property in ["width", "height"] {
            let mapped = !matches!(
                (name, property),
                ("col" | "colgroup", "height") | ("tr", "width")
            );
            let Some(value) = dom
                .get_attribute(node, property)
                .map(str::trim)
                .filter(|value| mapped && !(table_part && value.parse::<f32>() == Ok(0.0)))
            else {
                continue;
            };
            let length = if value.parse::<f32>().is_ok_and(|number| number >= 0.0) {
                format!("{value}px")
            } else if value.ends_with('%') || value.ends_with("px") {
                value.to_owned()
            } else {
                continue;
            };
            hints.extend(
                parse_declaration_list(&format!("{property}: {length}"))
                    .into_iter()
                    .find(|declaration| declaration.name == property),
            );
        }
    }
    hints
}

/// The border an `<iframe>`'s `frameborder` attribute takes away, as in
/// Chromium: a value that is not a nonzero integer leaves the frame no
/// border. VS Code's webviews nest their page in a frame so marked.
fn frame_border_hint(dom: &Dom, node: NodeId, name: &str) -> Option<String> {
    if name != "iframe" {
        return None;
    }
    let value = dom
        .get_attribute(node, "frameborder")?
        .trim_matches(|c: char| c.is_ascii_whitespace());
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let nonzero = !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits.bytes().any(|byte| byte != b'0');
    (!nonzero).then(|| "border-width: 0px".to_owned())
}

/// The direction HTML's `dir` attribute gives an element, which also
/// isolates its text from the text around it. `dir="auto"`, and a `<bdi>`
/// without a direction, take the direction of their first strong
/// character.
fn direction_hint(dom: &Dom, node: NodeId, name: &str) -> Option<String> {
    let dir = dom
        .get_attribute(node, "dir")
        .map(|value| value.trim().to_ascii_lowercase());
    let direction = match dir.as_deref() {
        Some(direction @ ("ltr" | "rtl")) => direction,
        Some("auto") => auto_direction(dom, node),
        _ if name == "bdi" => auto_direction(dom, node),
        _ => return None,
    };
    let isolation = if name == "bdo" {
        "isolate-override"
    } else {
        "isolate"
    };
    Some(format!("direction: {direction}; unicode-bidi: {isolation}"))
}

/// The direction of the first strong character in an element's text,
/// leaving out text whose direction is its own: in `<bdi>` elements and in
/// elements with a `dir` attribute.
fn auto_direction(dom: &Dom, node: NodeId) -> &'static str {
    fn first(dom: &Dom, node: NodeId) -> Option<bool> {
        dom.child_nodes(node)
            .find_map(|child| match dom.kind(child) {
                NodeKind::Text(text) => crate::bidi::first_strong(text),
                NodeKind::Element(_)
                    if dom.has_attribute(child, "dir")
                        || dom.local_name(child).is_some_and(|name| {
                            matches!(name, "bdi" | "script" | "style" | "textarea")
                        }) =>
                {
                    None
                }
                NodeKind::Element(_) => first(dom, child),
                _ => None,
            })
    }
    if first(dom, node) == Some(true) {
        "rtl"
    } else {
        "ltr"
    }
}

/// HTML's "rules for parsing non-negative integers": leading digits after
/// white space, ignoring what follows them.
fn non_negative_integer(value: &str) -> Option<u32> {
    let digits: String = value
        .trim_start_matches([' ', '\t', '\n', '\x0c', '\r'])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The `cellpadding` of a cell's table: its nearest table ancestor.
fn cell_padding(dom: &Dom, cell: NodeId) -> Option<&str> {
    let table = core::iter::successors(dom.parent(cell), |node| dom.parent(*node))
        .find(|node| dom.local_name(*node) == Some("table"))?;
    dom.get_attribute(table, "cellpadding")
}

/// The declarations HTML's rendering section gives table attributes:
/// `cellspacing` and `cellpadding` (on the table's own cells), `align`,
/// `valign`, `bgcolor` and `nowrap`.
fn table_hints(dom: &Dom, node: NodeId, name: &str) -> Vec<String> {
    let attribute = |name: &str| dom.get_attribute(node, name);
    let keyword = |name: &str| attribute(name).map(|value| value.trim().to_ascii_lowercase());
    let mut hints = Vec::new();
    if name == "table" {
        if let Some(spacing) = attribute("cellspacing").and_then(non_negative_integer) {
            hints.push(format!("border-spacing: {spacing}px"));
        }
        match keyword("align").as_deref() {
            Some("left") => hints.push("float: left".to_owned()),
            Some("right") => hints.push("float: right".to_owned()),
            Some("center") => hints.push("margin-left: auto; margin-right: auto".to_owned()),
            _ => {}
        }
    }
    if matches!(name, "td" | "th") {
        if let Some(padding) = cell_padding(dom, node).and_then(non_negative_integer) {
            hints.push(format!("padding: {padding}px"));
        }
        if attribute("nowrap").is_some() {
            hints.push("white-space: nowrap".to_owned());
        }
    }
    if matches!(name, "td" | "th" | "tr" | "thead" | "tbody" | "tfoot") {
        if let Some(align @ ("left" | "right" | "center" | "justify")) = keyword("align").as_deref()
        {
            hints.push(format!("text-align: {align}"));
        }
        if let Some(valign @ ("top" | "middle" | "bottom" | "baseline")) =
            keyword("valign").as_deref()
        {
            hints.push(format!("vertical-align: {valign}"));
        }
    }
    if matches!(
        name,
        "body" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
    ) && let Some(color) = attribute("bgcolor")
    {
        hints.push(format!("background-color: {}", color.trim()));
    }
    hints
}

/// The presentation attributes of an SVG element as declarations.
fn svg_presentation_hints(dom: &Dom, node: NodeId) -> Vec<Declaration> {
    PRESENTATION_ATTRIBUTES
        .iter()
        .filter_map(|name| {
            let value = dom.get_attribute(node, name)?;
            // Lengths may be bare numbers in attributes: user units, pixels.
            let value = match *name {
                "font-size" | "letter-spacing" if value.trim().parse::<f32>().is_ok() => {
                    format!("{}px", value.trim())
                }
                _ => value.to_owned(),
            };
            parse_declaration_list(&format!("{name}: {value}"))
                .into_iter()
                .find(|declaration| declaration.name == *name && !declaration.important)
        })
        .collect()
}

/// Computed styles of the elements of a DOM.
#[derive(Debug, Clone, Default)]
pub struct Styles {
    elements: HashMap<NodeId, Rc<ComputedStyle>>,
    pseudo: HashMap<(NodeId, u8), Rc<ComputedStyle>>,
    scrollbars: NodeMap<nativeboat_ir::Scrollbars>,
    /// The rules each scroll container's scrollbar parts match.
    scrollbar_rules: NodeMap<Rc<Vec<MatchedRules>>>,
    environment: StyleEnvironment,
    retained: NodeMap<Rc<StyleKey>>,
    source_environment: StyleEnvironment,
    /// A hash of every element's selector inputs, so an unchanged
    /// document reuses all styles at once.
    selector_state: Option<u64>,
    /// Each styled element's selector context: its inputs and what
    /// selectors test of its siblings and ancestors.
    contexts: NodeMap<u64>,
    /// Each styled element's context without what selectors test of its
    /// ancestors, which [`Styles::related`] holds: an element whose
    /// ancestors changed only in features no selector its keys allow tests
    /// keeps its matches.
    keyed_contexts: NodeMap<u64>,
    /// What selectors test of each element as an ancestor: the hash
    /// [`related_state`] gives and the features.
    related: NodeMap<(u64, Rc<[Feature]>)>,
    /// The rules with `:has()` in their subject compound that each element
    /// and its pseudo-elements matched, with the state they depend on: the
    /// element's context and its parent's subtree.
    subject_relational: NodeMap<(u64, Rc<Vec<MatchedRules>>)>,
    /// The rules with `:has()` left of their subject compound that each
    /// element and its pseudo-elements matched, with the element's context.
    ancestral: NodeMap<(u64, Rc<Vec<MatchedRules>>)>,
    /// The `:has()` answers matching gave, by element and relative
    /// selector key, which the next computation checks again.
    has_answers: Vec<((NodeId, usize), bool)>,
    /// What the `:has()` answers of each element that has some depend on,
    /// as [`relative_region`] gives it: the next computation asks again
    /// only those whose region changed.
    has_regions: NodeMap<u64>,
    /// With `@container` rules, the rules each pseudo-element matched, the
    /// context and style of its element and its own style: the same rules
    /// on the same element give the same pseudo-element style.
    pseudo_matched: HashMap<(NodeId, u8), PseudoMatched>,
    /// How the last computation went: elements styled, those whose
    /// matched rules were reused and those whose computed style was, and
    /// the elements of unchanged subtrees that kept their styles wholesale.
    stats: [u32; 4],
    /// A hash of each element's flat-tree subtree, as [`flat_subtree_states`]
    /// gives it.
    flat_subtrees: NodeMap<u64>,
    /// The elements that `<use>` elements show, with their ancestors.
    use_paths: HashSet<NodeId>,
    /// The elements whose styles were changed after they were computed,
    /// as animations change them, which the next computation restyles.
    modified: HashSet<NodeId>,
    /// Whether an element names itself an anchor or is placed against one
    /// (CSS anchor positioning), which layout then resolves.
    anchoring: bool,
}

/// The rules a pseudo-element matched, its element's context (whose
/// attributes `attr()` reads) and style, and its own style.
type PseudoMatched = (
    MatchedRules,
    u64,
    Rc<ComputedStyle>,
    Option<Rc<ComputedStyle>>,
);

/// A 64-bit hash of selector inputs, compared only with the hashes it made
/// of earlier states. Each eight bytes are mixed in at once, by a
/// multiplication and a shift that change every distinct value, rather than
/// each byte by a multiplication: every restyle hashes each element's
/// attributes, whose class lists and inline styles are long.
#[derive(Clone, Copy)]
struct Mix(u64);

impl Mix {
    fn new() -> Mix {
        Mix(0xcbf2_9ce4_8422_2325)
    }

    fn word(self, word: u64) -> Mix {
        let mixed = (self.0 ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        Mix(mixed ^ (mixed >> 29))
    }

    fn bytes(self, bytes: &[u8]) -> Mix {
        let mut chunks = bytes.chunks_exact(8);
        let mut hash = self;
        for chunk in &mut chunks {
            let mut word = [0; 8];
            word.copy_from_slice(chunk);
            hash = hash.word(u64::from_le_bytes(word));
        }
        let rest = chunks.remainder();
        if rest.is_empty() {
            return hash;
        }
        // The count of the last bytes, in the byte they leave empty, tells
        // `a` from `a\0`.
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        last[7] = rest.len() as u8;
        hash.word(u64::from_le_bytes(last))
    }

    fn text(self, text: &str) -> Mix {
        self.word(text.len() as u64).bytes(text.as_bytes())
    }
}

/// Every DOM input of an element the supported selector matcher consumes:
/// its name, namespace, attributes, dynamic state and emptiness. Text
/// contents matter through emptiness and form state.
fn element_state(dom: &Dom, node: NodeId) -> u64 {
    use nativeboat_css::selector::Element;
    let element = ElementRef::new(dom, node);
    let hash = Mix::new()
        .text(element.local_name())
        .word(namespace_code(dom, node))
        .word(dom.attributes_hash(node));
    // A cell's padding hint comes from its table's attribute.
    let hash = match element.local_name() {
        "td" | "th" => hash.text(cell_padding(dom, node).unwrap_or("")),
        _ => hash,
    };
    hash.word(u64::from(element.state()))
        .word(u64::from(element.is_empty()))
        .0
}

/// What the `:has()` answers of an element depend on: the subtree of its
/// parent, which holds its descendants, its following siblings and theirs,
/// and the elements above its parent, which selectors in `:is()` may test.
/// `None` where the subtrees do not reach, as in shadow trees.
fn relative_region(
    dom: &Dom,
    anchor: NodeId,
    subtrees: &NodeMap<u64>,
    selected: &SelectorState,
    lineages: &mut NodeMap<u64>,
) -> Option<u64> {
    let scope = dom.parent_element(anchor).unwrap_or(anchor);
    let subtree = *subtrees.get(&scope)?;
    // The elements above the scope, each hashed once.
    let mut above = Vec::new();
    let mut current = dom.parent_element(scope);
    let mut lineage = loop {
        let Some(node) = current else {
            break 0;
        };
        if let Some(known) = lineages.get(&node) {
            break *known;
        }
        above.push(node);
        current = dom.parent_element(node);
    };
    for node in above.into_iter().rev() {
        lineage = Mix::new()
            .word(lineage)
            .word(u64::from(node.0))
            .word(selected.of(dom, node))
            .0;
        lineages.insert(node, lineage);
    }
    Some(Mix::new().word(subtree).word(lineage).0)
}

/// A hash of the selector inputs of each element's subtree: its own state
/// and its child elements' subtrees, in order.
fn subtree_states(dom: &Dom, root: NodeId, own: &SelectorState) -> NodeMap<u64> {
    let mut states = NodeMap::default();
    // Parents come before their children, so the reverse order has every
    // child before its parent.
    let mut order = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        order.push(node);
        let mut child = dom.first_child(node);
        while let Some(current) = child {
            if dom.is_element(current) {
                stack.push(current);
            }
            child = dom.next_sibling(current);
        }
    }
    for node in order.into_iter().rev() {
        let mut hash = Mix::new().word(own.of(dom, node));
        let mut child = dom.first_child(node);
        while let Some(current) = child {
            if let Some(state) = states.get(&current) {
                hash = hash.word(u64::from(current.0)).word(*state);
            }
            child = dom.next_sibling(current);
        }
        states.insert(node, hash.0);
    }
    states
}

fn namespace_code(dom: &Dom, node: NodeId) -> u64 {
    match dom.namespace(node) {
        None => 0,
        Some(Namespace::Html) => 1,
        Some(Namespace::Svg) => 2,
        Some(Namespace::MathMl) => 3,
    }
}

/// Copies the entry for `key` of one map into another.
/// The rules matched as `renumbering` numbers them, unless one was removed.
fn renumbered_rules(
    matched: &[(usize, Specificity)],
    renumbering: &Renumbering,
) -> Option<MatchedRules> {
    matched
        .iter()
        .map(|(rule, specificity)| Some((renumbering.renumber(*rule)?, *specificity)))
        .collect()
}

/// [`renumbered_rules`] of each list.
fn renumbered_lists(
    lists: &[MatchedRules],
    renumbering: &Renumbering,
) -> Option<Vec<MatchedRules>> {
    lists
        .iter()
        .map(|matched| renumbered_rules(matched, renumbering))
        .collect()
}

/// A style key with its rules renumbered, unless one was removed.
fn renumbered_key(key: &StyleKey, renumbering: &Renumbering) -> Option<StyleKey> {
    let pseudo = key
        .matched
        .pseudo
        .iter()
        .map(|(part, matched)| Some((*part, renumbered_rules(matched, renumbering)?)))
        .collect::<Option<Vec<_>>>()?;
    Some(StyleKey {
        parent: key.parent,
        matched: Rc::new(Matched {
            rules: renumbered_rules(&key.matched.rules, renumbering)?,
            pseudo,
            inline: key.matched.inline.clone(),
            hints: key.matched.hints.clone(),
        }),
        relational: renumbered_lists(&key.relational, renumbering)?,
        environment: key.environment,
    })
}

fn copy_entry<V: Clone>(from: &NodeMap<V>, to: &mut NodeMap<V>, key: NodeId) {
    if let Some(value) = from.get(&key) {
        to.insert(key, value.clone());
    }
}

/// A hash of the selector inputs of each element's subtree in the flat tree
/// that rendering follows, and in the tree of its own children, which
/// `:has()` tests: its own state and its child elements' subtrees, in
/// order. An element with the same subtree, context and style as last time
/// has descendants with the same styles.
fn flat_subtree_states(dom: &Dom, root: NodeId, own: &SelectorState) -> NodeMap<u64> {
    let shadows = dom.has_shadow_roots();
    let children_of = |node: NodeId| {
        let mut children = dom.flat_child_elements(node);
        if shadows {
            for child in dom.child_elements(node) {
                if !children.contains(&child) {
                    children.push(child);
                }
            }
        }
        children
    };
    let mut states: NodeMap<u64> = NodeMap::default();
    let mut children: NodeMap<Vec<NodeId>> = NodeMap::default();
    // Children before their parents; a host's child is a slot's as well.
    let mut stack = vec![root];
    while let Some(&node) = stack.last() {
        if states.contains_key(&node) {
            stack.pop();
            continue;
        }
        if !children.contains_key(&node) {
            children.insert(node, children_of(node));
        }
        let known = children.get(&node).expect("inserted above");
        let waiting: Vec<NodeId> = known
            .iter()
            .copied()
            .filter(|child| !states.contains_key(child))
            .collect();
        if !waiting.is_empty() {
            stack.extend(waiting);
            continue;
        }
        let hash = known
            .iter()
            .fold(Mix::new().word(own.of(dom, node)), |hash, child| {
                hash.word(u64::from(child.0))
                    .word(*states.get(child).expect("children come first"))
            });
        states.insert(node, hash.0);
        stack.pop();
    }
    states
}

/// The parts of an element's state that selectors test from the elements
/// related to it: a class, attribute or state that no compound on the left
/// of a combinator names changes no other element's style.
fn related_state(dom: &Dom, node: NodeId, features: &RelatedFeatures) -> u64 {
    use nativeboat_css::selector::Element;
    let element = ElementRef::new(dom, node);
    let mut hash = Mix::new()
        .text(element.local_name())
        .word(namespace_code(dom, node));
    for (name, value) in dom.attribute_list(node).iter() {
        let tested = features
            .attributes
            .iter()
            .any(|attribute| attribute.eq_ignore_ascii_case(name))
            || (features.ids && name == "id");
        if tested {
            hash = hash.text(name).text(value);
        } else if name == "class" && !features.classes.is_empty() {
            for class in value
                .split_ascii_whitespace()
                .filter(|class| features.classes.contains(*class))
            {
                hash = hash.text(class);
            }
        }
    }
    if features.states != 0 {
        // Only the states compounds this element can match test.
        let class = dom.get_attribute(node, "class").unwrap_or("");
        let classes: Vec<&str> = class.split_ascii_whitespace().collect();
        let states = features.states_of(
            element.local_name(),
            dom.get_attribute(node, "id"),
            &classes,
            &|name| dom.has_attribute(node, name),
        );
        hash = hash.word(u64::from(element.state() & states));
    }
    if features.empty {
        hash = hash.word(u64::from(element.is_empty()));
    }
    hash.0
}

/// An element's context and lineage without what selectors test of its
/// ancestors, what they test of it as one, and the subject keys of the
/// selectors that test what changed of its ancestors since the last
/// computation (`None` when nothing did).
#[derive(Debug, Clone)]
struct Keyed {
    context: u64,
    lineage: u64,
    related: u64,
    changed: Option<Rc<HashSet<u32>>>,
}

/// A feature selectors test of an element as an ancestor.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Feature {
    Class(String),
    /// A lowercased attribute name and a hash of its value.
    Attribute(String, u64),
    /// A hash of the id.
    Id(u64),
    /// One [`nativeboat_css::selector::state`] flag.
    State(u32),
    Empty,
}

/// The features `features` holds that selectors test of `node` as an
/// ancestor, as [`related_state`] hashes them, in order.
fn ancestor_features(dom: &Dom, node: NodeId, features: &RelatedFeatures) -> Vec<Feature> {
    use nativeboat_css::selector::Element;
    let element = ElementRef::new(dom, node);
    let mut found = Vec::new();
    for (name, value) in dom.attribute_list(node).iter() {
        let tested = features
            .attributes
            .iter()
            .any(|attribute| attribute.eq_ignore_ascii_case(name));
        if tested {
            found.push(Feature::Attribute(
                name.to_ascii_lowercase(),
                Mix::new().text(value).0,
            ));
        }
        if features.ids && name == "id" {
            found.push(Feature::Id(Mix::new().text(value).0));
        }
        if name == "class" && !features.classes.is_empty() {
            for class in value
                .split_ascii_whitespace()
                .filter(|class| features.classes.contains(*class))
            {
                found.push(Feature::Class(class.to_owned()));
            }
        }
    }
    if features.states != 0 {
        let class = dom.get_attribute(node, "class").unwrap_or("");
        let classes: Vec<&str> = class.split_ascii_whitespace().collect();
        let states = element.state()
            & features.states_of(
                element.local_name(),
                dom.get_attribute(node, "id"),
                &classes,
                &|name| dom.has_attribute(node, name),
            );
        for bit in 0..32 {
            if states & (1 << bit) != 0 {
                found.push(Feature::State(1 << bit));
            }
        }
    }
    if features.empty && element.is_empty() {
        found.push(Feature::Empty);
    }
    found.sort();
    found.dedup();
    found
}

/// Adds to `keys` the subject keys of the selectors that test a feature
/// one of `old` and `new` has and the other lacks.
fn changed_keys(cares: &Cares, old: &[Feature], new: &[Feature], keys: &mut HashSet<u32>) {
    let differ = old
        .iter()
        .filter(|feature| new.binary_search(feature).is_err())
        .chain(
            new.iter()
                .filter(|feature| old.binary_search(feature).is_err()),
        );
    for feature in differ {
        let caring = match feature {
            Feature::Class(name) => cares.classes.get(name),
            Feature::Attribute(name, _) => cares.attributes.get(name),
            Feature::Id(_) => Some(&cares.ids),
            Feature::State(bit) => cares.states.get(bit),
            Feature::Empty => Some(&cares.empty),
        };
        keys.extend(caring.into_iter().flatten());
    }
}

/// Whether an element has a key in `keys`, so that what changed of its
/// ancestors may change what it matches.
fn holds_key(dom: &Dom, node: NodeId, cares: &Cares, keys: &HashSet<u32>) -> bool {
    let class = dom.get_attribute(node, "class").unwrap_or("");
    let classes: Vec<&str> = class.split_ascii_whitespace().collect();
    cares.holds(
        keys,
        dom.local_name(node).unwrap_or_default(),
        dom.get_attribute(node, "id"),
        &classes,
        &|name| dom.has_attribute(node, name),
    )
}

/// The [`structure`] flags the compounds an element can match test of its
/// place among its siblings.
fn element_structure(dom: &Dom, node: NodeId, relations: &Relations) -> u16 {
    let class = dom.get_attribute(node, "class").unwrap_or("");
    let classes: Vec<&str> = class.split_ascii_whitespace().collect();
    relations.structure_of(
        dom.local_name(node).unwrap_or_default(),
        dom.get_attribute(node, "id"),
        &classes,
        &|name| dom.has_attribute(node, name),
    )
}

/// What selectors with the [`structure`] flags test of each child's place
/// among its siblings, as one word per child.
fn places(dom: &Dom, children: &[NodeId], relations: &Relations) -> Vec<u64> {
    let count = children.len();
    let types: Vec<(&str, u64)> = if relations.structure & structure::OF_TYPE != 0 {
        children
            .iter()
            .map(|child| {
                (
                    dom.local_name(*child).unwrap_or_default(),
                    namespace_code(dom, *child),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    children
        .iter()
        .enumerate()
        .map(|(index, child)| {
            // Only what the compounds this child can match test of its place.
            let flags = if relations.structure & !structure::PRECEDING == 0 {
                0
            } else {
                element_structure(dom, *child, relations)
            };
            let mut hash = Mix::new();
            let mut add = |flag: u16, value: usize| {
                if flags & flag != 0 {
                    hash = hash.word(value as u64);
                }
            };
            add(structure::FIRST, usize::from(index == 0));
            add(structure::LAST, usize::from(index + 1 == count));
            add(structure::INDEX, index);
            add(structure::INDEX_FROM_LAST, count - 1 - index);
            if let Some(kind) = types.get(index) {
                let before = types[..index].iter().filter(|other| *other == kind).count();
                let after = types[index + 1..]
                    .iter()
                    .filter(|other| *other == kind)
                    .count();
                add(structure::FIRST_OF_TYPE, usize::from(before == 0));
                add(structure::LAST_OF_TYPE, usize::from(after == 0));
                add(structure::INDEX_OF_TYPE, before);
                add(structure::INDEX_OF_TYPE_FROM_LAST, after);
            }
            hash.0
        })
        .collect()
}

/// The selector inputs of the whole document and its shadow trees, with
/// element order and parents, which sibling and relational selectors depend
/// on.
fn selector_state(dom: &Dom) -> SelectorState {
    let elements = if dom.has_shadow_roots() {
        let mut nodes = dom.shadow_including_descendants(dom.document());
        nodes.retain(|node| dom.is_element(*node));
        nodes
    } else {
        dom.get_elements_by_tag_name(dom.document(), "*")
    };
    let mut states = NodeMap::default();
    let hash = elements
        .into_iter()
        .fold(Mix::new(), |hash, node| {
            let own = element_state(dom, node);
            states.insert(node, own);
            hash.word(u64::from(node.0))
                .word(
                    dom.parent_or_host(node)
                        .map_or(u64::MAX, |parent| u64::from(parent.0)),
                )
                .word(own)
        })
        .0;
    SelectorState {
        hash,
        elements: states,
    }
}

/// What selectors read of a document, as [`Styles::selector_state_of`]
/// gives it: a hash of its elements, their places and their states, and
/// each element's own state, which a restyle reads of every element again.
#[derive(Debug)]
pub struct SelectorState {
    hash: u64,
    elements: NodeMap<u64>,
}

impl SelectorState {
    /// An element's [`element_state`], as the document was hashed.
    fn of(&self, dom: &Dom, node: NodeId) -> u64 {
        self.elements
            .get(&node)
            .copied()
            .unwrap_or_else(|| element_state(dom, node))
    }
}

/// What selectors test of the place of each element a slot shows among
/// its own siblings, the host's children, which are not the slot's.
fn slotted_places(dom: &Dom, children: &[NodeId], relations: &Relations) -> Vec<u64> {
    children
        .iter()
        .map(|child| {
            let siblings = dom
                .parent(*child)
                .map(|parent| dom.child_elements(parent))
                .unwrap_or_default();
            let index = siblings.iter().position(|sibling| sibling == child);
            index.map_or(0, |index| places(dom, &siblings, relations)[index])
        })
        .collect()
}

/// Selector results are refreshed even when computed values can be retained.
type MatchedRules = Vec<(usize, Specificity)>;

/// What an element's style depends on in its selector context: the rules
/// without `:has()` it and its pseudo-elements match, and its own
/// declarations.
#[derive(Debug, PartialEq)]
struct Matched {
    rules: MatchedRules,
    pseudo: Vec<(u8, MatchedRules)>,
    inline: Vec<Declaration>,
    hints: Vec<Declaration>,
}

#[derive(Debug)]
struct StyleKey {
    parent: Option<NodeId>,
    matched: Rc<Matched>,
    /// The rules with `:has()` the element and then each of its
    /// pseudo-elements match, which descendants change.
    relational: Vec<MatchedRules>,
    environment: StyleEnvironment,
}

impl PartialEq for StyleKey {
    fn eq(&self, other: &StyleKey) -> bool {
        self.parent == other.parent
            && self.environment == other.environment
            && self.relational == other.relational
            && (Rc::ptr_eq(&self.matched, &other.matched) || self.matched == other.matched)
    }
}

/// The rules the scrollbar parts of an element match, in each state and
/// direction scrollbars are drawn in.
fn scrollbar_rules(element: &ElementRef<'_>, rules: &RuleMap<'_>) -> Vec<MatchedRules> {
    use nativeboat_css::selector::state::{ACTIVE, HORIZONTAL, HOVER, VERTICAL};
    let mut matched = Vec::new();
    for part in [
        PseudoElement::Scrollbar,
        PseudoElement::ScrollbarTrack,
        PseudoElement::ScrollbarThumb,
        PseudoElement::ScrollbarCorner,
    ] {
        for axis in [0, HORIZONTAL, VERTICAL] {
            for flags in [0, HOVER, HOVER | ACTIVE] {
                matched.push(rules.matching(element, Some((&part, axis | flags))));
            }
        }
    }
    matched
}

fn pseudo_key(pseudo: &PseudoElement) -> u8 {
    match pseudo {
        PseudoElement::Before => 0,
        PseudoElement::After => 1,
        PseudoElement::Marker => 3,
        _ => 2,
    }
}

/// Computes an element's own style.
fn element_style(
    dom: &Dom,
    rules: &RuleMap<'_>,
    node: NodeId,
    parent: Option<&ComputedStyle>,
    environment: &StyleEnvironment,
) -> ComputedStyle {
    let inline = dom.inline_style(node).declarations();
    let hints = presentation_hints(dom, node);
    rules.compute_style(
        &ElementRef::new(dom, node),
        &hints,
        &inline,
        parent,
        environment,
    )
}

/// The elements `<use>` elements show, with their ancestors: they are
/// styled even inside hidden elements.
fn shown_by_use(dom: &Dom) -> (HashSet<NodeId>, HashSet<NodeId>) {
    let targets: HashSet<NodeId> = dom
        .get_elements_by_tag_name(dom.document(), "use")
        .into_iter()
        .filter_map(|element| {
            let href = dom
                .get_attribute(element, "href")
                .or_else(|| dom.get_attribute(element, "xlink:href"))?;
            dom.get_element_by_id(dom.document(), href.strip_prefix('#')?)
        })
        .collect();
    let paths = targets
        .iter()
        .flat_map(|target| core::iter::successors(Some(*target), |node| dom.parent_element(*node)))
        .collect();
    (targets, paths)
}

impl Styles {
    /// Computes the style of every element that is rendered. Descendants of
    /// `display: none` elements are left out, except what `<use>` elements
    /// show; [`Styles::style_of`] computes their styles when asked.
    pub fn compute(dom: &Dom, sheets: &[SheetRef<'_>], environment: &StyleEnvironment) -> Styles {
        Self::compute_reusing(dom, sheets, environment, None)
    }

    /// Retains computed values whose selector matches, declarations, inherited
    /// style and environment are unchanged. The caller must supply previous
    /// styles only when the ordered stylesheet contents are unchanged.
    pub fn compute_reusing(
        dom: &Dom,
        sheets: &[SheetRef<'_>],
        environment: &StyleEnvironment,
        previous: Option<&Styles>,
    ) -> Styles {
        Self::compute_from(dom, sheets, None, environment, previous, None, None)
    }

    /// Whether these styles still hold for a document in an environment:
    /// nothing a selector or style reads has changed since, as when only
    /// text changed. `state` is the document's selector state, as
    /// [`Styles::selector_state_of`] gives it.
    pub fn reusable(
        &self,
        dom: &Dom,
        state: &SelectorState,
        environment: &StyleEnvironment,
    ) -> bool {
        self.source_environment == *environment
            && dom.document_element().is_some()
            && self.selector_state == Some(state.hash)
    }

    /// These styles for the rules of `rules`, which follow from the rules
    /// they were computed with as `renumbering` says: what elements matched
    /// renumbered, so that the next computation keeps it. Elements that
    /// matched a removed rule, or that an added rule may style, are matched
    /// again.
    pub fn renumbered(&self, dom: &Dom, rules: &RuleMap<'_>, renumbering: &Renumbering) -> Styles {
        let mut styles = self.clone();
        // The document may be as it was: its styles are not.
        styles.selector_state = None;
        let mut again: HashSet<NodeId> = HashSet::new();
        let added = renumbering.added();
        if !added.is_empty() {
            for node in self.elements.keys() {
                if rules.may_style(&ElementRef::new(dom, *node), added.clone()) {
                    again.insert(*node);
                }
            }
        }
        styles.retained.clear();
        for (node, key) in &self.retained {
            match renumbered_key(key, renumbering) {
                Some(key) if !again.contains(node) => {
                    styles.retained.insert(*node, Rc::new(key));
                }
                _ => {
                    again.insert(*node);
                }
            }
        }
        styles.scrollbar_rules.clear();
        for (node, lists) in &self.scrollbar_rules {
            if let Some(lists) = renumbered_lists(lists, renumbering) {
                styles.scrollbar_rules.insert(*node, Rc::new(lists));
            }
        }
        styles.subject_relational.clear();
        styles.ancestral.clear();
        for (node, (key, lists)) in &self.subject_relational {
            if let Some(lists) = renumbered_lists(lists, renumbering) {
                styles
                    .subject_relational
                    .insert(*node, (*key, Rc::new(lists)));
            }
        }
        for (node, (context, lists)) in &self.ancestral {
            if let Some(lists) = renumbered_lists(lists, renumbering) {
                styles.ancestral.insert(*node, (*context, Rc::new(lists)));
            }
        }
        styles.pseudo_matched.clear();
        for (slot, (matched, context, owner, computed)) in &self.pseudo_matched {
            if let Some(matched) = renumbered_rules(matched, renumbering) {
                styles
                    .pseudo_matched
                    .insert(*slot, (matched, *context, owner.clone(), computed.clone()));
            }
        }
        for node in &again {
            // Matched again, so neither what they matched nor their
            // scrollbars' rules hold; the elements above them are
            // restyled rather than kept wholesale.
            styles.scrollbar_rules.remove(node);
            styles.modified.insert(*node);
        }
        styles
    }

    /// A hash of what selectors read of a document: the elements, their
    /// places and their states. A caller that restyles after asking
    /// whether styles still hold computes it once for both.
    pub fn selector_state_of(dom: &Dom) -> SelectorState {
        selector_state(dom)
    }

    /// [`Styles::compute_reusing`] with the rules of the style sheets
    /// already indexed for the environment's media, as a caller that keeps
    /// the index between restyles has them.
    pub fn compute_with_rules(
        dom: &Dom,
        rules: &RuleMap<'_>,
        environment: &StyleEnvironment,
        previous: Option<&Styles>,
        state: Option<&SelectorState>,
    ) -> Styles {
        Self::compute_from(dom, &[], Some(rules), environment, previous, None, state)
    }

    /// [`Styles::compute_with_rules`] for pages whose style sheets use
    /// container query units: `containers` gives the content box size each
    /// element last laid out at, which query containers pass to their
    /// descendants.
    pub fn compute_with_containers(
        dom: &Dom,
        rules: &RuleMap<'_>,
        environment: &StyleEnvironment,
        previous: Option<&Styles>,
        containers: &dyn Fn(NodeId) -> Option<(f32, f32)>,
        state: Option<&SelectorState>,
    ) -> Styles {
        Self::compute_from(
            dom,
            &[],
            Some(rules),
            environment,
            previous,
            Some(containers),
            state,
        )
    }

    fn compute_from(
        dom: &Dom,
        sheets: &[SheetRef<'_>],
        indexed: Option<&RuleMap<'_>>,
        environment: &StyleEnvironment,
        previous: Option<&Styles>,
        containers: Option<&dyn Fn(NodeId) -> Option<(f32, f32)>>,
        state: Option<&SelectorState>,
    ) -> Styles {
        let mut styles = Styles {
            environment: *environment,
            source_environment: *environment,
            ..Styles::default()
        };
        let Some(root) = dom.document_element() else {
            return styles;
        };
        let computed;
        let selected = match state {
            Some(state) => state,
            None => {
                computed = selector_state(dom);
                &computed
            }
        };
        let state = selected.hash;
        // Previous results hold for the same sheets, which the caller
        // checks, and the same environment.
        let previous = previous.filter(|previous| previous.source_environment == *environment);
        // Query containers that moved restyle their descendants.
        let sizes_hold = |previous: &Styles| {
            containers.is_none_or(|containers| {
                previous.elements.iter().all(|(node, style)| {
                    style.container_type == ContainerType::Normal
                        || containers(*node).is_none_or(|(width, height)| {
                            style.query_size.is_some_and(|(known_width, known_height)| {
                                known_width == width
                                    && (style.container_type != ContainerType::Size
                                        || known_height == height)
                            })
                        })
                })
            })
        };
        if let Some(previous) = previous
            .filter(|previous| previous.selector_state == Some(state) && sizes_hold(previous))
        {
            return previous.clone();
        }
        let containers = containers.unwrap_or(&|_| None);
        styles.selector_state = Some(state);
        styles.flat_subtrees = flat_subtree_states(dom, root, selected);
        let built;
        let rules = match indexed {
            Some(rules) => rules,
            None => {
                built = RuleMap::new(sheets, &environment.media);
                &built
            }
        };
        let with_pseudo = rules.has_pseudo_elements();
        let relations = rules.relations();
        // An element in the same selector context matches the same rules
        // without `:has()`: its context covers its own inputs and what
        // selectors test of its siblings, its ancestors and theirs, which
        // its parent's lineage holds. Rules with `:has()` are matched every
        // time.
        let relational = rules.is_relational();
        // Rules in `@container` rules depend on query containers' sizes,
        // so they too are matched every time.
        let conditional = rules.has_container_queries();
        // What the relative selectors of a `:has()` in a rule's subject
        // compound test lies in the element's parent's subtree: an element
        // whose context and parent subtree are unchanged matches the same of
        // those rules.
        let subtrees = if relational {
            subtree_states(dom, root, selected)
        } else {
            NodeMap::default()
        };
        let (targets, paths) = shown_by_use(dom);
        let mut environment = *environment;
        // Elements with their parent's style, whether they are inside an
        // element a `<use>` shows, their context and their lineage, and
        // whether a `:has()` answer above them may have changed.
        // And whether the query containers above it are as they were.
        // And its context and lineage without what selectors test of its
        // ancestors, with the subject keys of the selectors that test what
        // changed of them.
        type Pending = (
            NodeId,
            Option<Rc<ComputedStyle>>,
            bool,
            u64,
            u64,
            bool,
            bool,
            Keyed,
        );
        let root_related = related_state(dom, root, &relations.ancestors);
        let mut pending: Vec<Pending> = vec![(
            root,
            None,
            false,
            Mix::new()
                .word(u64::from(root.0))
                .word(selected.of(dom, root))
                .0,
            Mix::new().word(u64::from(root.0)).word(root_related).0,
            false,
            true,
            Keyed {
                context: Mix::new()
                    .word(u64::from(root.0))
                    .word(selected.of(dom, root))
                    .0,
                lineage: Mix::new().word(u64::from(root.0)).0,
                related: root_related,
                changed: None,
            },
        )];
        // The DOM does not change while it is styled: each element's
        // `:has()` answers serve every rule and descendant that asks.
        let answers = nativeboat_dom::RelationalCache::default();
        // Where a `:has()` answer changed: the last computation's answers
        // are asked again, and under the parent of an element whose answer
        // changed, rules with `:has()` left of their subject compound are
        // matched again. Elsewhere an element in the same context matches
        // the same; the answers serve the matching below.
        let mut stale_scopes: HashSet<NodeId> = HashSet::new();
        let mut lineages = NodeMap::default();
        if relational && let Some(previous) = previous {
            for ((anchor, key), known) in &previous.has_answers {
                // Answers of selectors these rules do not hold, as of style
                // sheets parsed again, hold for nothing: all is matched again.
                if !rules.knows_relative(*key) {
                    pending[0].5 = true;
                    continue;
                }
                // An element no longer in the document is asked nothing.
                if !dom.is_connected(*anchor) {
                    continue;
                }
                // Where nothing the answer depends on changed, it stands.
                let region = relative_region(dom, *anchor, &subtrees, selected, &mut lineages);
                if region.is_some() && previous.has_regions.get(anchor) == region.as_ref() {
                    answers.remember((*anchor, *key), *known);
                    continue;
                }
                let element = ElementRef::new(dom, *anchor).remembering(&answers);
                // SAFETY: the rules hold the selector the key names, whose
                // style sheet they keep alive.
                let answer = unsafe { nativeboat_css::selector::has_relative_key(&element, *key) };
                if answer != *known {
                    stale_scopes.insert(dom.parent_element(*anchor).unwrap_or(*anchor));
                }
            }
        }
        // Elements above a changed `:has()` answer or a query container
        // with a new size restyle their subtrees.
        let mut unsettled: HashSet<NodeId> = HashSet::new();
        if let Some(previous) = previous {
            let mut mark = |node: NodeId| {
                let mut current = Some(node);
                while let Some(node) = current {
                    if !unsettled.insert(node) {
                        break;
                    }
                    current = dom.flat_parent_element(node);
                }
            };
            for scope in stale_scopes.iter().chain(&previous.modified) {
                mark(*scope);
            }
            for (node, style) in &previous.elements {
                let resized = style.container_type != ContainerType::Normal
                    && containers(*node).is_some_and(|(width, height)| {
                        style.query_size.is_none_or(|(known_width, known_height)| {
                            known_width != width
                                || (style.container_type == ContainerType::Size
                                    && known_height != height)
                        })
                    });
                if resized {
                    mark(*node);
                }
            }
        }
        while let Some((node, parent, shown, context, lineage, stale, above, keyed)) = pending.pop()
        {
            let element = ElementRef::new(dom, node).remembering(&answers);
            let fields = matches!(dom.local_name(node), Some("input" | "textarea"));
            // List items and summaries show markers that `::marker` styles.
            let marked = matches!(dom.local_name(node), Some("li" | "summary"));
            let parts: Vec<_> = [
                Some(PseudoElement::Before),
                Some(PseudoElement::After),
                fields.then_some(PseudoElement::Placeholder),
                marked.then_some(PseudoElement::Marker),
            ]
            .into_iter()
            .flatten()
            .filter(|_| with_pseudo)
            .collect();
            // What selectors test of this element as an ancestor, and the
            // keys of the selectors that test what changed of it or above it.
            let previous_related = previous.and_then(|previous| previous.related.get(&node));
            let features = match previous_related {
                Some((hash, features)) if *hash == keyed.related => features.clone(),
                _ => Rc::from(ancestor_features(dom, node, &relations.ancestors)),
            };
            let below = match previous_related {
                Some((hash, _)) if *hash == keyed.related => keyed.changed.clone(),
                Some((_, old)) => {
                    let mut keys = keyed.changed.as_deref().cloned().unwrap_or_default();
                    changed_keys(&relations.cares, old, &features, &mut keys);
                    Some(Rc::new(keys))
                }
                // Nothing is known of how a new element changed: the empty
                // key stands for every element.
                None => Some(Rc::new(HashSet::from([0]))),
            };
            styles.related.insert(node, (keyed.related, features));
            styles.keyed_contexts.insert(node, keyed.context);
            let same_context =
                previous.is_some_and(|previous| previous.contexts.get(&node) == Some(&context));
            // An element whose own inputs and places are as they were, and
            // whose ancestors changed only in what no selector it could match
            // tests, matches the same.
            let unchanged = previous.filter(|previous| {
                same_context
                    || (previous.keyed_contexts.get(&node) == Some(&keyed.context)
                        && keyed
                            .changed
                            .as_ref()
                            .is_none_or(|keys| !holds_key(dom, node, &relations.cares, keys)))
            });
            styles.stats[0] += 1;
            styles.stats[1] += u32::from(unchanged.is_some());
            let matched = unchanged
                .and_then(|previous| previous.retained.get(&node))
                .map(|key| key.matched.clone())
                .unwrap_or_else(|| {
                    Rc::new(Matched {
                        rules: rules.matching_local(&element, None),
                        pseudo: parts
                            .iter()
                            .map(|part| {
                                let matched = rules.matching_local(&element, Some((part, 0)));
                                (pseudo_key(part), matched)
                            })
                            .collect(),
                        inline: dom.inline_style(node).declarations(),
                        hints: presentation_hints(dom, node),
                    })
                });
            styles.contexts.insert(node, context);
            let relational = if relational || conditional {
                let container =
                    |name: Option<&str>| Self::query_container(dom, &styles.elements, node, name);
                let places: Vec<Option<&PseudoElement>> = core::iter::once(None)
                    .chain(parts.iter().map(Some))
                    .collect();
                // Elements of shadow trees, which the subtrees leave out,
                // match every time.
                let around = dom.parent_element(node).unwrap_or(node);
                let key = subtrees
                    .get(&around)
                    .map(|subtree| Mix::new().word(context).word(*subtree).0);
                // The lists are shared: copying them is counting a reference.
                let subject: Rc<Vec<MatchedRules>> = key
                    .and_then(|key| {
                        previous
                            .and_then(|previous| previous.subject_relational.get(&node))
                            .filter(|(known, matched)| {
                                *known == key && matched.len() == places.len()
                            })
                            .map(|(_, matched)| matched.clone())
                    })
                    .unwrap_or_else(|| {
                        Rc::new(
                            places
                                .iter()
                                .map(|part| {
                                    rules.matching_subject_relational(
                                        &element,
                                        part.map(|part| (part, 0)),
                                    )
                                })
                                .collect(),
                        )
                    });
                if let Some(key) = key {
                    styles
                        .subject_relational
                        .insert(node, (key, subject.clone()));
                }
                let ancestral: Rc<Vec<MatchedRules>> = previous
                    .filter(|_| !stale)
                    .and_then(|previous| previous.ancestral.get(&node))
                    .filter(|(known, matched)| *known == context && matched.len() == places.len())
                    .map(|(_, matched)| matched.clone())
                    .unwrap_or_else(|| {
                        Rc::new(
                            places
                                .iter()
                                .map(|part| {
                                    rules.matching_ancestral(&element, part.map(|part| (part, 0)))
                                })
                                .collect(),
                        )
                    });
                let relational = subject
                    .iter()
                    .zip(ancestral.iter())
                    .zip(places)
                    .map(|((subject, ancestral), part)| {
                        let pseudo = part.map(|part| (part, 0));
                        let relational = merge_matches(ancestral, subject);
                        // Pseudo-elements query their element too, once its
                        // style is known, below.
                        if !conditional || part.is_some() {
                            return relational;
                        }
                        let conditional = rules.matching_conditional(&element, pseudo, &container);
                        merge_matches(&relational, &conditional)
                    })
                    .collect();
                styles.ancestral.insert(node, (context, ancestral));
                relational
            } else {
                Vec::new()
            };
            let key = StyleKey {
                parent: dom.flat_parent_element(node),
                matched,
                relational,
                environment,
            };
            // A parent style that changed in nothing its children take from
            // it keeps their styles, unless one inherits explicitly.
            let inherited = parent.as_ref().is_none_or(|parent| {
                previous
                    .and_then(|previous| key.parent.and_then(|id| previous.get(id)))
                    .is_some_and(|old| {
                        Rc::ptr_eq(old, parent)
                            || (old.inherits_same(parent)
                                && previous
                                    .and_then(|previous| previous.get(node))
                                    .is_some_and(|own| !own.inherits_explicitly))
                    })
            });
            let retained = previous.filter(|previous| {
                inherited && previous.retained.get(&node).is_some_and(|old| **old == key)
            });
            styles.stats[2] += u32::from(retained.is_some());
            let style = retained
                .and_then(|previous| previous.get(node))
                .cloned()
                .unwrap_or_else(|| {
                    let matched = merge_matches(
                        &key.matched.rules,
                        key.relational.first().map_or(&[], Vec::as_slice),
                    );
                    Rc::new(rules.compute_matched_style(
                        &element,
                        &matched,
                        &key.matched.hints,
                        &key.matched.inline,
                        parent.as_deref(),
                        &environment,
                    ))
                });
            // A query container gives its descendants its own size, as
            // last laid out; a new size restyles them.
            let style = match (style.container_type, containers(node)) {
                (ContainerType::Normal, _) | (_, None) => style,
                (kind, Some((width, height))) => {
                    let height = if kind == ContainerType::Size {
                        height
                    } else {
                        parent
                            .as_ref()
                            .and_then(|parent| parent.query_size)
                            .map_or(environment.media.height as f32, |(_, height)| height)
                    };
                    if style.query_size == Some((width, height)) {
                        style
                    } else {
                        Rc::new(ComputedStyle {
                            query_size: Some((width, height)),
                            ..(*style).clone()
                        })
                    }
                }
            };
            let key = Rc::new(key);
            styles.retained.insert(node, key.clone());
            if node == root {
                environment.root_font_size = style.font_size.0;
                styles.environment = environment;
            }
            if with_pseudo {
                for (index, pseudo) in parts.into_iter().enumerate() {
                    let computed = if conditional {
                        // A pseudo-element's query container may be its own
                        // element, whose size can change while its style
                        // keeps its key, so these are matched every time.
                        let container = |name: Option<&str>| {
                            let own = style.container_type != ContainerType::Normal
                                && name.is_none_or(|name| {
                                    style.container_name.0.iter().any(|known| known == name)
                                });
                            if own {
                                return Some(style.query_size.map_or_else(
                                    QueryContainer::default,
                                    |(width, height)| {
                                        QueryContainer {
                                            width: Some(width),
                                            height: (style.container_type == ContainerType::Size)
                                                .then_some(height),
                                        }
                                    },
                                ));
                            }
                            Self::query_container(dom, &styles.elements, node, name)
                        };
                        let part = Some((&pseudo, 0));
                        // The rules outside `@container` rules the element
                        // matched for it hold; only those in them are matched
                        // again.
                        let local = key
                            .matched
                            .pseudo
                            .iter()
                            .find(|(known, _)| *known == pseudo_key(&pseudo))
                            .map(|(_, matched)| matched.clone())
                            .unwrap_or_else(|| rules.matching_local(&element, part));
                        let relational =
                            key.relational.get(index + 1).map_or(&[][..], Vec::as_slice);
                        let matched = merge_matches(
                            &merge_matches(&local, relational),
                            &rules.matching_conditional(&element, part, &container),
                        );
                        let slot = (node, pseudo_key(&pseudo));
                        let known = previous
                            .and_then(|previous| previous.pseudo_matched.get(&slot))
                            .filter(|(rules, known, owner, _)| {
                                *rules == matched && *known == context && Rc::ptr_eq(owner, &style)
                            })
                            .map(|(_, _, _, computed)| computed.clone());
                        let computed = known.unwrap_or_else(|| {
                            rules
                                .compute_pseudo_style_matched(
                                    &element,
                                    &pseudo,
                                    &matched,
                                    &style,
                                    &environment,
                                )
                                .map(Rc::new)
                        });
                        styles
                            .pseudo_matched
                            .insert(slot, (matched, context, style.clone(), computed.clone()));
                        computed
                    } else if let Some(previous) = retained {
                        previous.pseudo(node, &pseudo).cloned()
                    } else {
                        rules
                            .compute_pseudo_style(&element, &pseudo, &style, &environment)
                            .map(Rc::new)
                    };
                    if let Some(computed) = computed {
                        styles.pseudo.insert((node, pseudo_key(&pseudo)), computed);
                    }
                }
            }
            if (with_pseudo
                || style.scrollbar_width != nativeboat_css::types::ScrollbarWidth::Auto
                || style.scrollbar_color.0.is_some())
                && (node == root
                    || [style.overflow_x, style.overflow_y]
                        .iter()
                        .any(|overflow| matches!(overflow, Overflow::Auto | Overflow::Scroll)))
            {
                // Only boxes that may show scrollbars style them: boxes with
                // `overflow: hidden`, as table cells often are, never do.
                // An element with the same style whose scrollbar parts match
                // the same rules keeps its scrollbars.
                let matched = unchanged
                    .and_then(|previous| previous.scrollbar_rules.get(&node).cloned())
                    .unwrap_or_else(|| Rc::new(scrollbar_rules(&element, rules)));
                let scrollbars = match retained {
                    Some(previous) if previous.scrollbar_rules.get(&node) == Some(&matched) => {
                        previous.scrollbars.get(&node).cloned()
                    }
                    _ => scrollbar::compute(&element, rules, &style, &environment, node == root),
                };
                styles.scrollbar_rules.insert(node, matched);
                if let Some(scrollbars) = scrollbars {
                    styles.scrollbars.insert(node, scrollbars);
                }
            }
            let stale = stale || stale_scopes.contains(&node);
            // An element that kept its style and context, whose subtree is
            // as it was, keeps its descendants' styles: what they match and
            // inherit lies in its context, its subtree and its style.
            let old = previous.and_then(|previous| previous.get(node));
            let kept = old.is_some_and(|old| Rc::ptr_eq(old, &style));
            if let Some(previous) = previous.filter(|previous| {
                above
                    && kept
                    && same_context
                    && !stale
                    && !shown
                    && !targets.contains(&node)
                    && !paths.contains(&node)
                    && !previous.use_paths.contains(&node)
                    && !unsettled.contains(&node)
                    && styles
                        .flat_subtrees
                        .get(&node)
                        .is_some_and(|hash| previous.flat_subtrees.get(&node) == Some(hash))
            }) {
                styles.stats[3] += styles.keep_subtree(dom, previous, node);
                styles.anchoring |=
                    !style.anchoring.names.0.is_empty() || style.anchoring.anchored();
                styles.elements.insert(node, style);
                continue;
            }
            // Descendants query the containers above them.
            let above = above
                && old.is_some_and(|old| {
                    old.container_type == style.container_type
                        && old.container_name == style.container_name
                        && old.query_size == style.query_size
                });
            let shown = shown || targets.contains(&node);
            let rendered = shown || style.display != Display::None;
            // Rendering follows the flat tree: a host's shadow tree, and
            // the elements a slot shows.
            let children = dom.flat_child_elements(node);
            let slot = dom.is_assigning_slot(node);
            let places = if slot {
                slotted_places(dom, &children, relations)
            } else {
                places(dom, &children, relations)
            };
            // A child's context holds what selectors test of its siblings:
            // its place among them, and the siblings before it when
            // compounds left of `+` or `~` test them; an element inserted
            // among them changes no other child's context otherwise. The
            // elements a slot shows have the host's children as siblings,
            // all of which their contexts hold.
            // The keyed lineage follows the same words without what
            // selectors test of the ancestors.
            let mut preceding = Mix::new().word(lineage);
            let mut keyed_preceding = Mix::new().word(keyed.lineage);
            if slot {
                for sibling in children
                    .first()
                    .and_then(|child| dom.parent(*child))
                    .map(|host| dom.child_elements(host))
                    .unwrap_or_default()
                {
                    let state = related_state(dom, sibling, &relations.siblings);
                    preceding = preceding.word(u64::from(sibling.0)).word(state);
                    keyed_preceding = keyed_preceding.word(u64::from(sibling.0)).word(state);
                }
            }
            let mut contexts = Vec::with_capacity(children.len());
            // A child that can match no compound right of `+` or `~` has no
            // siblings before it in its context.
            let alone = Mix::new().word(lineage);
            let keyed_alone = Mix::new().word(keyed.lineage);
            for (child, place) in children.into_iter().zip(places) {
                let after = slot
                    || (relations.structure & structure::PRECEDING != 0
                        && element_structure(dom, child, relations) & structure::PRECEDING != 0);
                let (within, keyed_within) = if after {
                    (preceding, keyed_preceding)
                } else {
                    (alone, keyed_alone)
                };
                let within = within.word(u64::from(child.0)).word(place);
                let keyed_within = keyed_within.word(u64::from(child.0)).word(place);
                if rendered || paths.contains(&child) {
                    let own = selected.of(dom, child);
                    let related = related_state(dom, child, &relations.ancestors);
                    let context = within.word(own).0;
                    let lineage = within.word(related).0;
                    let keyed = Keyed {
                        context: keyed_within.word(own).0,
                        lineage: keyed_within.0,
                        related,
                        changed: below.clone(),
                    };
                    contexts.push((child, context, lineage, keyed));
                }
                if relations.structure & structure::PRECEDING != 0 {
                    let state = related_state(dom, child, &relations.siblings);
                    preceding = preceding.word(state).word(place);
                    keyed_preceding = keyed_preceding.word(state).word(place);
                }
            }
            for (child, context, lineage, keyed) in contexts.into_iter().rev() {
                pending.push((
                    child,
                    Some(style.clone()),
                    shown,
                    context,
                    lineage,
                    stale,
                    above,
                    keyed,
                ));
            }
            styles.anchoring |= !style.anchoring.names.0.is_empty() || style.anchoring.anchored();
            styles.elements.insert(node, style);
        }
        // The answers asked again and those matching asked for, with what
        // they depend on.
        if relational {
            styles.has_answers = answers.entries();
            for ((anchor, _), _) in &styles.has_answers {
                if styles.has_regions.contains_key(anchor) {
                    continue;
                }
                if let Some(region) =
                    relative_region(dom, *anchor, &subtrees, selected, &mut lineages)
                {
                    styles.has_regions.insert(*anchor, region);
                }
            }
        }
        styles.use_paths = paths;
        styles
    }

    /// Copies the styles of `node`'s descendants that `previous` styled,
    /// with what the next computation reuses of them. The number copied.
    fn keep_subtree(&mut self, dom: &Dom, previous: &Styles, node: NodeId) -> u32 {
        let mut count = 0;
        let mut pending = dom.flat_child_elements(node);
        while let Some(child) = pending.pop() {
            let Some(style) = previous.elements.get(&child) else {
                continue;
            };
            count += 1;
            self.anchoring |= !style.anchoring.names.0.is_empty() || style.anchoring.anchored();
            self.elements.insert(child, style.clone());
            copy_entry(&previous.contexts, &mut self.contexts, child);
            copy_entry(&previous.keyed_contexts, &mut self.keyed_contexts, child);
            copy_entry(&previous.related, &mut self.related, child);
            copy_entry(&previous.retained, &mut self.retained, child);
            copy_entry(
                &previous.subject_relational,
                &mut self.subject_relational,
                child,
            );
            copy_entry(&previous.ancestral, &mut self.ancestral, child);
            copy_entry(&previous.scrollbar_rules, &mut self.scrollbar_rules, child);
            copy_entry(&previous.scrollbars, &mut self.scrollbars, child);
            // Its pseudo-elements' entries, found at once.
            for (slot, pseudo) in previous.pseudo.range((child, 0)..=(child, u8::MAX)) {
                self.pseudo.insert(*slot, pseudo.clone());
            }
            for (slot, matched) in previous.pseudo_matched.range((child, 0)..=(child, u8::MAX)) {
                self.pseudo_matched.insert(*slot, matched.clone());
            }
            pending.extend(dom.flat_child_elements(child));
        }
        count
    }

    /// The size of an element's nearest query container with a name, or of
    /// any query container for `None`, among its ancestors in the flat tree,
    /// whose styles are computed: its width, and its height when its
    /// `container-type` is `size`. A container not laid out yet has neither.
    fn query_container(
        dom: &Dom,
        styles: &HashMap<NodeId, Rc<ComputedStyle>>,
        node: NodeId,
        name: Option<&str>,
    ) -> Option<QueryContainer> {
        let mut ancestor = dom.flat_parent_element(node);
        while let Some(id) = ancestor {
            if let Some(style) = styles.get(&id)
                && style.container_type != ContainerType::Normal
                && name.is_none_or(|name| style.container_name.0.iter().any(|own| own == name))
            {
                return Some(match style.query_size {
                    Some((width, height)) => QueryContainer {
                        width: Some(width),
                        height: (style.container_type == ContainerType::Size).then_some(height),
                    },
                    None => QueryContainer::default(),
                });
            }
            ancestor = dom.flat_parent_element(id);
        }
        None
    }

    /// The style of an element, computed on demand for one inside a hidden
    /// element from the same style sheets; `None` for an element outside
    /// the document.
    pub fn style_of(
        &self,
        dom: &Dom,
        sheets: &[SheetRef<'_>],
        node: NodeId,
    ) -> Option<Rc<ComputedStyle>> {
        let mut unstyled = Vec::new();
        let mut current = node;
        let styled = loop {
            if let Some(style) = self.elements.get(&current) {
                break style.clone();
            }
            unstyled.push(current);
            current = dom.flat_parent_element(current)?;
        };
        if unstyled.is_empty() {
            return Some(styled);
        }
        let rules = RuleMap::new(sheets, &self.environment.media);
        Some(unstyled.into_iter().rev().fold(styled, |parent, element| {
            Rc::new(element_style(
                dom,
                &rules,
                element,
                Some(&parent),
                &self.environment,
            ))
        }))
    }

    /// The computed style of an element.
    pub fn get(&self, node: NodeId) -> Option<&Rc<ComputedStyle>> {
        self.elements.get(&node)
    }

    /// Iterates over the computed element styles.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &ComputedStyle)> {
        self.elements
            .iter()
            .map(|(node, style)| (*node, style.as_ref()))
    }

    /// Changes a presentation style without changing snapshots that share it.
    pub fn get_mut(&mut self, node: NodeId) -> Option<&mut ComputedStyle> {
        let style = self.elements.get_mut(&node)?;
        self.selector_state = None;
        self.retained.remove(&node);
        self.modified.insert(node);
        Some(Rc::make_mut(style))
    }

    /// The style of an element (slot 0) or of its `::before` (1),
    /// `::after` (2) or `::placeholder` (3) pseudo-element, as animations
    /// address them.
    pub fn target(&self, (node, slot): (NodeId, u8)) -> Option<&Rc<ComputedStyle>> {
        match slot {
            0 => self.elements.get(&node),
            slot => self.pseudo.get(&(node, slot - 1)),
        }
    }

    /// Changes the presentation style of a [`Styles::target`].
    pub fn target_mut(&mut self, (node, slot): (NodeId, u8)) -> Option<&mut ComputedStyle> {
        if slot == 0 {
            return self.get_mut(node);
        }
        let style = self.pseudo.get_mut(&(node, slot - 1))?;
        Some(Rc::make_mut(style))
    }

    /// Every element's and pseudo-element's style, by [`Styles::target`].
    pub fn targets(&self) -> impl Iterator<Item = ((NodeId, u8), &ComputedStyle)> {
        self.elements
            .iter()
            .map(|(node, style)| ((*node, 0), style.as_ref()))
            .chain(
                self.pseudo
                    .iter()
                    .map(|((node, key), style)| ((*node, key + 1), style.as_ref())),
            )
    }

    /// The pseudo-element a [`Styles::target`] slot names, as events name
    /// it, or an empty string for the element.
    pub fn target_pseudo(slot: u8) -> &'static str {
        match slot {
            0 => "",
            1 => "::before",
            2 => "::after",
            _ => "::placeholder",
        }
    }

    /// A pseudo-element's style as `getComputedStyle` gives it: the style of
    /// one that generates a box, or one computed from the rules, which
    /// styles even pseudo-elements without content.
    pub fn script_pseudo(
        &self,
        dom: &Dom,
        rules: &RuleMap<'_>,
        node: NodeId,
        pseudo: &PseudoElement,
    ) -> Option<Rc<ComputedStyle>> {
        if let Some(style) = self.pseudo(node, pseudo) {
            return Some(style.clone());
        }
        let element = self.get(node)?;
        Some(Rc::new(rules.resolve_pseudo_style(
            &ElementRef::new(dom, node),
            pseudo,
            element,
            &self.environment,
        )))
    }

    /// The computed style of a `::before`, `::after` or `::placeholder` pseudo-element.
    pub fn pseudo(&self, node: NodeId, pseudo: &PseudoElement) -> Option<&Rc<ComputedStyle>> {
        self.pseudo.get(&(node, pseudo_key(pseudo)))
    }

    /// The environment the styles were computed in, with the root font size.
    pub fn environment(&self) -> &StyleEnvironment {
        &self.environment
    }

    /// The author-styled scrollbars of a viewport or scroll container.
    pub fn scrollbars(&self, node: NodeId) -> Option<&nativeboat_ir::Scrollbars> {
        self.scrollbars.get(&node)
    }

    /// Elements styled by the computation that made these styles, those
    /// whose matched rules and those whose computed styles were reused, and
    /// the elements of unchanged subtrees that kept their styles.
    pub fn stats(&self) -> [u32; 4] {
        self.stats
    }

    /// The elements whose selector context changed since `previous` while
    /// their parent's did not, each with how many elements in the unbroken
    /// run of changes below it changed, itself included, most first: what
    /// made a computation match elements again. New elements count as
    /// changed.
    pub fn context_changes(&self, dom: &Dom, previous: &Styles) -> Vec<(NodeId, usize)> {
        let changed: HashSet<NodeId> = self
            .contexts
            .iter()
            .filter(|(node, context)| previous.contexts.get(node) != Some(*context))
            .map(|(node, _)| *node)
            .collect();
        let mut counts: HashMap<NodeId, usize> = HashMap::new();
        for node in &changed {
            let mut top = *node;
            while let Some(parent) = dom
                .flat_parent_element(top)
                .filter(|parent| changed.contains(parent))
            {
                top = parent;
            }
            *counts.entry(top).or_default() += 1;
        }
        let mut roots: Vec<(NodeId, usize)> = counts.into_iter().collect();
        roots.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        roots
    }

    /// Whether an element names itself an anchor or is placed against one.
    pub fn uses_anchors(&self) -> bool {
        self.anchoring
    }

    /// The number of styled elements.
    pub fn len(&self) -> usize {
        self.elements.len()
    }

    /// Whether no element is styled.
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }
}

#[cfg(test)]
mod tests;
