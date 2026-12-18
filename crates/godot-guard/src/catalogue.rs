//! The rule catalogue: every rule godot-guard reports, with the facts that decide how it is configured,
//! baselined, and keyed. The pattern rules come from gdrules' `COUNTED` and `ADVISORY`.

use std::cmp::Ordering;
use std::fmt;

use gdrules::patterns::{ADVISORY, COUNTED};

use crate::config::{Level, Limit};

/// A rule in the catalogue: an index into it, rendered as its name.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rule(usize);

/// How a baselined rule keys its items.
#[derive(Clone, Copy)]
enum Key {
    /// `path::name`, one item per function.
    Function,
    /// The path, one item per file.
    File,
}

/// What a baselined rule measures: a file that fails to parse has no tree item.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Tree,
    Text,
}

#[derive(Clone, Copy)]
struct Measure {
    /// None: the rule counts hits, so any is over.
    limit: Option<Limit>,
    key: Key,
    source: Source,
}

#[derive(Clone, Copy)]
struct Facts {
    name: &'static str,
    /// None: the rule has no setting and always reports an error.
    level: Option<Level>,
    /// May only warn.
    advisory: bool,
    /// Some: the rule is baselined, in catalogue order.
    measure: Option<Measure>,
}

const fn measured(name: &'static str, limit: Option<Limit>, key: Key, source: Source) -> Facts {
    Facts {
        name,
        level: Some(Level::Error),
        advisory: false,
        measure: Some(Measure { limit, key, source }),
    }
}

const fn reported(name: &'static str, level: Option<Level>) -> Facts {
    Facts {
        name,
        level,
        advisory: false,
        measure: None,
    }
}

const fn advisory(name: &'static str) -> Facts {
    Facts {
        name,
        level: Some(Level::Warn),
        advisory: true,
        measure: None,
    }
}

/// The rules gdrules does not define, before its pattern rules: with them, 0.4.0's `rules` order.
const FIXED: [Facts; 8] = [
    measured(
        "cognitive-complexity",
        Some(Limit::Cognitive),
        Key::Function,
        Source::Tree,
    ),
    measured(
        "cyclomatic-complexity",
        Some(Limit::Cyclomatic),
        Key::Function,
        Source::Tree,
    ),
    measured("long-comment", None, Key::File, Source::Text),
    measured(
        "interface-cap",
        Some(Limit::Inputs),
        Key::File,
        Source::Text,
    ),
    reported("nested-ternary", Some(Level::Warn)),
    reported("analyzer-config", Some(Level::Error)),
    reported("boundary", None),
    reported("parse-error", None),
];
const FIRST_COUNTED: usize = FIXED.len();
const FIRST_ADVISORY: usize = FIRST_COUNTED + COUNTED.len();
const SIZE: usize = FIRST_ADVISORY + ADVISORY.len();
const CATALOGUE: [Facts; SIZE] = catalogue();

const fn catalogue() -> [Facts; SIZE] {
    let mut table = [FIXED[0]; SIZE];
    let mut index = 0;
    while index < FIXED.len() {
        table[index] = FIXED[index];
        index += 1;
    }
    let mut counted = 0;
    while counted < COUNTED.len() {
        table[FIRST_COUNTED + counted] =
            measured(COUNTED[counted].0, None, Key::File, Source::Tree);
        counted += 1;
    }
    let mut warned = 0;
    while warned < ADVISORY.len() {
        table[FIRST_ADVISORY + warned] = advisory(ADVISORY[warned]);
        warned += 1;
    }
    table
}

impl Rule {
    pub const COGNITIVE_COMPLEXITY: Rule = Rule(0);
    pub const CYCLOMATIC_COMPLEXITY: Rule = Rule(1);
    pub const LONG_COMMENT: Rule = Rule(2);
    pub const INTERFACE_CAP: Rule = Rule(3);
    pub const NESTED_TERNARY: Rule = Rule(4);
    pub const ANALYZER_CONFIG: Rule = Rule(5);
    pub const BOUNDARY: Rule = Rule(6);
    pub const PARSE_ERROR: Rule = Rule(7);

    fn facts(self) -> &'static Facts {
        &CATALOGUE[self.0]
    }

    fn all() -> impl Iterator<Item = Rule> {
        (0..SIZE).map(Rule)
    }

    /// The rule with this name, if there is one.
    pub fn named(name: &str) -> Option<Rule> {
        Rule::all().find(|rule| rule.name() == name)
    }

    pub fn name(self) -> &'static str {
        self.facts().name
    }

    /// Every rule with a `rules` setting, with its default level, in 0.4.0's order.
    pub fn defaults() -> impl Iterator<Item = (Rule, Level)> {
        Rule::all().filter_map(|rule| Some((rule, rule.facts().level?)))
    }

    /// Whether the rule may only warn.
    pub fn is_advisory(self) -> bool {
        self.facts().advisory
    }

    /// The baselined rules, in the baseline's order.
    pub fn baselined() -> impl Iterator<Item = Rule> {
        Rule::all().filter(|rule| rule.facts().measure.is_some())
    }

    /// gdrules' counted pattern rules, with the noun their count labels.
    pub fn counted() -> impl Iterator<Item = (Rule, &'static str)> {
        (FIRST_COUNTED..FIRST_ADVISORY)
            .map(Rule)
            .zip(COUNTED.map(|(_, noun)| noun))
    }

    /// gdrules' advisory pattern rules: a warning per hit.
    pub fn advisory_patterns() -> impl Iterator<Item = Rule> {
        (FIRST_ADVISORY..SIZE).map(Rule)
    }

    /// The limit a baselined rule's value is checked against; None counts hits, so any is over.
    pub fn limit(self) -> Option<Limit> {
        self.facts().measure?.limit
    }

    /// Whether a baselined rule is measured on the parse tree, so a file that fails to parse has no item.
    pub fn needs_parse(self) -> bool {
        self.facts()
            .measure
            .is_some_and(|measure| measure.source == Source::Tree)
    }

    fn key(self) -> Option<Key> {
        Some(self.facts().measure?.key)
    }

    /// The key of a baselined rule's item: `path::function` for a rule keyed by function, the path
    /// for one keyed by file. `item_path` takes it back to the path.
    ///
    /// Panics when the rule is not baselined, or `function` is not how it keys its items.
    pub fn item_key(self, path: &str, function: Option<&str>) -> String {
        match (self.key(), function) {
            (Some(Key::Function), Some(name)) => format!("{path}::{name}"),
            (Some(Key::File), None) => path.to_owned(),
            _ => panic!("{self} does not key an item by {function:?}"),
        }
    }

    /// The path an item's key belongs to. Function names never hold `::`, so it ends at the last one.
    pub fn item_path(self, key: &str) -> &str {
        match key.rsplit_once("::") {
            Some((path, _)) if matches!(self.key(), Some(Key::Function)) => path,
            _ => key,
        }
    }
}

/// By name, as 0.4.0 sorts problems.
impl Ord for Rule {
    fn cmp(&self, other: &Rule) -> Ordering {
        self.name().cmp(other.name())
    }
}

impl PartialOrd for Rule {
    fn partial_cmp(&self, other: &Rule) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl fmt::Debug for Rule {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rules: impl Iterator<Item = Rule>) -> Vec<&'static str> {
        rules.map(Rule::name).collect()
    }

    #[test]
    fn every_name_parses_back_to_its_rule() {
        for rule in Rule::all() {
            assert_eq!(Rule::named(rule.name()), Some(rule));
        }
        assert_eq!(Rule::named("cognitive-complexty"), None);
    }

    #[test]
    fn the_constants_name_their_rules() {
        let constants = [
            (Rule::COGNITIVE_COMPLEXITY, "cognitive-complexity"),
            (Rule::CYCLOMATIC_COMPLEXITY, "cyclomatic-complexity"),
            (Rule::LONG_COMMENT, "long-comment"),
            (Rule::INTERFACE_CAP, "interface-cap"),
            (Rule::NESTED_TERNARY, "nested-ternary"),
            (Rule::ANALYZER_CONFIG, "analyzer-config"),
            (Rule::BOUNDARY, "boundary"),
            (Rule::PARSE_ERROR, "parse-error"),
        ];
        for (rule, name) in constants {
            assert_eq!(rule.name(), name);
        }
    }

    #[test]
    fn every_counted_pattern_rule_has_a_default_level_and_a_baseline_slot() {
        for (name, _) in COUNTED {
            let rule = Rule::named(name).expect("a counted rule is in the catalogue");
            assert!(Rule::defaults().any(|(set, level)| set == rule && level == Level::Error));
            assert!(Rule::baselined().any(|baselined| baselined == rule));
        }
    }

    #[test]
    fn every_counted_pattern_rule_counts_its_noun_per_parsed_file() {
        for (name, noun) in COUNTED {
            let rule = Rule::named(name).expect("a counted rule is in the catalogue");
            assert!(Rule::counted().any(|counted| counted == (rule, noun)));
            assert!(rule.needs_parse());
            assert_eq!((rule.limit(), rule.item_path("a::b.gd")), (None, "a::b.gd"));
        }
    }

    #[test]
    fn every_advisory_pattern_rule_warns_and_is_not_baselined() {
        assert_eq!(names(Rule::advisory_patterns()), ADVISORY);
        for rule in Rule::advisory_patterns() {
            assert!(rule.is_advisory());
            assert!(!Rule::baselined().any(|baselined| baselined == rule));
        }
    }

    #[test]
    fn an_advisory_rule_defaults_below_error() {
        for (rule, level) in Rule::defaults().filter(|(rule, _)| rule.is_advisory()) {
            assert_ne!(level, Level::Error, "{rule}");
        }
    }

    #[test]
    fn the_settings_keep_0_4_0_order_and_leave_out_unset_rules() {
        let mut expected = vec![
            "cognitive-complexity",
            "cyclomatic-complexity",
            "long-comment",
            "interface-cap",
            "nested-ternary",
            "analyzer-config",
        ];
        expected.extend(COUNTED.map(|(name, _)| name));
        expected.extend(ADVISORY);
        assert_eq!(names(Rule::defaults().map(|(rule, _)| rule)), expected);
    }

    #[test]
    fn the_baselined_rules_keep_their_order() {
        let mut expected = vec![
            "cognitive-complexity",
            "cyclomatic-complexity",
            "long-comment",
            "interface-cap",
        ];
        expected.extend(COUNTED.map(|(name, _)| name));
        assert_eq!(names(Rule::baselined()), expected);
    }

    #[test]
    fn function_rules_key_by_function_and_others_by_file() {
        let path = "a::b.gd";
        let key = Rule::COGNITIVE_COMPLEXITY.item_key(path, Some("Inner.work"));
        assert_eq!(key, "a::b.gd::Inner.work");
        assert_eq!(Rule::LONG_COMMENT.item_key(path, None), path);
    }

    #[test]
    fn every_baselined_key_leads_back_to_its_path() {
        let path = "a::b.gd";
        for rule in Rule::baselined() {
            let function = matches!(rule.key(), Some(Key::Function)).then_some("Inner.work#2");
            assert_eq!(
                rule.item_path(&rule.item_key(path, function)),
                path,
                "{rule}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "long-comment does not key an item by Some")]
    fn a_file_rule_refuses_a_function_key() {
        Rule::LONG_COMMENT.item_key("a.gd", Some("f"));
    }

    #[test]
    #[should_panic(expected = "boundary does not key an item")]
    fn an_unbaselined_rule_has_no_item_key() {
        Rule::BOUNDARY.item_key("a.gd", None);
    }

    #[test]
    fn rules_sort_by_name() {
        let mut rules = vec![Rule::PARSE_ERROR, Rule::BOUNDARY, Rule::ANALYZER_CONFIG];
        rules.sort();
        assert_eq!(
            names(rules.into_iter()),
            ["analyzer-config", "boundary", "parse-error"]
        );
    }
}
