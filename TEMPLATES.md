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
`git config core.hooksPath .githooks` unless another path is set.

`.github/workflows/quality.yml`: checkout, setup-python 3.12,
`pip install -r tools/requirements-lint.txt`,
`chickensoft-games/setup-godot` v2 with the version read from
`project.godot`'s `config/features` (fallback 4.7.1), `godot-guard gate`.
All remote action refs in the generated workflow use full commit SHAs with
version comments. Enable Dependabot in the consuming repository to update them.
Match hexstead's current workflow (timeouts, `use-dotnet: false`,
`include-templates: false`).
