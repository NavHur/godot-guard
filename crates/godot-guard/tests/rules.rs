//! Port of tests/test_rules.py's analysis tests: the Resource map, boundaries, and parse errors.
//! Its comment tests are in tests/comments.rs, and its interface tests in tests/resource_map.rs and
//! gdrules' tests/inputs.rs.

mod common;

use std::os::unix::fs::symlink;

use common::Repo;
use godot_guard::catalogue::Rule;
use godot_guard::config::Config;
use godot_guard::resource_map::ResourceMap;
use godot_guard::rules::{self, FileResult};
use godot_guard::scripts::Scripts;

const WIDE_NODE: &str = include_str!("fixtures/wide_node.gd");
const RESOURCE_BASE: &str = include_str!("fixtures/resource_base.gd");
const RESOURCE_CHILD: &str = include_str!("fixtures/resource_child.gd");
const RESOURCE_GRANDCHILD: &str = include_str!("fixtures/resource_grandchild.gd");
const BOUNDARY: &str = include_str!("fixtures/boundary.gd");

fn analyze(
    config: &Config,
    path: &str,
    resources: &mut ResourceMap,
    scripts: &Scripts,
) -> FileResult {
    let mut results = rules::analyze(config, &[path.to_owned()], resources, scripts).unwrap();
    results.remove(0)
}

fn analyze_alone(repo: &Repo, config_path: &str) -> FileResult {
    let (config, scripts) = (repo.config(), Scripts::new());
    let mut resources = ResourceMap::new(&scripts, &repo.root, None);
    analyze(&config, config_path, &mut resources, &scripts)
}

fn boundary_lines(result: &FileResult) -> Vec<usize> {
    result
        .problems
        .iter()
        .filter(|p| p.rule == Rule::BOUNDARY)
        .map(|p| p.line)
        .collect()
}

#[test]
fn resource_chain_through_two_class_names_is_excluded() {
    let repo = Repo::new(
        &[
            ("data/item.gd", RESOURCE_BASE),
            ("data/weapon.gd", RESOURCE_CHILD),
            ("data/sword.gd", RESOURCE_GRANDCHILD),
            ("ui/wide.gd", WIDE_NODE),
        ],
        None,
    );
    let (config, scripts) = (repo.config(), Scripts::new());
    let mut resources = ResourceMap::new(&scripts, &repo.root, None);
    let sword = analyze(&config, "data/sword.gd", &mut resources, &scripts);
    let wide = analyze(&config, "ui/wide.gd", &mut resources, &scripts);
    assert!(!sword.items.iter().any(|i| i.rule == Rule::INTERFACE_CAP));
    assert_eq!(interface_caps(&wide), [11]);
}

fn interface_caps(result: &FileResult) -> Vec<usize> {
    let caps = result
        .items
        .iter()
        .filter(|i| i.rule == Rule::INTERFACE_CAP);
    caps.map(|i| i.value).collect()
}

#[test]
fn formatting_a_script_does_not_change_its_inputs() {
    let hints: Vec<String> = (0..5)
        .map(|i| format!("\"a_long_enum_value_{i}\""))
        .collect();
    let source: String = (0..9)
        .map(|i| format!("@export_enum({}) var v{i}: String\n", hints.join(", ")))
        .collect();
    let repo = Repo::new(&[("a.gd", source.as_str())], None);
    assert_eq!(interface_caps(&analyze_alone(&repo, "a.gd")), [9]);
    assert_eq!(repo.run(&["format"]).status, 0);
    let formatted = std::fs::read_to_string(repo.path("a.gd")).unwrap();
    assert!(formatted.contains("@export_enum(\n"), "{formatted}");
    assert_eq!(interface_caps(&analyze_alone(&repo, "a.gd")), [9]);
}

#[test]
fn overlay_wins_by_path_and_class_and_dangling_links_are_skipped() {
    let resource = "class_name Base\nextends Resource\n";
    let working = Repo::new(
        &[
            ("base.gd", resource),
            ("z_old.gd", resource),
            ("other.gd", "extends Node\n"),
        ],
        None,
    );
    let staged = Repo::new(&[("base.gd", "class_name Base\nextends Node\n")], None);
    symlink("missing.txt", working.root.join("dangling.gd")).unwrap();
    let scripts = Scripts::new();
    let listed = ["base.gd", "dangling.gd", "other.gd", "z_old.gd"]
        .map(String::from)
        .to_vec();
    let mut resources = ResourceMap::new(&scripts, &working.root, Some(listed));
    assert!(extends_resource(&mut resources, "Base"));
    resources.overlay(&scripts, &staged.root, vec!["base.gd".to_owned()]);
    assert_extends_resource(
        &mut resources,
        &[
            ("Base", false, "the overlay wins by class_name"),
            ("res://base.gd", false, "the overlay wins by path"),
            (
                "res://z_old.gd",
                true,
                "scripts the overlay leaves keep their parent",
            ),
        ],
    );

    // Only a vacant path accepts a new Resource parent.
    for path in ["dangling.gd", "other.gd"] {
        resources.is_resource(path, "extends Resource\n");
    }
    assert_extends_resource(
        &mut resources,
        &[
            (
                "res://dangling.gd",
                true,
                "a dangling link leaves its path vacant",
            ),
            ("res://other.gd", false, "other.gd keeps its Node parent"),
        ],
    );
}

/// For each `(parent, expected, why)`, whether a script extending `parent` is excluded as a Resource.
fn assert_extends_resource(resources: &mut ResourceMap, cases: &[(&str, bool, &str)]) {
    for &(parent, expected, why) in cases {
        assert_eq!(
            extends_resource(resources, parent),
            expected,
            "{parent}: {why}"
        );
    }
}

#[test]
fn overlay_installs_a_resource_by_class_and_path() {
    let working = Repo::new(&[("base.gd", "class_name Base\nextends Node\n")], None);
    let staged = Repo::new(&[("base.gd", "class_name Base\nextends Resource\n")], None);
    let scripts = Scripts::new();
    let mut resources = ResourceMap::new(&scripts, &working.root, None);
    resources.overlay(&scripts, &staged.root, vec!["base.gd".to_owned()]);
    assert!(extends_resource(&mut resources, "Base"));
    assert!(extends_resource(&mut resources, "res://base.gd"));
}

/// Whether a new script extending `parent` is excluded as a Resource.
fn extends_resource(resources: &mut ResourceMap, parent: &str) -> bool {
    let written = match parent.contains("://") {
        true => format!("extends \"{parent}\"\n"),
        false => format!("extends {parent}\n"),
    };
    resources.is_resource(&format!("probe extending {parent}.gd"), &written)
}

#[test]
fn forbidden_patterns_in_matching_paths() {
    let config_text = concat!(
        "boundaries:\n",
        "  - name: simulation-domain\n",
        "    paths: [scripts/simulation/**]\n",
        "    forbid: ['\\bSprite3D\\b', 'res://scenes/']\n",
        "    message: simulation code must not reference presentation\n",
    );
    let repo = Repo::new(
        &[
            ("scripts/simulation/sim.gd", BOUNDARY),
            ("scripts/ui/view.gd", BOUNDARY),
        ],
        Some(config_text),
    );
    let (config, scripts) = (repo.config(), Scripts::new());
    let mut resources = ResourceMap::new(&scripts, &repo.root, None);
    let sim = analyze(
        &config,
        "scripts/simulation/sim.gd",
        &mut resources,
        &scripts,
    );
    assert_eq!(boundary_lines(&sim), [4, 5]);
    let first = sim
        .problems
        .iter()
        .find(|p| p.rule == Rule::BOUNDARY)
        .unwrap();
    assert!(
        first
            .message
            .contains("simulation code must not reference presentation")
    );
    let other = analyze(&config, "scripts/ui/view.gd", &mut resources, &scripts);
    assert!(boundary_lines(&other).is_empty());
}

fn boundary_messages(result: &FileResult) -> Vec<(usize, String)> {
    let boundary = result.problems.iter().filter(|p| p.rule == Rule::BOUNDARY);
    boundary.map(|p| (p.line, p.message.clone())).collect()
}

#[test]
fn each_forbidden_pattern_reports_its_first_match_per_line_in_pattern_order() {
    let source = "extends Node\nvar a = Sprite3D + Camera3D\nvar b = 1\nvar c = Camera3D\n";
    let config_text = concat!(
        "boundaries:\n  - name: domain\n    paths: ['**']\n",
        "    forbid: ['Camera3D', 'Sprite\\w+', 'Camera3D']\n",
    );
    let repo = Repo::new(&[("sim.gd", source)], Some(config_text));
    let message = |text: &str| format!("domain: '{text}' is forbidden here");
    assert_eq!(
        boundary_messages(&analyze_alone(&repo, "sim.gd")),
        [
            (2, message("Camera3D")),
            (2, message("Sprite3D")),
            (2, message("Camera3D")),
            (4, message("Camera3D")),
            (4, message("Camera3D")),
        ]
    );
}

#[test]
fn only_boundaries_whose_paths_match_apply_and_each_adds_its_own_message() {
    let config_text = concat!(
        "boundaries:\n",
        "  - {name: one, paths: [a/**], forbid: [Sprite3D], message: keep out}\n",
        "  - {name: two, paths: ['**'], forbid: [Sprite3D]}\n",
        "  - {name: three, paths: [b/**], forbid: [Sprite3D]}\n",
    );
    let repo = Repo::new(&[("a/x.gd", "var s: Sprite3D\n")], Some(config_text));
    assert_eq!(
        boundary_messages(&analyze_alone(&repo, "a/x.gd")),
        [
            (1, "one: 'Sprite3D' is forbidden here; keep out".to_owned()),
            (1, "two: 'Sprite3D' is forbidden here".to_owned()),
        ]
    );
}

#[test]
fn hash_inside_a_string_is_not_a_comment() {
    let source = concat!(
        "extends Node\n\n\nfunc f():\n\tvar a = get_node(\"#\") as Sprite3D\n",
        "\tvar b = '#' # Sprite3D in a comment\n\tvar c = get_node(&\"x#\") as Sprite3D\n",
        "\tvar d = \"\\\"#\" + str(Sprite3D)\n\tvar e = \"\"\"\n# text\n\"\"\"  # Sprite3D\n\treturn Sprite3D\n",
    );
    let config_text =
        "boundaries:\n  - name: domain\n    paths: ['**']\n    forbid: ['\\bSprite3D\\b']\n";
    let repo = Repo::new(&[("sim.gd", source)], Some(config_text));
    assert_eq!(
        boundary_lines(&analyze_alone(&repo, "sim.gd")),
        [5, 7, 8, 12]
    );
}

#[test]
fn unparsable_file_is_one_error() {
    let repo = Repo::new(&[("broken.gd", "func f(:\n\tpass\n")], None);
    let result = analyze_alone(&repo, "broken.gd");
    assert!(!result.parsed);
    assert_eq!(
        result
            .problems
            .iter()
            .map(|p| p.rule.name())
            .collect::<Vec<_>>(),
        ["parse-error"]
    );
    assert!(interface_caps(&result).is_empty());
}

#[test]
fn a_bad_dedent_is_reported_at_its_line() {
    let dedent = "func f():\n\tif x:\n\t\t\tpass\n\n\t\t# note\n\t  pass\n";
    let repo = Repo::new(&[("broken.gd", dedent)], None);
    let result = analyze_alone(&repo, "broken.gd");
    let found: Vec<_> = result
        .problems
        .iter()
        .map(|p| (p.line, p.message.as_str()))
        .collect();
    let message = "cannot parse: Unexpected dedent to column 6. Expected dedent to 4";
    assert_eq!(found, [(6, message)]);
}

#[test]
fn a_boundary_path_is_normalized_as_the_other_paths_are() {
    for path in ["./scripts/**", "scripts//", ".", "./"] {
        let config_text = format!(
            "boundaries:\n  - name: domain\n    paths: ['{path}']\n    forbid: [Sprite3D]\n"
        );
        let repo = Repo::new(&[("scripts/a.gd", BOUNDARY)], Some(&config_text));
        let (config, scripts) = (repo.config(), Scripts::new());
        let mut resources = ResourceMap::new(&scripts, &repo.root, None);
        let result = analyze(&config, "scripts/a.gd", &mut resources, &scripts);
        assert!(!boundary_lines(&result).is_empty(), "{path}");
    }
}

/// Rust's regex syntax has word edges in `\<` and `\>`, and sets in sets.
#[test]
fn a_forbidden_pattern_matches_what_python_matches() {
    let script = "extends Node\n\nvar a := b & c < d\nvar e := f / 2\nvar g := h[a]\n";
    let cases = [
        ("[&&|]", &[3][..]),
        (r"c \< d", &[3]),
        ("[--9]", &[4]),
        ("[[:alpha:]] ?&", &[]),
        ("[[]a", &[5]),
        (r"h[\[(]", &[5]),
        ("(?x)# [\n [&&]", &[3]),
        ("(?# [)[&&]", &[3]),
        (r"\046", &[3]),
        (r"[\046]", &[3]),
    ];
    for (pattern, expected) in cases {
        // A YAML block scalar keeps a pattern's newlines and backslashes.
        let block = pattern.replace('\n', "\n        ");
        let config =
            format!("boundaries:\n  - paths: ['*']\n    forbid:\n      - |-\n        {block}\n");
        let repo = Repo::new(&[("a.gd", script)], Some(&config));
        let result = analyze_alone(&repo, "a.gd");
        assert_eq!(boundary_lines(&result), expected, "{pattern}");
    }
}

#[test]
fn a_boundarys_line_numbers_count_newlines_only() {
    let script = "extends Node\n\nvar page := \"a\u{2028}b\"\nvar scene := Sprite3D.new()\n";
    let config = "boundaries:\n  - {paths: ['*'], forbid: [Sprite3D]}\n";
    let repo = Repo::new(&[("a.gd", script)], Some(config));
    assert_eq!(boundary_lines(&analyze_alone(&repo, "a.gd")), [4]);
}
