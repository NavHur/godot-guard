"""Regression checks for the required CI jobs and Rust change detection."""

from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

from .shim import GIT_IDENTITY

WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"


def cache_step(job):
    return next(step for step in job["steps"] if step.get("uses", "").startswith("Swatinem/rust-cache@"))


class CiWorkflowTest(unittest.TestCase):
    def setUp(self):
        self.jobs = yaml.safe_load(WORKFLOW.read_text())["jobs"]

    def test_guardrails_run_in_required_python_matrix(self):
        test = self.jobs["test"]
        self.assertEqual(test["strategy"]["matrix"]["python-version"], ["3.9", "3.13"])
        commands = {step.get("run"): step for step in test["steps"]}
        self.assertIn("python -m unittest", commands)
        for command in (
            ".venv/bin/ruff format --check .",
            ".venv/bin/ruff check .",
            ".venv/bin/ty check",
            "cargo fmt --check",
            "cargo clippy --all-targets --all-features -- -D warnings",
        ):
            with self.subTest(command=command):
                self.assertIn("matrix.python-version == '3.13'", commands[command]["if"])
                self.assertFalse(commands[command].get("continue-on-error", False))
        checks = next(step for step in test["steps"] if step.get("uses", "").startswith("NavHur/actions/checks@"))
        self.assertIn("matrix.python-version == '3.13'", checks["if"])
        self.assertEqual(checks["with"]["scope"], "tree")
        self.assertFalse(checks.get("continue-on-error", False))
        self.assertEqual(checks["uses"], "NavHur/actions/checks@953f504f78b85bf5c1dd51979f0ec98f827d0dd9")

    def test_pr_rust_cache_matches_main_cache(self):
        pr, main = self.jobs["test"], self.jobs["rust"]
        self.assertEqual(pr["runs-on"], main["runs-on"])
        pr_cache, main_cache = cache_step(pr), cache_step(main)
        self.assertEqual(pr_cache["uses"], main_cache["uses"])
        self.assertTrue(pr_cache["with"]["shared-key"])
        self.assertEqual(pr_cache["with"]["shared-key"], main_cache["with"]["shared-key"])
        self.assertIs(pr_cache["with"]["save-if"], False)
        self.assertIsNot(main_cache["with"].get("save-if"), False)


class RustDetectorTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.output = self.root / ".git" / "output"
        jobs = yaml.safe_load(WORKFLOW.read_text())["jobs"]
        self.script = next(step["run"] for job in jobs.values() for step in job["steps"] if step.get("id") == "rust")
        self.git("init", "-q")
        self.git("config", "core.hooksPath", "/dev/null")
        self.git("commit", "--allow-empty", "-qm", "base")
        self.base = self.git("rev-parse", "HEAD")

    def git(self, *args: str) -> str:
        return subprocess.run(
            ["git", *args],
            cwd=self.root,
            env={**os.environ, **GIT_IDENTITY},
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()

    def detect(self, base: str) -> subprocess.CompletedProcess:
        self.output.write_text("")
        return subprocess.run(
            ["bash", "-e", "-o", "pipefail", "-c", self.script],
            check=False,
            cwd=self.root,
            env={**os.environ, "BASE": base, "GITHUB_OUTPUT": str(self.output)},
            capture_output=True,
            text=True,
        )

    def test_diff_failure_fails_detection(self):
        result = self.detect("nonexistent-base")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.output.read_text(), "")

    def test_unchanged_rust_skips_lint(self):
        result = self.detect(self.base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.output.read_text(), "")

    def test_clippy_config_triggers_rust_lint(self):
        (self.root / "clippy.toml").write_text("cognitive-complexity-threshold = 6")
        self.git("add", ".")
        self.git("commit", "-qm", "clippy")
        result = self.detect(self.base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.output.read_text(), "changed=true\n")

    def test_shared_inputs_trigger_rust_lint(self):
        base = self.base
        for asset in ("data/analyze_scripts.gd", "templates/pre-commit", "templates/pre-push"):
            with self.subTest(asset=asset):
                path = self.root / "src/godot_guard" / asset
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("changed")
                self.git("add", ".")
                self.git("commit", "-qm", asset)
                result = self.detect(base)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.output.read_text(), "changed=true\n")
                base = self.git("rev-parse", "HEAD")
