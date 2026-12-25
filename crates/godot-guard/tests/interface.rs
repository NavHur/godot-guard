//! Port of tests/test_rules.py's interface surface test.

use godot_guard::interface;

const WIDE_NODE: &str = include_str!("fixtures/wide_node.gd");

#[test]
fn counts_exports_signals_and_setup_parameters() {
    let surface = interface::parse("wide.gd", WIDE_NODE);
    assert_eq!(surface.exports, ["color", "size", "level", "late"]);
    assert_eq!(surface.signals, ["opened", "closed"]);
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        surface.parameters,
        [
            ("_init".to_owned(), names(&["a", "b"])),
            ("setup".to_owned(), names(&["first", "second", "third"]))
        ]
    );
    assert_eq!(surface.total(), 11);
}

fn exports_of(source: &str) -> Vec<String> {
    interface::parse("s.gd", source).exports
}

#[test]
fn an_export_annotation_on_the_same_line_or_a_line_above_exports_the_variable() {
    let source = concat!(
        "@export var inline\n",
        "@export\nvar above\n",
        "@export_range(0, 1)\n@onready\nvar stacked\n",
        "@onready @export var both\n",
        "@onready var node\n",
        "var plain\n",
    );
    assert_eq!(exports_of(source), ["inline", "above", "stacked", "both"]);
}

#[test]
fn group_annotations_and_the_next_variable_do_not_carry_an_export() {
    let source = concat!(
        "@export_group(\"Look\")\nvar first\n",
        "@export_subgroup(\"Sub\")\n@export_category(\"Cat\")\nvar second\n",
        "@export\n@export_group(\"Mid\")\nvar third\n",
    );
    assert_eq!(exports_of(source), ["third"]);
}

#[test]
fn an_export_waits_only_while_annotations_continue() {
    let source = "@export\nsignal gone\nvar first\n@export var second\n# @export\nvar third\n";
    assert_eq!(exports_of(source), ["second"]);
}

#[test]
fn indented_lines_and_functions_are_not_exports() {
    let source = "@export var a\nfunc f():\n\t@export var inner\n\tvar local\n@export\nstatic func g():\n\tpass\nvar b\n";
    assert_eq!(exports_of(source), ["a"]);
}

/// Whether a script at scripts/item.gd is a Resource, where scripts/base.gd extends Resource.
fn is_resource(source: &str) -> bool {
    let base = interface::parse("scripts/base.gd", "class_name Base\nextends Resource\n");
    let by_class = [(base.class_name.clone(), base.clone())].into();
    let by_path = [(base.path.clone(), base)].into();
    let surface = interface::parse("scripts/item.gd", source);
    interface::is_resource(&surface, &by_class, &by_path)
}

#[test]
fn a_parent_is_found_by_class_or_path_with_any_annotation_ahead() {
    let sources = [
        "extends Base\n",
        "extends \"res://scripts/base.gd\"\n",
        "extends 'res://scripts/base.gd'\n",
        "extends \"base.gd\"\n",
        "extends \"../scripts/base.gd\"\n",
        "class_name Item extends \"res://scripts/base.gd\"\n",
        "@tool extends Resource\n",
        "@icon(\"res://a (1).png\") class_name Item extends Resource\n",
    ];
    for source in sources {
        assert!(is_resource(source), "{source}");
    }
}

#[test]
fn another_script_or_an_inner_class_of_a_resource_script_is_not_a_resource() {
    let sources = [
        "extends \"res://base.gd\"\n",
        "extends \"res://scripts/base.gd\".Inner\n",
        "# extends Resource\nextends Node\n",
        "extends Node\nvar s = \"\"\"\nextends Resource\n\"\"\"\n",
    ];
    for source in sources {
        assert!(!is_resource(source), "{source}");
    }
}

#[test]
fn declarations_inside_a_string_are_not_counted() {
    let source =
        "const T = \"\"\"\nsignal a\n@export var b\nfunc setup(c, d):\n\"\"\"\nsignal real\n";
    let surface = interface::parse("s.gd", source);
    assert_eq!(surface.signals, ["real"]);
    assert_eq!(surface.total(), 1);
}

#[test]
fn an_annotation_ahead_of_a_signal_or_setup_method_does_not_hide_it() {
    let source = "@warning_ignore(\"unused_signal\") signal opened\n@warning_ignore(\"x\") func setup(a, b):\n\tpass\n";
    assert_eq!(interface::parse("s.gd", source).total(), 3);
}

#[test]
fn signature_strings_and_comments_do_not_change_the_parameters() {
    let signatures = [
        "func setup(a, # one, two (three\n\tb, c):\n\tpass\n",
        "func setup(a := \")\", b := 1, c := \",\"):\n\tpass\n",
        "func setup(a, # it's\n\tb, # say \"hi\n\tc):\n\tpass\n",
        "func setup(a := \"\\\")\", b := \"é,\", c := 1):\n\tpass\n",
    ];
    for source in signatures {
        let surface = interface::parse("s.gd", source);
        assert_eq!(surface.parameters[0].1, ["a", "b", "c"], "{source}");
    }
}

#[test]
fn nested_parentheses_in_an_annotation_do_not_hide_the_declaration() {
    let source = "@my_ann(Vector2(1, 2)) signal s\n@a(f(\")\")) @b func setup(c):\n\tpass\n";
    let surface = interface::parse("s.gd", source);
    assert_eq!(surface.signals, ["s"]);
    assert_eq!(surface.total(), 2);
}
