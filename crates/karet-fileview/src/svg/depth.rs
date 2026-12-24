//! How deep the parser and the renderer recurse into a document, measured without
//! recursing.
//!
//! Both follow a document down through nested elements and, wherever one is painted,
//! clipped, masked, filtered or marked by another, into that one too. The parser limits
//! only the nesting, so a long chain of references overflows the stack, which aborts.
//!
//! [`measure`] counts the levels along the deepest such path. It never counts fewer than
//! there are, but may count more: where the exact answer depends on how the parser
//! reads a style sheet or breaks a cycle of references, it takes the worst case.
//!
//! The parser also recurses along a CSS selector. That is no deeper level of the
//! document, but takes stack on top of one, so a long selector counts as some.

use std::collections::HashMap;
use std::collections::HashSet;

use resvg::usvg::roxmltree::Document;
use resvg::usvg::roxmltree::Node;
use resvg::usvg::roxmltree::ParsingOptions;

/// The elements converted where they are referred to, not where they stand. The parser
/// breaks every cycle among them, so each is entered at most once along a path.
const RESOURCES: [&str; 5] = ["clipPath", "filter", "marker", "mask", "pattern"];

/// The most levels the parser lets one tree nest once each `use` is replaced by what it
/// refers to, however its `use` elements refer to each other.
const MAX_EXPANDED: u32 = 1024;

/// How many times an element's likeness is held against a selector, before every rule
/// counts for the likenesses left. A sheet of thousands of rules for thousands of elements
/// stays far below it; it bounds the time and memory one made to exhaust them takes.
const MAX_TESTS: usize = 1_000_000;

/// How many steps along a selector take no more stack than a level may. One part of it
/// takes about 330 bytes in a build without optimization.
const STEPS_PER_LEVEL: u32 = 32;

/// How many steps a comment inside a selector counts for: about 2.6 KiB, and as much for
/// the space before it.
const COMMENT_STEPS: u32 = 16;

/// How many levels deep `source` is, or `None` if it is not well-formed XML.
pub(super) fn measure(source: &str) -> Option<u32> {
    // As usvg parses it.
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(source, options).ok()?;
    let rules = style_rules(&document);
    let steps = rules.iter().map(|rule| rule.steps).max();
    let depth = References::read(&document, &rules).depth();
    Some(depth.saturating_add(steps.unwrap_or_default() / STEPS_PER_LEVEL))
}

/// An edge of a graph: whatever goes `from` one node `to` the other goes at most `levels`
/// deeper on the way.
#[derive(Clone, Copy)]
struct Edge {
    from: usize,
    to: usize,
    levels: u32,
}

/// What refers to what in a document.
///
/// The nodes of its graphs are numbered: first the XML nodes, by their own ids; then,
/// for each of those, its *scope*, which leads to all that it and its ancestors refer to
/// and what is inside it may inherit; then [`Self::context`]; and then, in the order met,
/// every `id` referred to or given, every style rule, and every likeness that some rules
/// match, which leads to those: elements alike share one.
struct References<'a> {
    xml_nodes: usize,
    ids: HashMap<&'a str, usize>,
    nodes: usize,
    /// From each element to its children, and to what stands in for its content: the
    /// target of a `use` or an `feImage`, or the template of a pattern or a filter.
    nesting: Vec<Edge>,
    /// From each element to what its attributes refer to and to its likeness, and on
    /// from there through the style rules.
    references: Vec<(usize, usize)>,
    /// Each element's parent.
    parents: Vec<(usize, usize)>,
    /// The elements that inherit from where they stand, not from where they are used.
    detached: HashSet<usize>,
    resources: Vec<usize>,
    patterns: Vec<usize>,
}

impl<'a> References<'a> {
    /// The node leading to all that `context-fill` or `context-stroke` may stand for.
    fn context(&self) -> usize {
        2 * self.xml_nodes
    }

    fn scope(&self, node: usize) -> usize {
        self.xml_nodes + node
    }

    fn add_node(&mut self) -> usize {
        self.nodes += 1;
        self.nodes - 1
    }

    /// The node leading to every element with this `id`: which one counts where several
    /// have it depends on what refers to it.
    fn id(&mut self, id: &'a str) -> usize {
        if let Some(&node) = self.ids.get(id) {
            return node;
        }
        let node = self.add_node();
        self.ids.insert(id, node);
        node
    }

    /// Add what the property values in `text` refer to, as references of node `from`.
    fn refer(&mut self, from: usize, text: &'a str) {
        for id in url_ids(text) {
            let to = self.id(id);
            self.references.push((from, to));
        }
        if text.contains("context-") {
            self.references.push((from, self.context()));
        }
    }

    fn read(document: &'a Document<'_>, rules: &'a [Rule]) -> Self {
        let xml_nodes = document.descendants().count();
        let mut this = Self {
            xml_nodes,
            ids: HashMap::new(),
            nodes: 2 * xml_nodes + 1,
            nesting: Vec::new(),
            references: Vec::new(),
            parents: Vec::new(),
            detached: HashSet::new(),
            resources: Vec::new(),
            patterns: Vec::new(),
        };
        let mut styles = Vec::new();
        for rule in rules {
            let node = this.add_node();
            let before = this.references.len();
            this.refer(node, &rule.declarations);
            if this.references.len() > before {
                styles.push((rule, node));
            }
        }
        let every_rule = this.add_node();
        for &(_, style) in &styles {
            this.references.push((every_rule, style));
        }
        let mut styles = Styles::new(&styles, every_rule);
        let mut likenesses = HashMap::new();
        let mut given = Vec::new();
        let mut drawn_by_filters = HashSet::new();
        for element in document.descendants().filter(Node::is_element) {
            let node = element.id().get_usize();
            let tag = element.tag_name().name();
            if let Some(parent) = element.parent() {
                let parent = parent.id().get_usize();
                this.parents.push((node, parent));
                this.nest(parent, node, 1);
            }
            if RESOURCES.contains(&tag) {
                this.resources.push(node);
                this.detached.insert(node);
            }
            if tag == "pattern" {
                this.patterns.push(node);
            }
            for attribute in element.attributes() {
                let value = attribute.value();
                match attribute.name() {
                    "id" => given.push((this.id(value), node)),
                    "href" if matches!(tag, "use" | "feImage" | "pattern" | "filter") => {
                        let Some(target) = value.trim_ascii_start().strip_prefix('#') else {
                            continue;
                        };
                        let target = target.split(' ').next().unwrap_or_default();
                        let target = this.id(target);
                        this.nest(node, target, 1);
                        if tag == "feImage" {
                            drawn_by_filters.insert(target);
                        }
                    },
                    "clip-path" | "fill" | "filter" | "marker-end" | "marker-mid"
                    | "marker-start" | "mask" | "stroke" | "style" => this.refer(node, value),
                    _ => {},
                }
            }
            let shared = *likenesses
                .entry(styles.likeness(element))
                .or_insert_with_key(|likeness| {
                    let matching = styles.matching(likeness);
                    (!matching.is_empty()).then(|| {
                        let shared = this.add_node();
                        let matching = matching.into_iter().map(|style| (shared, style));
                        this.references.extend(matching);
                        shared
                    })
                });
            this.references.extend(shared.map(|shared| (node, shared)));
        }
        for (id, element) in given {
            this.nest(id, element, 0);
            if drawn_by_filters.contains(&id) {
                this.detached.insert(element);
            }
        }
        this
    }

    fn nest(&mut self, from: usize, to: usize, levels: u32) {
        self.nesting.push(Edge { from, to, levels });
    }

    /// The levels along the deepest path from the root.
    fn depth(self) -> u32 {
        // How far below each element its content goes, following no reference.
        let heights = deepest(&self.nesting, self.nodes, |members| {
            MAX_EXPANDED.saturating_add(count(members))
        });
        // A reference may be followed from the element that makes it or, inherited, from
        // any below. Going through a style rule is no level.
        let height = |node: usize| {
            let own = u32::from(node < self.xml_nodes);
            heights[node].saturating_add(own)
        };

        let mut edges = self.nesting.clone();
        let mut lead = |from, to, levels| edges.push(Edge { from, to, levels });
        for &(from, to) in &self.references {
            lead(from, to, height(from));
            if from < self.xml_nodes {
                lead(self.scope(from), to, 0);
            }
        }
        for &(node, parent) in &self.parents {
            lead(self.scope(node), self.scope(parent), 0);
            if self.detached.contains(&node) {
                lead(node, self.scope(parent), height(node));
            }
        }
        for &pattern in &self.patterns {
            lead(self.context(), pattern, 0);
        }

        let resources: HashSet<usize> = self.resources.iter().copied().collect();
        let depths = deepest(&edges, self.nodes, |members| {
            // Each resource is entered once at most, whatever the way in.
            let mut way_in = 0;
            let mut once_each = 0_u32;
            for member in members {
                way_in = height(*member).max(way_in);
                if resources.contains(member) {
                    once_each = once_each.saturating_add(height(*member));
                }
            }
            // `context-fill` leads only to a pattern converted earlier, and each one is
            // converted once; between two of them all the resources may come again.
            if members.contains(&self.context()) {
                once_each = once_each.saturating_mul(count(&self.patterns).saturating_add(1));
            }
            way_in.saturating_add(once_each)
        });
        depths.first().copied().unwrap_or_default()
    }
}

fn count<T>(items: &[T]) -> u32 {
    u32::try_from(items.len()).unwrap_or(u32::MAX)
}

/// The most levels along any path from each of `nodes` nodes. `within` says how many
/// there may be among the nodes of a cycle, given all the nodes that reach each other
/// through it.
///
/// This is Tarjan's algorithm, which finishes a set of such nodes only after everything
/// that it leads to, with the call stack spelled out.
fn deepest(edges: &[Edge], nodes: usize, within: impl Fn(&[usize]) -> u32) -> Vec<u32> {
    // The edges from node `n` are `sorted[starts[n]..starts[n + 1]]`.
    let mut sorted = edges.to_vec();
    sorted.sort_unstable_by_key(|edge| edge.from);
    let mut starts = vec![0; nodes + 1];
    for edge in &sorted {
        starts[edge.from + 1] += 1;
    }
    for node in 0..nodes {
        starts[node + 1] += starts[node];
    }

    let mut depths = vec![0_u32; nodes];
    let mut finished = vec![false; nodes];
    // When each node was met, counting from 1, and the earliest one still open that it
    // is known to lead back to.
    let mut met = vec![0_usize; nodes];
    let mut earliest = vec![0_usize; nodes];
    let mut clock = 0;
    let mut open = Vec::new();
    for root in 0..nodes {
        if met[root] != 0 {
            continue;
        }
        let mut calls = vec![(root, starts[root])];
        while let Some((node, next)) = calls.last_mut() {
            let node = *node;
            if met[node] == 0 {
                clock += 1;
                met[node] = clock;
                earliest[node] = clock;
                open.push(node);
            }
            if *next < starts[node + 1] {
                let to = sorted[*next].to;
                *next += 1;
                if met[to] == 0 {
                    calls.push((to, starts[to]));
                } else if !finished[to] {
                    earliest[node] = earliest[node].min(met[to]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(caller, _)) = calls.last() {
                earliest[caller] = earliest[caller].min(earliest[node]);
            }
            if earliest[node] != met[node] {
                continue;
            }
            let first = open.iter().rposition(|&member| member == node);
            let members = open.split_off(first.unwrap_or_default());
            let mut beyond = 0;
            let mut cyclic = members.len() > 1;
            for &member in &members {
                for edge in &sorted[starts[member]..starts[member + 1]] {
                    if finished[edge.to] {
                        beyond = beyond.max(edge.levels.saturating_add(depths[edge.to]));
                    }
                    cyclic |= edge.to == member;
                }
            }
            if cyclic {
                beyond = beyond.saturating_add(within(&members));
            }
            for member in members {
                depths[member] = beyond;
                finished[member] = true;
            }
        }
    }
    depths
}

/// The ids in every `url(#id)` in `text`, in all the spellings the parser takes.
fn url_ids(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("url").filter_map(|(at, url)| {
        let link = text[at + url.len()..].trim_ascii_start();
        let link = link.strip_prefix('(')?.trim_ascii_start();
        let quote = link.chars().next().filter(|c| matches!(c, '"' | '\''));
        match quote {
            Some(quote) => {
                let link = link[1..].trim_ascii_start().strip_prefix('#')?;
                Some(link.split(quote).next()?.trim_end())
            },
            None => link.strip_prefix('#')?.split([' ', ')']).next(),
        }
    })
}

/// A rule of a style sheet: the declarations, and which elements they may be for.
struct Rule {
    selectors: Vec<Selector>,
    /// How many the longest selector takes to read or match, at most.
    steps: u32,
    declarations: String,
}

/// Something an element may have and a selector may ask for: a `tag`, `class` or `id`, and
/// its name.
type Trait<'a> = (&'static str, &'a str);

/// What an element needs for a selector to match it, all of it; there may be more to it.
#[derive(Default)]
struct Selector {
    needs: Vec<(&'static str, String)>,
}

impl Selector {
    fn read(text: &str) -> Self {
        let mut selector = Self::default();
        // Attribute selectors and functions, no selector at all, or one that the parser
        // ends early, at a slash.
        if text.contains(['[', '(', '"', '\'', '@', '/']) {
            return selector;
        }
        // The last part says what the element itself is like, the others what is around.
        let own = text
            .trim_ascii()
            .rsplit([' ', '\t', '\n', '\r', '\x0C', '>', '+'])
            .next()
            .unwrap_or_default();
        // Up to a pseudo-class.
        let own = own.split(':').next().unwrap_or_default();
        let tag = own.split(['.', '#']).next().unwrap_or_default();
        if !matches!(tag, "" | "*") {
            selector.needs.push(("tag", tag.to_owned()));
        }
        for (at, kind) in own.match_indices(['.', '#']) {
            let name = own[at + 1..].split(['.', '#']).next().unwrap_or_default();
            let kind = if kind == "." { "class" } else { "id" };
            selector.needs.push((kind, name.to_owned()));
        }
        selector
    }

    fn needs(&self) -> impl DoubleEndedIterator<Item = Trait<'_>> {
        self.needs.iter().map(|(kind, name)| (*kind, name.as_str()))
    }
}

/// The selectors of the style rules, and the node of the rule each belongs to.
struct Styles<'a> {
    /// By the last thing each needs, usually the rarest; by `None` those for any element.
    selectors: HashMap<Option<Trait<'a>>, Vec<(&'a Selector, usize)>>,
    /// All that any selector needs.
    needed: HashSet<Trait<'a>>,
    /// The node leading to every rule.
    every_rule: usize,
    tests_left: usize,
}

impl<'a> Styles<'a> {
    fn new(rules: &[(&'a Rule, usize)], every_rule: usize) -> Self {
        let mut selectors: HashMap<_, Vec<_>> = HashMap::new();
        let mut needed = HashSet::new();
        for &(rule, node) in rules {
            for selector in &rule.selectors {
                needed.extend(selector.needs());
                let of_need = selectors.entry(selector.needs().next_back()).or_default();
                of_need.push((selector, node));
            }
        }
        Self {
            selectors,
            needed,
            every_rule,
            tests_left: MAX_TESTS,
        }
    }

    /// All that the selectors can tell about `element`, sorted.
    fn likeness<'d>(&self, element: Node<'d, '_>) -> Vec<Trait<'d>> {
        let mut likeness = vec![("tag", element.tag_name().name())];
        for attribute in element.attributes() {
            match attribute.name() {
                "class" => {
                    likeness.extend(attribute.value().split(' ').map(|name| ("class", name)));
                },
                "id" => likeness.push(("id", attribute.value())),
                _ => {},
            }
        }
        likeness.retain(|own| self.needed.contains(own));
        likeness.sort_unstable();
        likeness.dedup();
        likeness
    }

    /// The nodes leading to the rules for elements of this `likeness`.
    fn matching(&mut self, likeness: &[Trait<'_>]) -> Vec<usize> {
        let mut matching = Vec::new();
        for need in likeness.iter().copied().map(Some).chain([None]) {
            for (selector, rule) in self.selectors.get(&need).into_iter().flatten() {
                let tests = selector.needs.len().max(1);
                let Some(left) = self.tests_left.checked_sub(tests) else {
                    self.tests_left = 0;
                    return vec![self.every_rule];
                };
                self.tests_left = left;
                if selector
                    .needs()
                    .all(|need| likeness.binary_search(&need).is_ok())
                {
                    matching.push(*rule);
                }
            }
        }
        matching
    }
}

/// The rules of the document's style sheets.
fn style_rules(document: &Document<'_>) -> Vec<Rule> {
    let mut rules = Vec::new();
    for style in document.descendants() {
        if style.tag_name().name() != "style" {
            continue;
        }
        // Comments have a text too, but the parser joins what is around them.
        let texts = style.children().filter(Node::is_text);
        let sheet: String = texts.filter_map(|child| child.text()).collect();
        match plain_rules(&sheet) {
            Some(plain) => rules.extend(plain),
            // Whatever it says may be for any element.
            None => rules.push(Rule {
                selectors: vec![Selector::default()],
                steps: steps(&sheet),
                declarations: sheet,
            }),
        }
    }
    rules
}

/// The rules of `sheet`, or `None` where telling them apart takes a real parser: braces
/// nest, or some may be part of a comment, a string or a URL.
fn plain_rules(sheet: &str) -> Option<Vec<Rule>> {
    if sheet.contains("/*") || sheet.contains('\\') {
        return None;
    }
    let mut rules = Vec::new();
    let mut rest = sheet;
    while let Some((selectors, after)) = rest.split_once('{') {
        let (declarations, after) = after.split_once('}').unwrap_or((after, ""));
        rest = after;
        // Statements such as `@import` end without a block, at the first semicolon even
        // if it is in a string. Without a name the parser takes the rest for a selector.
        let mut selectors = selectors.trim_ascii_start();
        while let Some((_, after)) = selectors
            .strip_prefix('@')
            .filter(|statement| statement.starts_with(|c: char| c.is_ascii_alphabetic()))
            .and_then(|statement| statement.split_once(';'))
        {
            selectors = after.trim_ascii_start();
        }
        if !closed(selectors) || !closed(declarations) {
            return None;
        }
        // A comma in a string or an argument does not end a selector.
        let longest = if selectors.contains(['"', '\'', '(']) {
            steps(selectors)
        } else {
            selectors.split(',').map(steps).max().unwrap_or_default()
        };
        rules.push(Rule {
            selectors: selectors.split(',').map(Selector::read).collect(),
            steps: longest,
            declarations: declarations.to_owned(),
        });
    }
    Some(rules)
}

/// The most calls deep the parser goes along any selector in `text`: one for each part,
/// which something always separates from the one before it, and those for each comment.
fn steps(text: &str) -> u32 {
    let between = |c: char| c.is_ascii_whitespace() || matches!(c, '>' | '+');
    let parts = text.split(between).filter(|part| !part.is_empty()).count();
    let comments = text.matches("/*").count();
    let count = |steps| u32::try_from(steps).unwrap_or(u32::MAX);
    count(comments)
        .saturating_mul(COMMENT_STEPS)
        .saturating_add(count(parts))
}

/// Whether the parser, reading `text` up to the brace after it, takes that brace for one:
/// no other is in `text`, and every string and every function's argument ends there. An
/// argument ends at the first closing parenthesis, and a quote in it opens no string.
fn closed(text: &str) -> bool {
    if text.contains(['{', '}']) {
        return false;
    }
    let mut rest = text;
    while let Some((at, opening)) = rest.char_indices().find(|(_, c)| "('\"".contains(*c)) {
        let closing = if opening == '(' { ')' } else { opening };
        let Some((_, after)) = rest[at + 1..].split_once(closing) else {
            return false;
        };
        rest = after;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#
        )
    }

    fn levels(body: &str) -> u32 {
        measure(&document(body)).unwrap_or_default()
    }

    /// `body` repeated for each link of a chain, with `@` its number and `~` the number
    /// of the one before it, and a square that uses the last link by `last`.
    fn chain(length: usize, body: &str, last: &str) -> String {
        let link = |text: &str, link: usize| {
            text.replace('@', &link.to_string())
                .replace('~', &link.wrapping_sub(1).to_string())
        };
        let links: String = (0..length).map(|at| link(body, at)).collect();
        links + &link(last, length - 1)
    }

    #[test]
    fn nesting_counts_a_level_for_each_element() {
        assert_eq!(levels(""), 1);
        assert_eq!(levels("<rect/>"), 2);
        assert_eq!(levels("<g><rect/><g/></g><g/>"), 3);
        // Text, whose nesting the parser does not limit, as anything else.
        assert_eq!(levels("<text>a<tspan>b<tspan>c</tspan></tspan></text>"), 4);
    }

    #[test]
    fn only_xml_has_a_depth() {
        for source in ["", "plain text", "<svg", "<svg></g></svg>"] {
            assert_eq!(measure(source), None, "{source}");
        }
        // Entities are part of the document, as they are to the parser.
        let entity = r#"<!DOCTYPE svg [<!ENTITY e "<g><g/></g>">]><svg>&e;</svg>"#;
        assert_eq!(measure(entity), Some(3));
    }

    /// Every way for one element to be drawn with another: link `@` with link `~`.
    #[test]
    fn every_kind_of_reference_is_followed() {
        const PATH: &str = r#"<path d="M0 0L9 9 0 9""#;
        let fill = r#"<rect fill="url(#x@)"/>"#;
        let pattern =
            |attributes: &str| format!(r#"<pattern id="x@"><rect {attributes}/></pattern>"#);
        let links = [
            (pattern(r#"fill="url(#x~)""#), fill),
            (pattern(r#"stroke="url( '#x~' ) red""#), fill),
            (pattern(r#"style="opacity:.5;fill:url(#x~)""#), fill),
            (r#"<pattern id="x@"><g fill="url(#x~)"><rect/></g></pattern>"#.into(), fill),
            // Inherited from around the pattern, which is drawn as if it stood there.
            (r#"<g fill="url(#x~)"><g><pattern id="x@"><rect/></pattern></g></g>"#.into(), fill),
            // From a template.
            (
                r##"<pattern id="t@"><rect fill="url(#x~)"/></pattern><pattern id="x@" href="#t@"/>"##.into(),
                fill,
            ),
            // Through a `use`, by what it refers to and by what that inherits from it.
            (
                r##"<symbol id="s@"><rect fill="url(#x~)"/></symbol><pattern id="x@"><use xlink:href=" #s@ "/></pattern>"##.into(),
                fill,
            ),
            (
                r##"<rect id="r"/><pattern id="x@"><use href="#r" fill="url(#x~)"/></pattern>"##.into(),
                fill,
            ),
            (r#"<mask id="x@" mask="url(#x~)"><rect/></mask>"#.into(), r#"<rect mask="url(#x@)"/>"#),
            (r#"<mask id="x@"><rect mask="url(#x~)"/></mask>"#.into(), r#"<rect mask="url(#x@)"/>"#),
            (
                r#"<clipPath id="x@" clip-path="url(#x~)"><rect/></clipPath>"#.into(),
                r#"<rect clip-path="url(#x@)"/>"#,
            ),
            (
                format!(r#"<marker id="x@">{PATH} style="marker:url(#x~)"/></marker>"#),
                r#"<path marker-mid="url(#x@)"/>"#,
            ),
            (
                format!(r#"<marker id="x@">{PATH} marker-end="url(#x~)"/></marker>"#),
                r#"<path marker-start="url(#x@)"/>"#,
            ),
            // `feImage` draws an element with what it inherits where it stands.
            (
                r##"<filter id="x@"><feImage href="#r@"/></filter><rect id="r@" filter="blur(1) url (#x~)"/>"##.into(),
                r#"<rect filter="url(#x@)"/>"#,
            ),
            (
                r##"<g fill="url(#x~)"><rect id="r@"/></g><filter id="f@"><feImage href="#r@"/></filter><pattern id="x@"><rect filter="url(#f@)"/></pattern>"##.into(),
                fill,
            ),
            // Style sheets, told apart and not.
            (
                r##"<style>rect, g &gt; .c@:hover { fill: url("#x~") }</style><pattern id="x@"><path class="a c@"/></pattern>"##.into(),
                fill,
            ),
            (
                r#"<style>/* } */ .c@{fill:url(#x~)}</style><pattern id="x@"><rect class="c@"/></pattern>"#.into(),
                fill,
            ),
        ];
        for (body, last) in links {
            let few = levels(&chain(3, &body, last));
            assert!((6..70).contains(&few), "{few}: {body}");
            let many = levels(&chain(1000, &body, last));
            assert!(many >= 2000, "{many}: {body}");
        }
    }

    #[test]
    fn the_context_paint_of_nested_uses_chains_their_patterns() {
        // Each pattern is converted where the `use` around has the one before for its fill.
        let nested = |depth: usize| {
            let patterns: String = (0..depth)
                .map(|at| {
                    format!(
                        r#"<pattern id="p{at}"><g><g><g><rect fill="context-fill"/></g></g></g></pattern>"#
                    )
                })
                .collect();
            let symbols: String = (0..depth)
                .map(|at| {
                    let inner = at + 1;
                    format!(
                        r##"<symbol id="s{at}"><use href="#s{inner}" fill="url(#p{at})"/></symbol>"##
                    )
                })
                .collect();
            levels(&format!(r##"{patterns}{symbols}<use href="#s0"/>"##))
        };
        assert!(nested(100) >= 100 * 5 + 200);
    }

    #[test]
    fn a_cycle_counts_each_of_its_elements_and_no_more() {
        let own = r#"<pattern id="p"><rect fill="url(#p)"/></pattern><rect fill="url(#p)"/>"#;
        assert!((4..20).contains(&levels(own)), "{}", levels(own));
        let around = r#"<g fill="url(#p)"><pattern id="p"><rect/></pattern><rect/></g>"#;
        assert!((4..20).contains(&levels(around)), "{}", levels(around));
        // Whatever link the parser cuts, a path may go through all the others.
        let ring = chain(
            1000,
            r#"<mask id="x@"><rect mask="url(#x~)"/></mask>"#,
            &format!(
                r#"<mask id="x{}"><rect mask="url(#x@)"/></mask>"#,
                usize::MAX
            ),
        );
        assert!((2000..5000).contains(&levels(&ring)), "{}", levels(&ring));
        // The parser limits how often it goes round a cycle of `use`.
        let uses = r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##;
        assert!((1024..1100).contains(&levels(uses)), "{}", levels(uses));
    }

    #[test]
    fn many_references_side_by_side_are_not_deep() {
        let clips = chain(
            3000,
            r#"<clipPath id="x@"><rect class="a"/></clipPath><g class="c@" clip-path="url(#x@)"><rect/></g>"#,
            "",
        );
        assert!(levels(&clips) < 10);
        // As drawing programs export them.
        let styled = clips.replacen(
            "<clipPath",
            &format!(
                "<style>@import url(x.css);.a{{fill:none;}}{}</style><clipPath",
                (0..100)
                    .map(|at| format!(".c{at}{{clip-path:url(#x{at});}}"))
                    .collect::<String>()
            ),
            1,
        );
        assert!(levels(&styled) < 10);
    }

    /// How many references are kept for `body`.
    fn references(body: &str) -> usize {
        let source = document(body);
        Document::parse(&source).map_or(0, |document| {
            References::read(&document, &style_rules(&document))
                .references
                .len()
        })
    }

    #[test]
    fn elements_alike_share_the_rules_that_match_them() {
        let rules = ".a{fill:url(#p)}rect{fill:url(#p)}".repeat(1000);
        let elements = r#"<g class="b a"/><rect id="@"/>"#;
        let body = chain(5000, elements, "");
        let kept = references(&format!("<style>{rules}</style>{body}"));
        // For each rule its own, one from its likeness and one from all rules.
        assert!((10_000..20_000).contains(&kept), "{kept}");
    }

    #[test]
    fn past_a_bound_every_rule_counts_for_an_element() {
        // Each element is unlike the others, and has the class of every rule but one.
        let rules = chain(1100, ".a.z@{fill:url(#none)}.a{fill:url(#none)}", "");
        let elements = chain(1100, r#"<g class="a z@"/>"#, "");
        let last = r#"<pattern id="p"><g><g><g/></g></g></pattern><path class="last"/>"#;
        let levels_with = |rules: &str| {
            let body = format!("<style>{rules}.last{{fill:url(#p)}}</style>{elements}{last}");
            assert!(references(&body) < MAX_TESTS + 20_000);
            levels(&body)
        };
        // The pattern is followed whether its rule was tested or not.
        assert_eq!(levels_with(""), 7);
        assert_eq!(levels_with(&rules), 7);
    }

    #[test]
    fn a_long_selector_counts_as_levels() {
        let styled = |selectors: &str| levels(&format!("<style>{selectors}{{x:y}}</style>"));
        let short = styled(".a, g &gt; .b");
        assert_eq!(short, 2);
        for combinator in [" ", "+", " &gt; ", "\n+\t"] {
            let selector = format!("a{}", format!("{combinator}b").repeat(3200));
            assert_eq!(styled(&selector), short + 100, "{combinator:?}");
        }
        // Many are not long, unless the commas between them may be part of one.
        assert_eq!(styled(&format!("a{}", ", b".repeat(3200))), short);
        assert!(styled(&format!("a{}", " [a=',']".repeat(3200))) >= short + 100);
        assert!(styled(&format!("a{} b", "/**/".repeat(200))) >= short + 100);
    }

    #[test]
    fn a_style_sheet_is_told_apart_only_where_that_is_certain() {
        let count = |sheet: &str| plain_rules(sheet).map(|rules| rules.len());
        assert_eq!(count(".a{fill:red}.b , c{}"), Some(2));
        assert_eq!(count("@import 'x'; @import 'y'; .a{fill:red"), Some(1));
        assert_eq!(count(".a{x:url('a)');y:\"it's\"}.b{}"), None);
        assert_eq!(count(".a{x:url('a');y:\"it's\"}.b{}"), Some(2));
        for sheet in [
            ".a{x:'} b {';fill:url(#p)}",
            ".a{/*} b {*/fill:url(#p)}",
            ".a{x:url(} b {);fill:url(#p)}",
            r#".a{y:'"';x:"} b {";fill:url(#p)}"#,
            r".a{x:''} b {';fill:url(#p)}",
            // The quote in the argument opens no string, so the last one does.
            ".a{x:f(');y:'}.b{';z:f(');fill:url(#p)}",
            "@media screen { .a { fill:url(#p) } }",
        ] {
            assert!(count(sheet).is_none(), "{sheet}");
        }
    }
}
