"""Exercise the development hooks against real Git indexes and ref updates."""

from __future__ import annotations

import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

from .shim import GIT_IDENTITY

HOOKS = Path(__file__).resolve().parents[1] / ".githooks"
ZERO = "0" * 40
RUFF_STAGED = """case "$1" in
  format) shift 2 ;;
  check) shift ;;
  *) exit 1 ;;
esac
[ "$1" != -- ] || shift
[ "$#" = 1 ]
[ "$(cat -- "$1")" = 'x = 1' ]"""
RUST_GATES = [
    "cargo fmt --check",
    "cargo clippy --all-targets --all-features -- -D warnings",
]


class DevHookTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "repo"
        self.root.mkdir()
        self.log = Path(temp.name) / "calls"
        self.env = {**os.environ, **GIT_IDENTITY, "HOST_CHECK_ACTIVE": "1", "HOOK_LOG": str(self.log)}
        self.git("init", "-q")
        self.git("config", "core.hooksPath", "/dev/null")
        for hook in ("pre-commit", "pre-push"):
            self.write(f".githooks/{hook}", (HOOKS / hook).read_text())
        self.write("README.md", "base")
        self.base = self.commit()
        for tool in ("ruff", "ty", "cargo", "python3"):
            self.shim(tool)

    def git(self, *args: str) -> str:
        return subprocess.run(
            ["git", *args], cwd=self.root, env=self.env, capture_output=True, check=True, text=True
        ).stdout.strip()

    def write(self, name: str, content: str) -> None:
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def commit(self) -> str:
        self.git("add", "-A")
        self.git("commit", "-qm", "change")
        return self.git("rev-parse", "HEAD")

    def shim(self, tool: str, body: str = "") -> None:
        # Each tool lives in a separate PATH directory, as with pipx or system packages.
        directory = self.root.parent / tool
        directory.mkdir(exist_ok=True)
        path = directory / tool
        path.write_text(f'#!/bin/sh\nset -eu\nprintf "%s %s\\n" "{tool}" "$*" >> "$HOOK_LOG"\n{body}\n')
        path.chmod(0o755)
        self.env["PATH"] = f"{directory}{os.pathsep}{self.env['PATH']}"

    def hook(self, name: str, stdin: str = "") -> subprocess.CompletedProcess:
        return subprocess.run(
            ["sh", f".githooks/{name}"],
            check=False,
            cwd=self.root,
            env=self.env,
            input=stdin,
            capture_output=True,
            text=True,
        )

    def push(self, base: str = ZERO, head: str | None = None) -> subprocess.CompletedProcess:
        oid = head or self.git("rev-parse", "HEAD")
        return self.hook("pre-push", f"refs/heads/topic {oid} refs/heads/topic {base}\n")

    def calls(self) -> list[str]:
        return self.log.read_text().splitlines() if self.log.exists() else []

    def assert_passed(self, result: subprocess.CompletedProcess) -> None:
        self.assertEqual(result.returncode, 0, result.stderr)

    def stage(self, name: str, staged: str, working: str) -> None:
        self.write(name, staged)
        self.git("add", "--", name)
        self.write(name, working)

    def test_staged_python_path_with_spaces_and_leading_dash(self):
        self.shim("ruff", f'{RUFF_STAGED}\n[ "$1" = "-new file.py" ]')
        self.stage("-new file.py", "x = 1\n", "x = 1\n")
        self.assert_passed(self.hook("pre-commit"))

    def test_unformatted_staged_python_fails_despite_formatted_worktree(self):
        self.shim("ruff", RUFF_STAGED)
        self.stage("a.py", "x=1\n", "x = 1\n")
        self.assertNotEqual(self.hook("pre-commit").returncode, 0)
        self.assertEqual(self.git("show", ":a.py"), "x=1")
        self.assertEqual((self.root / "a.py").read_text(), "x = 1\n")

    def test_formatted_staged_python_passes_despite_unformatted_worktree(self):
        self.shim("ruff", RUFF_STAGED)
        self.stage("a.py", "x = 1\n", "x=1\n")
        self.assert_passed(self.hook("pre-commit"))
        self.assertEqual(self.git("show", ":a.py"), "x = 1")
        self.assertEqual((self.root / "a.py").read_text(), "x=1\n")

    def test_rustfmt_uses_staged_workspace(self):
        self.shim("cargo", '[ "$(cat src/lib.rs)" = "fn good() {}" ]')
        self.stage("src/lib.rs", "fn good() {}\n", "fn bad(){}\n")
        self.assert_passed(self.hook("pre-commit"))
        self.stage("src/lib.rs", "fn bad(){}\n", "fn good() {}\n")
        self.assertNotEqual(self.hook("pre-commit").returncode, 0)

    def test_pre_commit_queues_host_check_once(self):
        self.shim("host-check", 'HOST_CHECK_ACTIVE=1 exec "$@"')
        self.env["HOST_CHECK_ACTIVE"] = "0"
        self.stage("a.py", "x = 1\n", "x = 1\n")
        self.assert_passed(self.hook("pre-commit"))
        self.assertEqual(
            self.calls(),
            [
                "host-check sh .githooks/pre-commit",
                "ruff format --check -- a.py",
                "ruff check -- a.py",
            ],
        )

    def test_pre_push_checks_all_tools_with_separate_path_directories(self):
        self.write("README.md", "docs")
        self.commit()
        self.assert_passed(self.push(self.base))
        self.assertEqual(self.calls(), ["ruff format --check .", "ruff check .", "ty check", *RUST_GATES])

    def test_pre_push_clears_git_environment_for_tests(self):
        self.write("a.py", "x = 1")
        head = self.commit()
        # Stands in for a symlinked temp dir such as macOS /var -> /private/var.
        linked_parent = self.root.parent / "linked"
        linked_parent.symlink_to(self.root.parent, target_is_directory=True)
        fixture = linked_parent / "fixture"
        self.git("init", "-q", str(fixture))
        self.env["GIT_DIR"] = str(self.root / ".git")
        self.env["FIXTURE"] = str(fixture.resolve())
        self.shim("python3", '[ "$(git -C "$FIXTURE" rev-parse --absolute-git-dir)" = "$FIXTURE/.git" ]')
        self.assert_passed(self.push(self.base, head))
        self.assertEqual(self.calls()[-1], "python3 -m unittest")

    def test_pre_push_stops_when_git_environment_lookup_fails(self):
        self.shim("git", '[ "$*" != "rev-parse --local-env-vars" ]')
        result = self.push(self.base, self.base)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.calls(), ["git rev-parse --local-env-vars"])

    def test_pre_push_rejects_unchecked_out_ref(self):
        self.write("crates/lib.rs", "fn f() {}")
        other = self.commit()
        self.git("checkout", "--detach", self.base)
        result = self.push(self.base, other)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("check out the commit being pushed", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_pre_push_accepts_annotated_tag_at_head(self):
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.write("a.py", "x = 1")
        self.commit()
        self.git("tag", "-am", "release", "v1")
        oid = self.git("rev-parse", "v1")
        result = self.hook("pre-push", f"refs/tags/v1 {oid} refs/tags/v1 {ZERO}\n")
        self.assert_passed(result)
        self.assertEqual(self.calls()[-1], "python3 -m unittest")
        self.assertNotIn("cargo test --all-features", self.calls())

    def test_pre_push_rejects_annotated_tag_at_other_commit(self):
        self.git("tag", "-am", "release", "v1")
        self.write("README.md", "new")
        self.commit()
        oid = self.git("rev-parse", "v1")
        result = self.hook("pre-push", f"refs/tags/v1 {oid} refs/tags/v1 {ZERO}\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("check out the commit being pushed", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_pre_push_rejects_tag_without_commit(self):
        self.git("tag", "-am", "blob", "data", "HEAD:README.md")
        oid = self.git("rev-parse", "data")
        result = self.hook("pre-push", f"refs/tags/data {oid} refs/tags/data {ZERO}\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not resolve to a commit", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_pre_push_rejects_dirty_tracked_checkout(self):
        self.write("README.md", "committed")
        self.commit()
        self.write("README.md", "unstaged")
        result = self.push(self.base)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("commit or stash", result.stderr)

    def test_pre_push_rejects_untracked_files(self):
        self.write("README.md", "committed")
        self.commit()
        self.write("newmod.py", "import os\n")
        result = self.push(self.base)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("commit or stash", result.stderr)

    def test_rust_input_pathspec_matches_ci(self):
        pattern = re.compile(r"-- (crates/ [^)]*)\)")
        ci = (HOOKS.parent / ".github/workflows/ci.yml").read_text()
        hook = (HOOKS / "pre-push").read_text()
        squash = lambda text: " ".join(text.replace("\\", " ").split())
        ci_match, hook_match = pattern.search(ci), pattern.search(hook)
        assert ci_match and hook_match
        self.assertEqual(squash(ci_match.group(1)), squash(hook_match.group(1)))

    def test_pre_push_without_main_runs_both_suites(self):
        self.write("a.py", "x = 1")
        self.commit()
        result = self.push()
        self.assert_passed(result)
        self.assertIn("comparison base unavailable", result.stderr)
        self.assertEqual(self.calls()[-2:], ["python3 -m unittest", "cargo test --all-features"])

    def test_pre_push_new_ref_uses_main_base_and_preserves_queued_input(self):
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.write("a.py", "x = 1")
        self.commit()
        self.shim("host-check", 'HOST_CHECK_ACTIVE=1 exec "$@"')
        self.env["HOST_CHECK_ACTIVE"] = "0"
        self.assert_passed(self.push())
        self.assertEqual(self.calls()[0], "host-check sh .githooks/pre-push")
        self.assertEqual(self.calls()[-1], "python3 -m unittest")
        self.assertNotIn("cargo test --all-features", self.calls())

    def test_pre_push_uses_remote_tip_not_main(self):
        self.write("crates/lib.rs", "fn f() {}")
        head = self.commit()
        self.git("update-ref", "refs/remotes/origin/main", head)
        self.assert_passed(self.push(self.base))
        self.assertEqual(self.calls()[-1], "cargo test --all-features")
        self.assertNotIn("python3 -m unittest", self.calls())

    def test_pre_push_runs_rust_for_clippy_config(self):
        self.write("clippy.toml", "cognitive-complexity-threshold = 6")
        self.commit()
        self.assert_passed(self.push(self.base))
        self.assertEqual(self.calls()[-1], "cargo test --all-features")
        self.assertNotIn("python3 -m unittest", self.calls())

    def test_pre_push_runs_both_suites_for_shared_assets(self):
        base = self.base
        for asset in ("data/analyze_scripts.gd", "templates/pre-commit", "templates/pre-push"):
            with self.subTest(asset=asset):
                self.write(f"src/godot_guard/{asset}", "changed")
                head = self.commit()
                self.assert_passed(self.push(base))
                base = head
                self.assertEqual(self.calls()[-2:], ["python3 -m unittest", "cargo test --all-features"])
