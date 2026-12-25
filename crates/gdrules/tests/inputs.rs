//! What counts as a script's Inputs: 0.4.0's interface cases, and declarations that span or share lines.

use gdrules::inputs::Inputs;
use gdrules::patterns::private_exports;

fn inputs(source: &str) -> Inputs {
    let tree = gdscript::parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    Inputs::of(&tree)
}

fn exports(source: &str) -> Vec<String> {
    inputs(source).exports
}

#[test]
fn counts_exports_signals_and_setup_parameters() {
    let found = inputs(concat!(
        "signal opened\nsignal closed(by: Node)\n@export var color: Color\nvar plain := 0\n",
        "func _init(a: int, b: Dictionary = {\"x\": 1, \"y\": 2}) -> void:\n\tpass\n",
        "static func configure(first, second := 3, ...rest) -> void:\n\tpass\n",
        "func setup() -> void:\n\tpass\nfunc other(z):\n\tpass\n",
    ));
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(found.signals, ["opened", "closed"]);
    assert_eq!(found.exports, ["color"]);
    assert_eq!(
        found.parameters,
        [
            ("_init".to_owned(), names(&["a", "b"])),
            ("configure".to_owned(), names(&["first", "second", "rest"])),
            ("setup".to_owned(), names(&[])),
        ]
    );
    assert_eq!(found.total(), 8);
    assert_eq!(
        found.describe(),
        "@export 1, signals 2, _init() 2, configure() 3"
    );
}

#[test]
fn abstract_setup_methods_count_their_parameters() {
    let sources = [
        "@abstract func setup(a, b)\n",
        "@abstract\nfunc setup(a, b) -> void\n",
        "@abstract func configure(a: int, b: int) -> void\n",
        "@abstract\nfunc _init(a, b)\n",
    ];
    for source in sources {
        assert_eq!(inputs(source).total(), 2, "{source}");
    }
}

#[test]
fn an_exported_static_variable_counts() {
    let source = "@export static var a = 1\n@export\nstatic var b: int\nstatic var c\nvar d\n";
    assert_eq!(exports(source), ["a", "b"]);
}

#[test]
fn an_export_annotation_may_share_the_line_or_sit_above_or_span_lines() {
    let source = concat!(
        "@export var inline\n",
        "@export\nvar above\n",
        "@export_range(0, 1)\n@onready\nvar stacked\n",
        "@onready @export var both\n",
        "@export_range(\n\t0,\n\t100\n)\nvar folded\n",
        "@export # why\n# more\nvar commented\n",
        "@onready var node\n",
        "var plain\n",
    );
    assert_eq!(
        exports(source),
        ["inline", "above", "stacked", "both", "folded", "commented"]
    );
}

#[test]
fn an_annotation_that_sets_no_value_is_not_an_export() {
    let source = concat!(
        "@export_group(\"Look\")\nvar first\n",
        "@export_subgroup(\"Sub\")\n@export_category(\"Cat\")\nvar second\n",
        "@export\n@export_group(\"Mid\")\nvar third\n",
        "@export_storage var stored\n",
        "@export_tool_button(\"Bake\") var bake = _bake\n",
    );
    assert_eq!(exports(source), ["third"]);
}

#[test]
fn an_annotation_that_sets_no_value_is_not_a_private_export() {
    let source = concat!(
        "@export_storage var _stored\n",
        "@export_tool_button(\"Bake\") var _bake := Callable()\n",
        "@export var _shown\n",
    );
    let tree = gdscript::parse(source).expect("parse");
    let flagged: Vec<usize> = private_exports(&tree).iter().map(|(at, _)| *at).collect();
    assert_eq!(flagged, [3]);
}

#[test]
fn an_exported_static_variable_with_an_underscore_is_a_private_export() {
    let source = "@export static var _count := 0\nstatic var _cache\n";
    let tree = gdscript::parse(source).expect("parse");
    let flagged: Vec<usize> = private_exports(&tree).iter().map(|(at, _)| *at).collect();
    assert_eq!(flagged, [1]);
}

#[test]
fn an_export_waits_only_while_annotations_continue() {
    let source = "@export\nsignal gone\nvar first\n@export var second\n# @export\nvar third\n";
    assert_eq!(exports(source), ["second"]);
}

#[test]
fn declarations_that_share_a_line_all_count() {
    let found = inputs("@export var a = 1; @export var b = 2; var c\nsignal s; signal t\n");
    assert_eq!(found.exports, ["a", "b"]);
    assert_eq!(found.signals, ["s", "t"]);
}

#[test]
fn an_inner_class_and_text_in_a_string_do_not_count() {
    let source = concat!(
        "const T = \"\"\"\nsignal a\n@export var b\nfunc setup(c, d):\n\"\"\"\n",
        "class Inner:\n\tsignal s\n\t@export var e\n\tfunc setup(f):\n\t\tpass\n",
    );
    assert_eq!(inputs(source), Inputs::default());
}

#[test]
fn an_annotation_ahead_of_a_signal_or_setup_method_does_not_hide_it() {
    let source = concat!(
        "@warning_ignore(\"a\",\n\"b\") signal opened\n",
        "@warning_ignore(\"x\") func setup(a, b):\n\tpass\n",
    );
    assert_eq!(inputs(source).total(), 3);
}

#[test]
fn signature_strings_comments_and_line_breaks_do_not_change_the_parameters() {
    let signatures = [
        "func setup(a, # one, two (three\n\tb, c):\n\tpass\n",
        "func setup(a := \")\", b := 1, c := \",\"):\n\tpass\n",
        "func setup(\n\ta, # it's\n\tb, # say \"hi\n\tc,\n):\n\tpass\n",
        "func setup(a := \"\\\")\", b := \"é,\", c := [1, 2]):\n\tpass\n",
    ];
    for source in signatures {
        assert_eq!(inputs(source).parameters[0].1, ["a", "b", "c"], "{source}");
    }
}
