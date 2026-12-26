"""Release workflow checks that never contact GitHub or publish a release."""

from __future__ import annotations

import hashlib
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

    def test_linux_builds_refuse_a_binary_that_needs_a_newer_glibc(self):
        steps = yaml.safe_load(RELEASE.read_text())["jobs"]["build"]["steps"]
        step = next(step for step in steps if step.get("id") == "check-glibc")
        self.assertEqual(step["shell"], "bash")
        cases = {"GLIBC_2.4 GLIBC_2.31": 0, "GLIBC_2.4 GLIBC_2.9": 0, "GLIBC_2.39 GLIBC_2.31": 1, "": 1}
        for symbols, status in cases.items():
            with self.subTest(symbols=symbols), tempfile.TemporaryDirectory() as directory:
                objdump = Path(directory) / "objdump"
                objdump.write_text(f"#!/bin/sh\nprintf '%s\\n' {symbols}\n")
                objdump.chmod(0o755)
                path = f"{directory}{os.pathsep}{os.environ['PATH']}"
                result = subprocess.run(
                    ["bash", "-e", "-o", "pipefail", "-c", step["run"]],
                    check=False,
                    env={**os.environ, "PATH": path, "BINARY": "godot-guard"},
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, status, result.stdout + result.stderr)


# A stand-in for gh that keeps one release in $STATE: `draft` or `public`, and the attached files. It records
# in $STATE/early any time the release was public without one of the $EXPECTED files.
FAKE_GH = """#!/bin/bash
set -eu
group=$1
shift
if [ "$group" = api ]; then command=list; else command=$1; shift; fi
echo "$command $*" >> "$STATE/calls"
# gh reports some failed lookups as a missing release.
if [ "$command" = "${FAIL_ON:-}" ] || [ "$command ${FAIL_ON:-}" = "view list" ]; then echo "release not found" >&2; exit 1; fi
if [ "$command" = list ]; then
  [ "$*" = "--paginate repos/$GH_REPO/releases" ]
  echo '[{"id": 1, "tag_name": "v0.0.1"}]'
  if [ -e "$STATE/visibility" ]; then echo '[{"id": 2, "tag_name": "v1.2.3"}]'; fi
  exit
fi
shift
if [ "$command" != create ] && [ ! -e "$STATE/visibility" ]; then echo "release not found" >&2; exit 1; fi
case $command in
  create) case " $* " in *" --draft "*) echo draft ;; *) echo public ;; esac > "$STATE/visibility" ;;
  upload)
    clobber=
    case " $* " in *" --clobber "*) clobber=1 ;; esac
    for file; do
      case $file in -*) continue ;; esac
      if [ -z "$clobber" ] && [ -e "$STATE/files/${file##*/}" ]; then echo "asset already exists" >&2; exit 1; fi
      cp "$file" "$STATE/files/"
    done ;;
  edit) [ "$*" = --draft=false ]; echo public > "$STATE/visibility" ;;
esac
if [ "$(cat "$STATE/visibility")" = public ]; then
  for name in $EXPECTED; do [ -e "$STATE/files/$name" ] || touch "$STATE/early"; done
fi
"""


class ReleasePublishTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.state = self.root / "state"
        (self.state / "files").mkdir(parents=True)
        (self.root / "dist").mkdir()
        matrix = yaml.safe_load(RELEASE.read_text())["jobs"]["build"]["strategy"]["matrix"]["include"]
        self.archives = sorted(f"godot-guard-{build['target']}.tar.gz" for build in matrix)
        self.build_archives("first build")
        gh = self.root / "bin/gh"
        gh.parent.mkdir()
        gh.write_text(FAKE_GH)
        gh.chmod(0o755)

    def build_archives(self, build: str):
        for name in self.archives:
            (self.root / "dist" / name).write_text(f"{build} of {name}")

    def publish(self, fail_on: str = "") -> subprocess.CompletedProcess:
        """Run the publish job's own steps; the first failing one's result, or the last one's."""
        for step in yaml.safe_load(RELEASE.read_text())["jobs"]["publish"]["steps"]:
            if "run" not in step:
                continue
            result = subprocess.run(
                ["bash", "-e", "-o", "pipefail", "-c", step["run"]],
                check=False,
                cwd=self.root / step.get("working-directory", "."),
                env={
                    **os.environ,
                    "PATH": f"{self.root / 'bin'}{os.pathsep}{os.environ['PATH']}",
                    "STATE": str(self.state),
                    "EXPECTED": " ".join(["SHA256SUMS", *self.archives]),
                    "FAIL_ON": fail_on,
                    "GH_REPO": "owner/repo",
                    "TAG": "v1.2.3",
                },
                capture_output=True,
                text=True,
            )
            if result.returncode:
                break
        return result

    def assert_publishes(self):
        result = self.publish()
        self.assertEqual(result.returncode, 0, result.stderr)

    def visibility(self) -> str:
        path = self.state / "visibility"
        return path.read_text().strip() if path.exists() else ""

    def creations(self) -> int:
        calls = (self.state / "calls").read_text().splitlines()
        return sum(call.startswith("create ") for call in calls)

    def assert_published_complete(self):
        self.assertEqual(self.visibility(), "public")
        self.assertFalse((self.state / "early").exists(), "public before its files were attached")
        files = self.state / "files"
        self.assertEqual(sorted(path.name for path in files.iterdir()), ["SHA256SUMS", *self.archives])
        listed = sorted((files / "SHA256SUMS").read_text().splitlines())
        actual = [f"{hashlib.sha256((files / name).read_bytes()).hexdigest()}  {name}" for name in self.archives]
        self.assertEqual(listed, sorted(actual))

    def test_a_release_is_public_only_with_its_binaries_and_checksums(self):
        self.assert_publishes()
        self.assert_published_complete()

    def test_a_rerun_finishes_the_draft_a_failed_publish_left(self):
        for step in ("upload", "edit"):
            with self.subTest(step=step):
                self.assertNotEqual(self.publish(fail_on=step).returncode, 0)
                self.assertEqual(self.visibility(), "draft")
        self.assert_publishes()
        self.assert_published_complete()
        self.assertEqual(self.creations(), 1)

    def test_a_retry_with_a_missing_archive_leaves_the_draft_alone(self):
        self.assertNotEqual(self.publish(fail_on="edit").returncode, 0)
        manifest = self.state / "files/SHA256SUMS"
        checksums = manifest.read_text()
        (self.root / "dist" / self.archives[0]).unlink()
        self.assertNotEqual(self.publish().returncode, 0)
        self.assertEqual(self.visibility(), "draft")
        self.assertEqual(manifest.read_text(), checksums)

    def test_publishing_again_replaces_a_public_releases_files(self):
        self.assert_publishes()
        self.build_archives("second build")
        self.assert_publishes()
        self.assert_published_complete()
        attached = (self.state / "files" / self.archives[0]).read_text()
        self.assertEqual(attached, f"second build of {self.archives[0]}")
        self.assertEqual(self.creations(), 1)

    def test_a_failed_lookup_creates_no_release(self):
        self.assertNotEqual(self.publish(fail_on="list").returncode, 0)
        self.assertEqual(self.visibility(), "")

    def test_a_failed_lookup_creates_no_second_draft(self):
        self.assertNotEqual(self.publish(fail_on="edit").returncode, 0)
        self.assertNotEqual(self.publish(fail_on="list").returncode, 0)
        self.assertEqual(self.creations(), 1)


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

    def assert_concurrent_manual_push_is_not_released(self, sha: str):
        self.addCleanup(self.git, "push", "origin", f":{TAG_REF}")
        result = self.tag(f'if [ "$1" = push ]; then "$REAL_GIT" push origin "{sha}:{TAG_REF}" >&2 || exit $?; fi')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remote_tag(), f"{sha}\t{TAG_REF}")
        self.assertEqual(self.output.read_text(), "")

    def test_concurrent_manual_push_of_tested_commit_does_not_request_another_release(self):
        self.assert_concurrent_manual_push_is_not_released(self.tested_sha)

    def test_concurrent_manual_push_of_later_commit_does_not_request_another_release(self):
        self.assert_concurrent_manual_push_is_not_released(self.later_sha)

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
