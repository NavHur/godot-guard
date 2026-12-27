//! `godot-guard format` and the gate's format step refuse output that loses a comment.

mod common;

use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::ffi::{CStr, CString};
use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
#[cfg(target_os = "linux")]
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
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

/// `godot-guard format` in a process that `restrict` has limited before it starts.
///
/// # Safety
/// `restrict` runs between fork and exec, so it may make only async-signal-safe calls.
unsafe fn format_restricted(
    repo: &Repo,
    restrict: impl FnMut() -> std::io::Result<()> + Send + Sync + 'static,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_godot-guard"));
    command.arg("format").current_dir(&repo.root);
    // SAFETY: the caller's promise about `restrict` is the one `pre_exec` asks for.
    unsafe {
        command.pre_exec(restrict);
    }
    command.output().unwrap()
}

/// `godot-guard format` in a process that cannot write a file past `bytes`, which fails partway through a
/// longer one as a full disk does.
fn format_with_file_size_limit(repo: &Repo, bytes: libc::rlim_t) -> Output {
    let limit = libc::rlimit {
        rlim_cur: bytes,
        rlim_max: bytes,
    };
    // SAFETY: both calls are async-signal-safe. Ignoring SIGXFSZ makes the write fail instead of killing.
    unsafe {
        format_restricted(repo, move || {
            if libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            match libc::setrlimit(libc::RLIMIT_FSIZE, &limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        })
    }
}

/// `godot-guard format` in a process whose calls of the system calls `numbers` fail with EPERM, as `fchown`
/// does on another user's script. A seccomp filter does this without a second user.
#[cfg(target_os = "linux")]
fn format_refusing(repo: &Repo, numbers: &[libc::c_long]) -> Output {
    let refusal = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    format_filtered(repo, numbers, refusal)
}

/// `godot-guard format` in a process where seccomp filters take `action` on each of the system calls `numbers`.
#[cfg(target_os = "linux")]
fn format_filtered(repo: &Repo, numbers: &[libc::c_long], action: u32) -> Output {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let filter_for = |number: &libc::c_long| {
        [
            // The system call's number is at the start of the data that the filter reads.
            statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
            libc::sock_filter {
                jf: 1,
                ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, *number as u32)
            },
            statement(libc::BPF_RET | libc::BPF_K, action),
            statement(libc::BPF_RET | libc::BPF_K, libc::SECCOMP_RET_ALLOW),
        ]
    };
    let mut filters: Vec<_> = numbers.iter().map(filter_for).collect();
    // SAFETY: `prctl` is a plain system call, and the filters it reads live in the closure.
    unsafe {
        format_restricted(repo, move || {
            // An unprivileged process may install a filter only after giving up new privileges.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            filters.iter_mut().try_for_each(|filter| install(filter))
        })
    }
}

/// Add `filter` to this process's seccomp filters. It makes only one system call, so it may run before exec.
#[cfg(target_os = "linux")]
fn install(filter: &mut [libc::sock_filter]) -> std::io::Result<()> {
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: the program points at the filter, which outlives the call.
    match unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The names in `directory`, in order.
fn names(directory: &Path) -> Vec<OsString> {
    let entries = fs::read_dir(directory).unwrap();
    let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    names
}

/// Run `format` on a long unformatted script, and require that it fails with `error` and changes nothing.
fn assert_failed_format_keeps_the_script(format: impl FnOnce(&Repo) -> Output, error: &str) {
    let source = "var x=1\n".repeat(2000);
    let repo = repo(None);
    repo.write("a.gd", &source);
    let before = names(&repo.root);
    let ran = format(&repo);
    assert!(script(&repo) == source, "the script changed");
    assert_eq!(names(&repo.root), before);
    assert_eq!(ran.status.code(), Some(1));
    let stderr = String::from_utf8(ran.stderr).unwrap();
    assert!(
        stderr.contains(&format!("Cannot open file 'a.gd': {error}")),
        "{stderr}"
    );
    assert_eq!(
        String::from_utf8(ran.stdout).unwrap(),
        "0 files reformatted, 1 file left unchanged.\n"
    );
}

#[test]
fn a_failed_write_keeps_the_script_and_is_not_called_reformatted() {
    assert_failed_format_keeps_the_script(
        |repo| format_with_file_size_limit(repo, 4096),
        "File too large",
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_script_whose_owner_cannot_be_kept_is_left_alone() {
    assert_failed_format_keeps_the_script(
        |repo| format_refusing(repo, &[libc::SYS_fchown]),
        "Operation not permitted",
    );
}

#[cfg(target_os = "linux")]
const ACCESS_ACL: &CStr = c"system.posix_acl_access";
#[cfg(target_os = "linux")]
const DEFAULT_ACL: &CStr = c"system.posix_acl_default";

/// An ACL as Linux stores it: the owner reads and writes, the user 65534 reads, the group and others get
/// nothing. A file with it has mode 0640, though its group may not read it.
#[cfg(target_os = "linux")]
fn one_reader_acl() -> Vec<u8> {
    const NO_ID: u32 = u32::MAX;
    let entries: [(u16, u16, u32); 5] = [
        (0x01, 6, NO_ID), // the owner
        (0x02, 4, 65534), // a named user
        (0x04, 0, NO_ID), // the owning group
        (0x10, 4, NO_ID), // the mask
        (0x20, 0, NO_ID), // others
    ];
    let mut acl = 2_u32.to_le_bytes().to_vec(); // the version
    for (tag, permissions, id) in entries {
        acl.extend(tag.to_le_bytes());
        acl.extend(permissions.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    acl
}

#[cfg(target_os = "linux")]
fn set_acl(path: &Path, name: &CStr, acl: &[u8]) {
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: both strings end in NUL, and the length is that of the value.
    let set = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            acl.as_ptr().cast(),
            acl.len(),
            0,
        )
    };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
}

/// The access ACL of the file at `path`, if it has one beyond its mode.
#[cfg(target_os = "linux")]
fn access_acl(path: &Path) -> Option<Vec<u8>> {
    acl_of(path, ACCESS_ACL)
}

#[cfg(target_os = "linux")]
fn acl_of(path: &Path, name: &CStr) -> Option<Vec<u8>> {
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut acl = [0_u8; 256];
    // SAFETY: both strings end in NUL, and the length is that of the buffer.
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            acl.as_mut_ptr().cast(),
            acl.len(),
        )
    };
    let Ok(size) = usize::try_from(size) else {
        let error = std::io::Error::last_os_error();
        assert_eq!(error.raw_os_error(), Some(libc::ENODATA), "{error}");
        return None;
    };
    Some(acl[..size].to_vec())
}

#[cfg(target_os = "linux")]
#[test]
fn format_keeps_a_scripts_access_acl() {
    let repo = repo(None);
    let path = repo.write("a.gd", "var x=1\n");
    set_acl(&path, ACCESS_ACL, &one_reader_acl());
    let ran = repo.run(&["format"]);
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(script(&repo), "var x = 1\n");
    assert_eq!(access_acl(&path), Some(one_reader_acl()));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[cfg(target_os = "linux")]
#[test]
fn format_gives_a_script_no_acl_from_its_directory() {
    let repo = repo(None);
    let path = repo.write("a.gd", "var x=1\n");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    // Set after the script exists, so that only a new file inherits it.
    set_acl(&repo.root, DEFAULT_ACL, &one_reader_acl());
    let before = names(&repo.root);
    let ran = repo.run(&["format"]);
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(script(&repo), "var x = 1\n");
    assert_eq!(names(&repo.root), before);
    assert_eq!(access_acl(&path), None);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_script_whose_acl_cannot_be_kept_is_left_alone() {
    assert_failed_format_keeps_the_script(
        |repo| {
            let path = repo.root.join("a.gd");
            set_acl(&path, ACCESS_ACL, &one_reader_acl());
            let ran = format_refusing(repo, &[libc::SYS_fsetxattr]);
            assert_eq!(access_acl(&path), Some(one_reader_acl()));
            ran
        },
        "Operation not permitted",
    );
}

/// Killed as it sets the ACL, the last step, the format leaves its staging directory to be read.
#[cfg(target_os = "linux")]
#[test]
fn a_replacement_is_private_and_has_its_mode_before_its_acl() {
    let repo = repo(None);
    let path = repo.write("a.gd", "var x=1\n");
    set_acl(&path, ACCESS_ACL, &one_reader_acl());
    set_acl(&repo.root, DEFAULT_ACL, &one_reader_acl());
    let before = names(&repo.root);

    let kill = libc::SECCOMP_RET_KILL_PROCESS;
    let ran = format_filtered(&repo, &[libc::SYS_fsetxattr], kill);

    assert_eq!(ran.status.signal(), Some(libc::SIGSYS));
    let mut left = names(&repo.root);
    left.retain(|name| !before.contains(name));
    let [staging] = &left[..] else {
        panic!("one staging directory, not {left:?}")
    };
    assert!(staging.as_bytes().starts_with(b".gdformat-"));
    let staging = repo.root.join(staging);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&staging), access_acl(&staging)), (0o700, None));
    assert_eq!(acl_of(&staging, DEFAULT_ACL), None);
    let replacement = staging.join(&names(&staging)[0]);
    assert_eq!(
        (mode(&replacement), access_acl(&replacement)),
        (0o640, None)
    );
}

/// The system calls that remove a directory.
#[cfg(target_os = "linux")]
const DIRECTORY_REMOVALS: &[libc::c_long] = &[
    libc::SYS_unlinkat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_rmdir,
];

/// Require that `stderr` names the one staging directory left in `repo`, and why it is still there.
#[cfg(target_os = "linux")]
fn assert_reports_the_staging_directory(repo: &Repo, stderr: &str) {
    let mut left = names(&repo.root);
    left.retain(|name| name.as_bytes().starts_with(b".gdformat-"));
    let [staging] = &left[..] else {
        panic!("one staging directory, not {left:?}")
    };
    let report = stderr
        .lines()
        .find(|line| line.starts_with("gdformat: cannot remove a staging directory: "))
        .unwrap_or_else(|| panic!("no cleanup error in {stderr}"));
    assert!(report.contains(staging.to_str().unwrap()), "{report}");
    assert!(report.contains("Operation not permitted"), "{report}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_staging_directory_that_cannot_be_removed_is_reported() {
    let repo = repo(None);
    repo.write("a.gd", "var x=1\n");
    let ran = format_refusing(&repo, DIRECTORY_REMOVALS);
    let stderr = String::from_utf8(ran.stderr).unwrap();
    assert_eq!(ran.status.code(), Some(0), "{stderr}");
    assert_eq!(script(&repo), "var x = 1\n");
    let stdout = String::from_utf8(ran.stdout).unwrap();
    assert!(stdout.contains("1 file reformatted"), "{stdout}");
    assert_reports_the_staging_directory(&repo, &stderr);
}

#[cfg(target_os = "linux")]
#[test]
fn a_cleanup_error_does_not_replace_the_write_error() {
    let repo = repo(None);
    let path = repo.write("a.gd", "var x=1\n");
    set_acl(&path, ACCESS_ACL, &one_reader_acl());
    let refused = [DIRECTORY_REMOVALS, &[libc::SYS_fsetxattr]].concat();
    let ran = format_refusing(&repo, &refused);
    let stderr = String::from_utf8(ran.stderr).unwrap();
    assert_eq!(ran.status.code(), Some(1), "{stderr}");
    assert_eq!(script(&repo), "var x=1\n");
    assert!(
        stderr.contains("Cannot open file 'a.gd': Operation not permitted"),
        "{stderr}"
    );
    assert_reports_the_staging_directory(&repo, &stderr);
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

#[test]
fn a_byte_order_mark_does_not_hide_a_gdformatrcs_first_setting() {
    let repo = repo(Some("\u{feff}use_spaces: 2\n"));
    repo.write("a.gd", "func f():\n\tpass\n");
    assert_eq!(repo.run(&["format"]).status, 0);
    assert_eq!(script(&repo), "func f():\n  pass\n");
}
