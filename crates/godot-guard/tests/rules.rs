//! Port of tests/test_rules.py's analysis tests: the Resource map, boundaries, and parse errors.
//! Its comment and interface tests are in tests/comments.rs and tests/interface.rs.

mod common;

use std::os::unix::fs::symlink;

use common::Repo;
use godot_guard::catalogue::Rule;
use godot_guard::config::Config;
use godot_guard::interface::Surface;
use godot_guard::rules::{self, FileResult, Surfaces};
use godot_guard::scripts::Scripts;

const WIDE_NODE: &str = include_str!("fixtures/wide_node.gd");
const RESOURCE_BASE: &str = include_str!("fixtures/resource_base.gd");
const RESOURCE_CHILD: &str = include_str!("fixtures/resource_child.gd");
const RESOURCE_GRANDCHILD: &str = include_str!("fixtures/resource_grandchild.gd");
const BOUNDARY: &str = include_str!("fixtures/boundary.gd");

fn analyze(config: &Config, path: &str, surfaces: &mut Surfaces, scripts: &Scripts) -> FileResult {
    let mut results = rules::analyze(config, &[path.to_owned()], surfaces, scripts).unwrap();
    results.remove(0)
}

fn analyze_alone(repo: &Repo, config_path: &str) -> FileResult {
    let (config, scripts) = (repo.config(), Scripts::new());
    let mut surfaces = Surfaces::new(&scripts, &repo.root, None);
    analyze(&config, config_path, &mut surfaces, &scripts)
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
    let mut surfaces = Surfaces::new(&scripts, &repo.root, None);
    let sword = analyze(&config, "data/sword.gd", &mut surfaces, &scripts);
    let wide = analyze(&config, "ui/wide.gd", &mut surfaces, &scripts);
    assert!(!sword.items.iter().any(|i| i.rule == Rule::INTERFACE_CAP));
    let caps: Vec<usize> = wide
        .items
        .iter()
        .filter(|i| i.rule == Rule::INTERFACE_CAP)
        .map(|i| i.value)
        .collect();
    assert_eq!(caps, [11]);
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
    let mut surfaces = Surfaces::new(&scripts, &working.root, Some(listed));
    assert!(extends_resource(&mut surfaces, "Base"));
    surfaces.overlay(&scripts, &staged.root, vec!["base.gd".to_owned()]);
    assert_extends_resource(
        &mut surfaces,
        &[
            ("Base", false, "the overlay wins by class_name"),
            ("res://base.gd", false, "the overlay wins by path"),
            (
                "res://z_old.gd",
                true,
                "scripts the overlay leaves keep their surface",
            ),
        ],
    );

    // Only a vacant path accepts a new Resource parent.
    for path in ["dangling.gd", "other.gd"] {
        surfaces.surface(Surface {
            path: path.to_owned(),
            extends: "Resource".to_owned(),
            ..Surface::default()
        });
    }
    assert_extends_resource(
        &mut surfaces,
        &[
            (
                "res://dangling.gd",
                true,
                "a dangling link leaves its path vacant",
            ),
            ("res://other.gd", false, "other.gd keeps its Node surface"),
        ],
    );
}

/// For each `(parent, expected, why)`, whether a script extending `parent` is excluded as a Resource.
fn assert_extends_resource(surfaces: &mut Surfaces, cases: &[(&str, bool, &str)]) {
    for &(parent, expected, why) in cases {
        assert_eq!(
            extends_resource(surfaces, parent),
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
    let mut surfaces = Surfaces::new(&scripts, &working.root, None);
    surfaces.overlay(&scripts, &staged.root, vec!["base.gd".to_owned()]);
    assert!(extends_resource(&mut surfaces, "Base"));
    assert!(extends_resource(&mut surfaces, "res://base.gd"));
}

/// Whether a new script extending `parent` is excluded as a Resource.
fn extends_resource(surfaces: &mut Surfaces, parent: &str) -> bool {
    let probe = Surface {
        path: format!("probe extending {parent}.gd"),
        extends: parent.to_owned(),
        ..Surface::default()
    };
    surfaces.surface(probe).is_none()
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
    let mut surfaces = Surfaces::new(&scripts, &repo.root, None);
    let sim = analyze(
        &config,
        "scripts/simulation/sim.gd",
        &mut surfaces,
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
    let other = analyze(&config, "scripts/ui/view.gd", &mut surfaces, &scripts);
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
}

#[test]
fn a_boundary_path_is_normalized_as_the_other_paths_are() {
    for path in ["./scripts/**", "scripts//", ".", "./"] {
        let config_text = format!(
            "boundaries:\n  - name: domain\n    paths: ['{path}']\n    forbid: [Sprite3D]\n"
        );
        let repo = Repo::new(&[("scripts/a.gd", BOUNDARY)], Some(&config_text));
        let (config, scripts) = (repo.config(), Scripts::new());
        let mut surfaces = Surfaces::new(&scripts, &repo.root, None);
        let result = analyze(&config, "scripts/a.gd", &mut surfaces, &scripts);
        assert!(!boundary_lines(&result).is_empty(), "{path}");
    }
}
