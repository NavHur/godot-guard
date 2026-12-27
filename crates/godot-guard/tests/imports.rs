//! The gate's import step: a failed import fails every gate until it is fixed, though Godot prints the error
//! only once. The tests at the end run a real Godot, and only when GG_REAL_GODOT is set.

mod common;

use common::shim::{CLEAN, Shim};
use common::{Repo, Run, strict_project};

const IMPORT_ONLY: &str = "gate: {format: false, lint: false, analyzer: false, smoke: false}\n";
const FILE_CACHE: &str = ".godot/editor/filesystem_cache10";

/// What Godot 4.7.1 writes beside a sound it could not import.
const FAILED: &str = "[remap]\n\nimporter=\"oggvorbisstr\"\ntype=\"AudioStreamOggVorbis\"\nuid=\"uid://c1xq0r4mtkq4a\"\nvalid=false\n\n[deps]\n\nsource_file=\"res://bad.ogg\"\n\n[params]\n\nloop=false\n";

const ICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"><rect width=\"4\" height=\"4\"/></svg>\n";

/// A project whose gate only checks and imports, with a fake Godot that runs `extra`.
fn importing(files: &[(&str, &str)], extra: &str) -> Shim {
    let shim = Shim::new();
    shim.repo.write(".godot-guard.yml", IMPORT_ONLY);
    for (name, text) in files {
        shim.repo.write(name, text);
    }
    shim.godot(0, extra);
    shim
}

#[test]
fn an_asset_marked_as_failed_fails_an_import_that_prints_nothing() {
    let files = [
        ("art/bad.ogg", "OggS not"),
        ("art/bad.ogg.import", FAILED),
        ("art/good.ogg", "OggS"),
        ("art/good.ogg.import", "[remap]\n\nimporter=\"keep\"\n"),
    ];
    let shim = importing(&files, "");
    for jobs in ["1", "2"] {
        let run = shim.run(&["gate", "--jobs", jobs]);
        assert_eq!(run.status, 1, "{run:?}");
        let message = "art/bad.ogg: Godot could not import this file and will not try again. Fix it, then \
                       delete the valid=false line in art/bad.ogg.import\n";
        let (_, printed) = run.stdout.split_once("== import\n").unwrap();
        assert!(printed.starts_with(message), "{run:?}");
        assert!(!printed.contains("good.ogg"), "{run:?}");
    }
}

#[test]
fn an_asset_that_godot_does_not_scan_may_be_marked_as_failed() {
    let files = [
        (".hidden/bad.ogg", "OggS not"),
        (".hidden/bad.ogg.import", FAILED),
        ("raw/.gdignore", ""),
        ("raw/sounds/bad.ogg", "OggS not"),
        ("raw/sounds/bad.ogg.import", FAILED),
        ("other/project.godot", ""),
        ("other/bad.ogg", "OggS not"),
        ("other/bad.ogg.import", FAILED),
        ("deleted.ogg.import", FAILED),
    ];
    let run = importing(&files, "").run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
}

#[test]
fn only_a_failed_import_makes_the_next_one_read_every_file_again() {
    let project = [(FILE_CACHE, "cached"), (".godot/uid_cache.bin", "ids")];
    let cached = |shim: &Shim, name: &str| shim.repo.root.join(name).exists();

    let passing = importing(&project, "");
    assert_eq!(passing.run(&["gate"]).status, 0);
    assert!(cached(&passing, FILE_CACHE));

    let failing = importing(
        &project,
        "echo 'ERROR: Parse Error. [Resource file res://a.tscn:3]'",
    );
    assert_eq!(failing.run(&["gate"]).status, 1);
    assert!(!cached(&failing, FILE_CACHE));
    assert!(cached(&failing, ".godot/uid_cache.bin"));
}

/// A project to import under a real Godot.
fn real_project(files: &[(&str, &str)]) -> Option<Repo> {
    if std::env::var_os("GG_REAL_GODOT").is_none() {
        eprintln!("skipped: set GG_REAL_GODOT to import under Godot");
        return None;
    }
    Some(Repo::new(files, Some(IMPORT_ONLY)))
}

/// Two gates of a project under a real Godot, with nothing changed in between.
fn two_real_gates(files: &[(&str, &str)]) -> Option<[Run; 2]> {
    let repo = real_project(files)?;
    Some([repo.run(&["gate"]), repo.run(&["gate"])])
}

#[test]
fn a_real_import_fails_again_while_its_asset_or_scene_is_broken() {
    let conflict = "[gd_scene format=3]\n\n<<<<<<< HEAD\n[node name=\"A\" type=\"Node\"]\n";
    let cases = [
        &[("a.gd", CLEAN), ("bad.ogg", "OggS not")][..],
        &[("a.gd", CLEAN), ("other.tscn", conflict)],
        &[
            ("a.gd", CLEAN),
            ("bad.ogg", "OggS not"),
            ("bad.ogg.import", FAILED),
        ],
    ];
    for files in cases {
        let Some(gates) = two_real_gates(files) else {
            return;
        };
        for gate in gates {
            assert_eq!(gate.status, 1, "{gate:?}");
        }
    }
}

/// The step's message says how: fix the asset and delete the line that marks it.
#[test]
fn a_real_import_passes_once_its_asset_is_fixed_and_no_longer_marked() {
    let Some(repo) = real_project(&[("a.gd", CLEAN), ("icon.svg", "<svg")]) else {
        return;
    };
    assert_eq!(repo.run(&["gate"]).status, 1);
    let settings = std::fs::read_to_string(repo.path("icon.svg.import")).unwrap();
    assert!(settings.contains("valid=false\n"), "{settings}");
    repo.write("icon.svg", ICON);
    repo.write("icon.svg.import", &settings.replace("valid=false\n", ""));
    let fixed = repo.run(&["gate"]);
    assert_eq!(fixed.status, 0, "{fixed:?}");
}

/// An autoload that preloads art fails a fresh checkout's first import, which loads it before the art.
#[test]
fn a_real_import_that_only_fails_on_a_fresh_checkout_passes_the_next_time() {
    let project = format!(
        "{}\n[autoload]\n\nArt=\"*res://art.gd\"\n",
        strict_project()
    );
    let files = [
        ("project.godot", project.as_str()),
        (
            "art.gd",
            "extends Node\n\nconst ICON: Texture2D = preload(\"res://icon.svg\")\n",
        ),
        ("icon.svg", ICON),
    ];
    if let Some([_, second]) = two_real_gates(&files) {
        assert_eq!(second.status, 0, "{second:?}");
    }
}
