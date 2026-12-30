#!/usr/bin/env bash
# Everything CI runs on main, plus the tests that need Godot, from a fresh full clone. buildbox runs it when main has
# changed, under host-check, and sets CI_HEAVY_BASE to the last commit that passed. Exits 0 only if all of it passed.
set -euo pipefail
cd "$(dirname "$0")/.."
workflow=.github/workflows/ci.yml

if [ "$(git rev-parse --is-shallow-repository)" != false ]; then
  echo "ci-heavy: needs a full clone, to compare with an earlier commit" >&2
  exit 1
fi

# The workflow holds the pins, so this run and the hosted one use the same versions.
pin() {
  local value
  value=$(sed -nE "s/^[^#]*$1.*/\1/p" "$workflow")
  if [ -z "$value" ] || [[ $value == *$'\n'* ]]; then
    echo "ci-heavy: cannot read one value from $workflow with: $1" >&2
    return 1
  fi
  echo "$value"
}
oldest_python=$(pin 'python-version: \["([0-9.]+)", "[0-9.]+"\]')
newest_python=$(pin 'python-version: \["[0-9.]+", "([0-9.]+)"\]')
ruff=$(pin '(ruff==[0-9.]+)')
ty=$(pin '(ty==[0-9.]+)')
actions_commit=$(pin 'NavHur\/actions\/checks@([0-9a-f]{40})')

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

git init -q "$scratch/actions"
git -C "$scratch/actions" fetch -q --depth 1 https://github.com/NavHur/actions "$actions_commit"
git -C "$scratch/actions" checkout -q FETCH_HEAD

# Regular installs, so the tests run against the built package. ty reads the dependencies from .venv.
uv venv --quiet --clear --python "$newest_python" .venv
uv pip install --quiet --python .venv . "$ruff" "$ty"
uv venv --quiet --python "$oldest_python" "$scratch/oldest"
uv pip install --quiet --python "$scratch/oldest" .

# The checks install their tools under a scratch HOME, where gh would not find its sign-in.
export GH_CONFIG_DIR="${GH_CONFIG_DIR:-$HOME/.config/gh}"
first_commit=$(git rev-list --max-parents=0 HEAD | tail -n 1)
export ACTIONS="$scratch/actions" OLDEST="$scratch/oldest" CHECKS_BASE="${CI_HEAVY_BASE:-$first_commit}"
export CHECKS_TEMP="$scratch/checks"
# Every lane finishes even when one fails. GG_REAL_GODOT turns on the tests that hosted CI has no Godot for.
COMMANDS='python-checks=.venv/bin/ruff format --check . && .venv/bin/ruff check . && .venv/bin/ty check
checks=BASE="$CHECKS_BASE" SCOPE=tree RUNNER_TEMP="$CHECKS_TEMP" bash "$ACTIONS/checks/run.sh"
oldest-python=PATH="$OLDEST/bin:$PATH" python -m unittest
newest-python=PATH="$PWD/.venv/bin:$PATH" python -m unittest
rust=cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && GG_REAL_GODOT=1 cargo test --all-features' \
  bash "$ACTIONS/run-parallel/run.sh"
echo 'ci-heavy: passed'
