"""Release workflow checks that never contact GitHub or publish a release."""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

from .shim import GIT_IDENTITY

WORKFLOWS = Path(__file__).resolve().parents[1] / ".github/workflows"
AUTO = WORKFLOWS / "auto-release.yml"
RELEASE = WORKFLOWS / "release.yml"
TAG_REF = "refs/tags/v1.2.3"


class ReleaseWorkflowTest(unittest.TestCase):
    def test_auto_release_queues_successful_ci_runs(self):
        concurrency = yaml.safe_load(AUTO.read_text())["concurrency"]
        self.assertIs(concurrency["cancel-in-progress"], False)
        self.assertEqual(concurrency["queue"], "max")

    def test_release_builds_the_event_commit_not_a_named_ref(self):
        auto = yaml.safe_load(AUTO.read_text())["jobs"]
        release = yaml.load(RELEASE.read_text(), Loader=yaml.BaseLoader)
        inputs = auto["release"]["with"]
        self.assertEqual(inputs["sha"], auto["tag"]["steps"][0]["with"]["ref"])
        self.assertEqual(inputs["sha"], "${{ github.event.workflow_run.head_sha }}")
        self.assertEqual(inputs["tag"], "${{ needs.tag.outputs.tag }}")
        self.assertEqual(release["on"]["workflow_call"]["inputs"]["sha"]["required"], "true")
        checkout = release["jobs"]["build"]["steps"][0]["with"]
        self.assertEqual(checkout["ref"], "${{ inputs.sha || github.sha }}")
        tag = "${{ inputs.tag || github.ref_name }}"
        self.assertEqual(release["concurrency"]["group"], "release-" + tag)
        self.assertEqual(release["jobs"]["publish"]["env"]["TAG"], tag)


class ReleaseTagTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.remote = self.root / "remote.git"
        self.output = self.root / "output"
        self.output.write_text("")
        self.git("init", "--bare", "-q", str(self.remote))
        self.git("init", "-q")
        self.git("config", "core.hooksPath", "/dev/null")
        self.git("remote", "add", "origin", str(self.remote))
        self.git("commit", "--allow-empty", "-qm", "tested commit")
        self.tested_sha = self.git("rev-parse", "HEAD")
        self.git("commit", "--allow-empty", "-qm", "later commit")
        self.later_sha = self.git("rev-parse", "HEAD")
        steps = yaml.safe_load(AUTO.read_text())["jobs"]["tag"]["steps"]
        self.script = next(step["run"] for step in steps if step.get("id") == "tag")

    def git(self, *args: str) -> str:
        return subprocess.run(
            ["git", *args],
            cwd=self.root,
            env={**os.environ, **GIT_IDENTITY},
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()

    def remote_tag(self) -> str:
        return self.git("ls-remote", "--tags", "origin", TAG_REF)

    def tag(self, git_override: str = "") -> subprocess.CompletedProcess:
        bin_dir = self.root / "bin"
        bin_dir.mkdir(exist_ok=True)
        shim = bin_dir / "git"
        shim.write_text(f'#!/bin/sh\n{git_override}\nexec "$REAL_GIT" "$@"\n')
        shim.chmod(0o755)
        return subprocess.run(
            ["bash", "-e", "-o", "pipefail", "-c", self.script],
            check=False,
            cwd=self.root,
            env={
                **os.environ,
                "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
                "REAL_GIT": shutil.which("git") or "git",
                "SHA": self.tested_sha,
                "VERSION": "1.2.3",
                "GITHUB_OUTPUT": str(self.output),
            },
            capture_output=True,
            text=True,
        )

    def test_new_version_tags_tested_commit_and_requests_release(self):
        result = self.tag()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remote_tag(), f"{self.tested_sha}\t{TAG_REF}")
        self.assertEqual(self.output.read_text(), "tag=v1.2.3\n")

    def test_existing_tag_is_not_moved_or_released_again(self):
        self.git("push", "origin", f"{self.later_sha}:{TAG_REF}")
        result = self.tag()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remote_tag(), f"{self.later_sha}\t{TAG_REF}")
        self.assertEqual(self.output.read_text(), "")

    def test_concurrent_manual_push_does_not_request_another_release(self):
        for sha in (self.tested_sha, self.later_sha):
            with self.subTest(sha=sha):
                result = self.tag(
                    f'if [ "$1" = push ]; then "$REAL_GIT" push origin "{sha}:{TAG_REF}" >&2 || exit $?; fi'
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.remote_tag(), f"{sha}\t{TAG_REF}")
                self.assertEqual(self.output.read_text(), "")
                self.git("push", "origin", f":{TAG_REF}")

    def test_lookup_failure_never_creates_tag(self):
        result = self.tag('if [ "$1" = ls-remote ]; then echo "lookup failed" >&2; exit 128; fi')
        self.assertEqual(result.returncode, 128)
        self.assertIn("lookup failed", result.stderr)
        self.assertEqual(self.remote_tag(), "")
        self.assertEqual(self.output.read_text(), "")

    def test_push_failure_without_tag_fails_release(self):
        result = self.tag('if [ "$1" = push ]; then echo "push failed" >&2; exit 1; fi')
        self.assertEqual(result.returncode, 1)
        self.assertIn("push failed", result.stderr)
        self.assertEqual(self.remote_tag(), "")
        self.assertEqual(self.output.read_text(), "")

    def test_push_with_lost_acknowledgement_fails_release(self):
        result = self.tag('if [ "$1" = push ]; then "$REAL_GIT" "$@" >/dev/null 2>&1 || exit $?; exit 128; fi')
        self.assertEqual(result.returncode, 128)
        self.assertIn("recovery", result.stderr)
        self.assertEqual(self.remote_tag(), f"{self.tested_sha}\t{TAG_REF}")
        self.assertEqual(self.output.read_text(), "")
