//! Which scripts a selection resolves to, and which arguments it skips and why, in-process.

mod common;

use std::fs;
use std::os::unix::fs::symlink;

use common::Repo;
use common::shim::CLEAN;
use godot_guard::selection::{Extent, Scope, Selection, Skipped, resolve};

const HIDDEN: &str = "hidden directories are not scanned";
const EXCLUDED: &str = "it matches exclude";

/// scripts/d.gd is scanned; scripts/gen is excluded, scripts/.hidden is hidden, and notes.txt is no script.
fn directories() -> Repo {
    let files = [
        "a.gd",
        "scripts/d.gd",
        "scripts/gen/e.gd",
        "scripts/.hidden/f.gd",
        "scripts/notes.txt",
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|name| (*name, CLEAN)).collect();
    Repo::new(&files, Some("paths: [.]\nexclude: [scripts/gen]\n"))
}

fn arguments(repo: &Repo, names: &[&str]) -> Scope {
    let files: Vec<String> = names.iter().map(|name| repo.path(name)).collect();
    resolve(&repo.config(), Selection::Files(&files)).unwrap()
}

fn skipped(path: &str, reason: &'static str) -> Skipped {
    Skipped {
        path: path.to_owned(),
        reason,
    }
}

fn link(repo: &Repo, name: &str, target: &str) {
    let path = repo.root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(target, path).unwrap();
}

#[test]
fn no_arguments_cover_every_scanned_script() {
    let scope = resolve(&directories().config(), Selection::Files(&[])).unwrap();
    assert_eq!(scope.scripts, ["a.gd", "scripts/d.gd"]);
    assert!(scope.is_full());
    assert_eq!(scope.skipped, []);
}

#[test]
fn a_directory_expands_to_its_scanned_scripts() {
    let repo = directories();
    let scope = arguments(&repo, &["scripts", "a.gd"]);
    assert_eq!(scope.scripts, ["a.gd", "scripts/d.gd"]);
    assert_eq!(scope.extent, Extent::Arguments);
    assert!(!scope.is_full());
    assert_eq!(scope.skipped, []);
}

#[test]
fn hidden_and_excluded_arguments_are_skipped_in_argument_order() {
    let repo = directories();
    let names = [
        "scripts/gen/e.gd",
        "scripts/.hidden",
        "scripts/gen",
        "scripts/.hidden/f.gd",
    ];
    let scope = arguments(&repo, &names);
    assert_eq!(scope.scripts, Vec::<String>::new());
    assert_eq!(
        scope.skipped,
        [
            skipped("scripts/gen/e.gd", EXCLUDED),
            skipped("scripts/.hidden", HIDDEN),
            skipped("scripts/gen", EXCLUDED),
            skipped("scripts/.hidden/f.gd", HIDDEN),
        ]
    );
    assert_eq!(
        scope.skipped[1].to_string(),
        "skipping scripts/.hidden: hidden directories are not scanned"
    );
}

/// `paths` and `exclude` see the link's path, not its target's: alias/gen is not scripts/gen.
#[test]
fn a_symlink_below_the_root_keeps_its_own_path() {
    let repo = directories();
    link(&repo, "alias", "scripts");
    link(&repo, "alias.gd", "a.gd");
    let scope = arguments(&repo, &["alias", "alias.gd"]);
    assert_eq!(scope.scripts, ["alias.gd", "alias/d.gd", "alias/gen/e.gd"]);
    assert_eq!(scope.skipped, []);
}

#[test]
fn links_in_hidden_or_excluded_directories_are_skipped() {
    let repo = directories();
    link(&repo, ".hidden/alias.gd", "../a.gd");
    link(&repo, ".hidden/directory", "../scripts");
    link(&repo, "scripts/gen/alias.gd", "../d.gd");
    let names = [
        ".hidden/alias.gd",
        ".hidden/directory",
        ".hidden/directory/d.gd",
        "scripts/gen/alias.gd",
    ];
    let scope = arguments(&repo, &names);
    assert_eq!(scope.scripts, Vec::<String>::new());
    assert_eq!(
        scope.skipped,
        [
            skipped(".hidden/alias.gd", HIDDEN),
            skipped(".hidden/directory", HIDDEN),
            skipped(".hidden/directory/d.gd", HIDDEN),
            skipped("scripts/gen/alias.gd", EXCLUDED),
        ]
    );
}

#[test]
fn arguments_that_select_nothing_leave_an_empty_subset_without_notes() {
    let repo = directories();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("o.gd"), CLEAN).unwrap();
    let files = [
        repo.path("missing.gd"),
        repo.path("scripts/notes.txt"),
        outside.path().join("o.gd").to_string_lossy().into_owned(),
    ];
    let scope = resolve(&repo.config(), Selection::Files(&files)).unwrap();
    assert_eq!(scope.scripts, Vec::<String>::new());
    assert_eq!(scope.extent, Extent::Arguments);
    assert_eq!(scope.skipped, []);
}

#[test]
fn a_configured_path_that_does_not_exist_is_an_error_for_every_selection() {
    for (path, hint) in [("script", ""), ("scripts/**", "not globs")] {
        let repo = Repo::new(
            &[("scripts/a.gd", CLEAN)],
            Some(&format!("paths: ['{path}']\n")),
        );
        let files = [repo.path("scripts/a.gd")];
        for selection in [
            Selection::Files(&[]),
            Selection::Files(&files),
            Selection::Staged,
        ] {
            let error = resolve(&repo.config(), selection).unwrap_err().to_string();
            assert!(
                error.contains(&format!("'{path}' does not exist")),
                "{error}"
            );
            assert!(error.contains(hint), "{error}");
        }
    }
}

#[test]
fn a_configured_path_that_can_select_no_script_is_an_error() {
    let files = [
        (".hidden/a.gd", CLEAN),
        ("addons/x/b.gd", CLEAN),
        ("scripts/notes.txt", ""),
    ];
    for (path, reason) in [
        (".hidden", HIDDEN),
        ("addons", EXCLUDED),
        ("addons/x/b.gd", EXCLUDED),
        ("scripts/notes.txt", "not a .gd script"),
    ] {
        let repo = Repo::new(&files, Some(&format!("paths: ['{path}']\n")));
        let error = resolve(&repo.config(), Selection::Files(&[]))
            .unwrap_err()
            .to_string();
        assert!(error.contains(path) && error.contains(reason), "{error}");
    }
}

#[test]
fn a_configured_directory_without_scripts_is_valid() {
    let repo = Repo::new(&[("scripts/notes.txt", "")], Some("paths: [scripts]\n"));
    let scope = resolve(&repo.config(), Selection::Files(&[])).unwrap();
    assert_eq!(scope.scripts, Vec::<String>::new());
}
