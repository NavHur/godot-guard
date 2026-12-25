//! How the Resource map reads a script's parent and class name from its text.

mod common;

use common::Repo;
use godot_guard::resource_map::ResourceMap;
use godot_guard::scripts::Scripts;

/// Whether a script at scripts/item.gd is a Resource, where scripts/base.gd extends Resource.
fn is_resource(source: &str) -> bool {
    let base = ("scripts/base.gd", "class_name Base; extends Resource\n");
    let repo = Repo::new(&[base], None);
    ResourceMap::new(&Scripts::new(), &repo.root, None).is_resource("scripts/item.gd", source)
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
        "@icon(\n\t\"res://a.png\"\n) extends Resource\n",
        "class_name Item; extends Resource\n",
        "@tool; class_name Item ;extends Base\n",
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
        "var s = \"; extends Resource\" # ; extends Resource\n",
        "class Inner extends Resource:\n\tpass\n",
        "class Inner:\n\textends Resource\n",
    ];
    for source in sources {
        assert!(!is_resource(source), "{source}");
    }
}
