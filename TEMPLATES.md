# Templates

The files `godot-guard init` writes, part of [SPEC.md](SPEC.md). They are package data.

`.githooks/pre-commit`:

```sh
#!/bin/sh
# Installed by godot-guard init. Enable once per clone: git config core.hooksPath .githooks
set -eu
guard=.venv/bin/godot-guard
[ -x "$guard" ] || guard=godot-guard
# host-check refuses nested calls, so a hook already inside its job runs directly.
if [ "${HOST_CHECK_ACTIVE:-}" != 1 ] && command -v host-check >/dev/null 2>&1; then
  exec host-check "$guard" gate --fast --staged
fi
exec "$guard" gate --fast --staged
```

host-check sets `HOST_CHECK_ACTIVE=1` for its job and refuses to nest, so a
commit or push that already runs inside a host-check job calls the guard
directly. `.githooks/pre-push`: the same with `gate` (full). `init` runs
`git config core.hooksPath .githooks` unless a path is already set. It leaves a
set path as it is, and says whether that path is another spelling of
`.githooks` or a directory whose hooks should call these.

The hooks and the workflow go to the git root. For a project below it, each hook
gets `cd './<project>'` after `set -eu`, and the Gate step gets
`working-directory: "<project>"`, with any `${{` in the name escaped so that
Actions reads it as text. `init` writes nothing and fails when git cannot read
the repository, when the project is outside git's working tree, or when its path
below the root is not UTF-8.

`.github/workflows/quality.yml`: checkout, setup-python 3.12,
`pip install -r tools/requirements-lint.txt`,
`chickensoft-games/setup-godot` v2 with the version read from
`project.godot`'s `config/features` (fallback 4.7.1; a bare minor is written as
`X.Y.0`, or as the fallback's patch for its own minor), `godot-guard gate`.
All remote action refs in the generated workflow use full commit SHAs with
version comments. Enable Dependabot in the consuming repository to update them.
Match hexstead's current workflow (timeouts, `use-dotnet: false`,
`include-templates: false`).
