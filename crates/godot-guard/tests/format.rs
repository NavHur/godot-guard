//! `godot-guard format` and the gate's format step refuse output that loses a comment.

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::process::{Command, Output};

use common::Repo;

/// gdformat joins the annotation to its variable and drops the comment between them.
const LOSES_A_COMMENT: &str = "@export # why\nvar x = 1\n";
const MISSING: &str = "a.gd: Failed to format,some comments are missing in formatted code\n";

fn repo(gdformatrc: Option<&str>) -> Repo {
    let repo = Repo::new(
        &[("a.gd", LOSES_A_COMMENT)],
        Some("rules:\n  analyzer-config: off\n"),
    );
    if let Some(text) = gdformatrc {
        repo.write("gdformatrc", text);
    }
    repo
}

fn script(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path("a.gd")).unwrap()
}

#[test]
fn format_leaves_a_script_whose_comment_it_would_drop() {
    for config in [None, Some("safety_checks: null\n")] {
        let repo = repo(config);
        let ran = repo.run(&["format"]);
        assert_eq!(ran.status, 1);
        assert!(ran.stderr.contains(MISSING), "{}", ran.stderr);
        assert_eq!(script(&repo), LOSES_A_COMMENT);
    }
}

#[test]
fn the_gate_names_the_script_whose_comment_would_be_dropped() {
    let ran = repo(None).run(&["gate", "--fast"]);
    assert_eq!(ran.status, 1);
    assert!(ran.stderr.contains(MISSING), "{}", ran.stderr);
}

#[test]
fn a_project_can_turn_the_checks_off() {
    let repo = repo(Some("safety_checks: false\n"));
    assert_eq!(repo.run(&["format"]).status, 0);
    assert_eq!(script(&repo), "@export var x = 1\n");
}

#[test]
fn format_refuses_to_drop_a_comment_whose_text_another_comment_holds() {
    for (first, second) in [("# why", "# why"), ("# why", "# why not")] {
        let source = format!("@export {first}\nvar x = 1\n{second}\nvar y = 2\n");
        let repo = repo(None);
        repo.write("a.gd", &source);
        let ran = repo.run(&["format"]);
        assert_eq!(ran.status, 1, "{second}");
        assert!(ran.stderr.contains(MISSING), "{}", ran.stderr);
        assert_eq!(script(&repo), source);
    }
}

#[test]
fn format_keeps_inline_comments_it_joins_onto_one_line() {
    let repo = repo(None);
    repo.write("a.gd", "var x = [  # why\n\t1,  # why\n]\n");
    let ran = repo.run(&["format"]);
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(script(&repo).matches("# why").count(), 2);
}

#[test]
fn format_requotes_a_unique_node_path() {
    let repo = repo(None);
    repo.write("a.gd", "var a = %'q'\nvar b = $%'q'\n");
    let ran = repo.run(&["format"]);
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(script(&repo), "var a = %\"q\"\nvar b = $%\"q\"\n");
}

#[test]
fn format_reads_is_not_only_as_whole_words() {
    let source = "func f(x):\n\treturn x is notes or x is not_a.b or x is not Node\n";
    let repo = repo(None);
    repo.write("a.gd", source);
    assert_eq!(repo.run(&["format"]).status, 0);
    assert_eq!(script(&repo), source);
}

#[test]
fn format_keeps_the_comments_around_a_folded_dictionary_value() {
    let numbers = "11111111111111111111111111111111, 22222222222222222222222222222222, 33333333333333333333333333333333";
    let source = format!("var q = {{\n\t# one\n\t\"a\": [{numbers}],\n\t# two\n\t\"b\": 1,\n}}\n");
    let repo = repo(None);
    repo.write("a.gd", &source);
    assert_eq!(repo.run(&["format"]).status, 0);
    let elements = numbers.replace(", ", ",\n\t\t");
    assert_eq!(
        script(&repo),
        format!(
            "var q = {{\n\t# one\n\t\"a\":\n\t[\n\t\t{elements}\n\t],\n\t# two\n\t\"b\": 1,\n}}\n"
        )
    );
}

#[test]
fn format_splits_other_keywords_from_an_adjacent_word_as_gdtoolkit_does() {
    let repo = repo(None);
    repo.write("a.gd", "extendsNode\nvar a = 1 or2\nvar b = 1 asNode\n");
    let ran = repo.run(&["format"]);
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(
        script(&repo),
        "extends Node\nvar a = 1 or 2\nvar b = 1 as Node\n"
    );
}

/// `godot-guard format` in a process that cannot write a file past `bytes`, which fails partway through a
/// longer one as a full disk does.
fn format_with_file_size_limit(repo: &Repo, bytes: libc::rlim_t) -> Output {
    let limit = libc::rlimit {
        rlim_cur: bytes,
        rlim_max: bytes,
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_godot-guard"));
    command.arg("format").current_dir(&repo.root);
    // SAFETY: both calls are async-signal-safe. Ignoring SIGXFSZ makes the write fail instead of killing.
    unsafe {
        command.pre_exec(move || {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            match libc::setrlimit(libc::RLIMIT_FSIZE, &limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    command.output().unwrap()
}

#[test]
fn a_failed_write_keeps_the_script_and_is_not_called_reformatted() {
    let source = "var x=1\n".repeat(2000);
    let repo = repo(None);
    repo.write("a.gd", &source);
    let names = || {
        let entries = fs::read_dir(&repo.root).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = names();
    let ran = format_with_file_size_limit(&repo, 4096);
    assert!(script(&repo) == source, "the script changed");
    assert_eq!(names(), before);
    assert_eq!(ran.status.code(), Some(1));
    let stderr = String::from_utf8(ran.stderr).unwrap();
    assert!(
        stderr.contains("Cannot open file 'a.gd': File too large"),
        "{stderr}"
    );
    assert_eq!(
        String::from_utf8(ran.stdout).unwrap(),
        "0 files reformatted, 1 file left unchanged.\n"
    );
}

#[test]
fn format_keeps_a_scripts_mode_and_the_link_to_it() {
    let repo = repo(None);
    let shared = repo.write("shared/real.txt", "var x=1\n");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o664)).unwrap();
    fs::remove_file(repo.path("a.gd")).unwrap();
    symlink("shared/real.txt", repo.path("a.gd")).unwrap();
    let ran = repo.run(&["format"]);
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(
        fs::read_link(repo.path("a.gd")).unwrap().to_str(),
        Some("shared/real.txt")
    );
    assert_eq!(fs::read_to_string(&shared).unwrap(), "var x = 1\n");
    let mode = fs::metadata(&shared).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o664);
}
