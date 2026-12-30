# godot-guard

Guardrails for Godot 4 projects: the format, lint, typed-analyzer, complexity,
comment, and interface checks a Next.js repository gets from oxfmt, oxlint,
tsc, Husky, and CI, with a ratchet baseline so existing code can adopt them.
[SPEC.md](SPEC.md) is the full contract.

| Next.js guardrail | Godot equivalent | Owner |
| --- | --- | --- |
| oxfmt / `format:check` | `gdformat --check` | gdtoolkit |
| oxlint core rules | `gdlint` with the project's `.gdlintrc`, else the fleet policy | gdtoolkit |
| `tsc` strict, `no-unsafe-*` | analyzer warnings set to error in `project.godot`, every script loaded headless | Godot |
| `strict: true` in tsconfig | `analyzer-config`: `project.godot` keeps those warnings at error | godot-guard |
| `complexity` 16, `cognitive-complexity` 8 | `cyclomatic-complexity`, `cognitive-complexity` | godot-guard |
| `max-lines` | none: fleet's `file-size` check caps every file at 20,000 bytes, in any language | fleet |
| `no-long-comment` | `long-comment` | godot-guard |
| prop cap | `interface-cap`: `@export`s, signals, `_init`/`setup`/`configure` parameters | godot-guard |
| `no-nested-ternary` | `nested-ternary` (warns by default; set `error` to fail) | godot-guard |
| pedro-best-practices `godot/lookup-in-hot-path`, `godot/load-in-hot-path` | `lookup-in-hot-path`, `load-in-hot-path` | godot-guard |
| pedro-best-practices `godot/per-frame-allocation` (advisory) | `per-frame-allocation` (warning, never fails) | godot-guard |
| `no-self-assign` | `self-assign`; `private-export` for an `@export` named `_private` | godot-guard |
| import-boundary rules | `boundary`: forbidden patterns per directory | godot-guard |
| vitest | the repository's headless test scripts | repository |
| Husky + lint-staged | `.githooks/` via `core.hooksPath` | godot-guard templates |
| verify.yml | `.github/workflows/quality.yml` | godot-guard templates |

## Install

godot-guard is one Rust binary; gdformat and gdlint run inside it, so it needs
no Python. Download a release build (Linux x86_64, Linux arm64, or macOS arm64)
onto PATH:

```
curl --fail --location \
  https://github.com/PedroNavHur/godot-guard/releases/download/v0.8.0/godot-guard-aarch64-apple-darwin.tar.gz \
  | tar --extract --gzip --directory ~/.local/bin
```

On Linux use `godot-guard-x86_64-unknown-linux-gnu.tar.gz` (x86_64) or
`godot-guard-aarch64-unknown-linux-gnu.tar.gz` (arm64); releases after v0.8.0 need glibc 2.31 or newer, v0.8.0 needs 2.39.
Releases after v0.8.0 also carry a `SHA256SUMS` file. The command above keeps no
archive to check. For verification, save the archive and `SHA256SUMS` in one
directory, run `sha256sum --check --ignore-missing SHA256SUMS` there, then
extract the archive.
Elsewhere, build it: `cargo install --locked --git https://github.com/PedroNavHur/godot-guard --tag v0.8.0 godot-guard`.
Godot is found through `$GODOT`, `godot` or `godot4` on PATH, or
`/Applications/Godot.app`.

`init` writes the hooks and the CI workflow at the git root, also for a project
below it. If git already has another `core.hooksPath` (Husky sets one), `init`
keeps it and says which hooks to call from yours.

The hooks `init` installs run `.venv/bin/godot-guard` when it exists, then
`godot-guard` on PATH, so a project moving from the Python package (0.4.0 and
earlier, `pip install` of `godot-guard @ git+...`) removes that package from
its `.venv` and its `tools/requirements-lint.txt`.

## Commands

```
godot-guard init                    # config, hooks, CI workflow; never overwrites
godot-guard check [FILE...]         # the rules, against the baseline
godot-guard check --json [FILE...]  # the same verdict as one JSON object, for tools
godot-guard baseline [--init [--force]]
godot-guard format [FILE...]        # gdformat in write mode
godot-guard lint [-v] [FILE...]     # gdlint, as the gate runs it; -v logs its config
godot-guard run -- ARGS...          # Godot; fails when it reports an error or a warning
godot-guard gate [--fast] [--staged | FILE...] [--jobs N|auto]
godot-guard complexity --json FILE...  # every function's scores, for pedro-best-practices
```

`complexity --json` reads no config: it scores exactly the files given and
prints one JSON object, each path as given to its functions' `name`, `line`,
`end_line`, `cyclomatic`, and `cognitive` (null for nested functions), or to
`{"error": message}` for a file that doesn't read or parse. It exits 0 even
then; a usage error exits 2.

A directory argument stands for the scanned scripts below it. Hidden
directories and `exclude` matches are never scanned, even when named as an
argument; such an argument prints a `skipping` note and selects nothing. An
argument is judged by its path as written, so a symlink in a hidden or
excluded directory stays skipped wherever it points.
`gate --fast --staged` is the pre-commit hook: gdformat, gdlint, and `check` on
the staged content of staged scripts (exported from the git index, so unstaged
edits to them neither hide nor cause failures). Symlinked scripts are not
supported there: a staged one fails the gate, so commit the real file.
gdformat and gdlint read the project's configs, found from the project root,
never one above the temporary export. The Resource exclusion reads the other
scripts in the index from the working tree, and the staged scripts'
declarations win. The analyzer step loads the scripts `check` scans. With
`analyzer-config` at error it also asks Godot for each required warning's
effective level, and fails if a feature tag, `override.cfg`, or a directory rule
such as Godot's default for `res://addons` lowers it. `gate` is the pre-push hook and CI: format, lint, check,
extra steps, editor import, analyzer, tests, test commands, and a smoke run,
timed per step.

`gate.steps` and `gate.test-commands` are shell commands, each run as
`/bin/sh -c COMMAND` from the repository root and named by the command. `steps`
run before Godot; `test-commands` run after the import and the tests, before
smoke, for checks that need the imported project, such as a script that calls
`godot-guard run -- --headless ...`. `gate --fast` skips both.

Output lines are `path:line: message (rule)`.

### gdformat safety checks

`format` and the gate's format step run gdformat's safety checks on each script
they would change. If the new text drops a comment, parses to different code, or
changes again when formatted, the script fails and `format` does not write it.
Move the comment the formatter cannot keep to its own line above the statement.
`safety_checks: false` in the project's `gdformatrc` turns the checks off.

### gdlint policy

`lint` and the gate's lint step read the nearest `gdlintrc` or `.gdlintrc`,
searching upward from the root, as gdlint does. A project without one is linted
under the built-in fleet policy: gdlint's defaults, except

```yaml
function-variable-name: _?[a-z][a-z0-9]*(_[a-z0-9]+)*  # a leading _ marks an unused local
excluded_directories: !!set {.git: null, .godot: null, .venv: null}
```

A project's own `.gdlintrc` replaces the policy entirely: keys it leaves out
take gdlint's defaults, not the policy's. `godot-guard lint -v` names the
config it used. `gate --staged` lints the snapshot with the config gdlint
finds from the project root (the working tree's `.gdlintrc`, else the fleet
policy). The
standalone `gdlint` binary built from this repository keeps gdtoolkit's
defaults.

### Parallel gate

`gate.jobs` (or `--jobs N|auto`, which wins for one run) sets how many gate
steps run at once. `auto` is the number of CPUs this process may use, lowered
to the tightest cgroup v2 CPU quota it runs under. With one job the gate runs
exactly as above: one step at a time, output streamed. With more, it runs in
three phases, each on at most that many workers:

1. format, lint, check, and the `steps` commands;
2. the editor import, alone;
3. the analyzer, every test process (shards included), the `test-commands`,
   and smoke.

Each step in the third phase gets a fresh user-data directory (`XDG_DATA_HOME`,
and `HOME` on macOS), removed afterwards, so concurrent Godot runs, including
those a test command starts, do not share state. A step's output is held and
printed as one block when it finishes, framed by `== NAME` and then
`== NAME passed in Xs` or `== NAME failed after Xs`. A phase's first
N steps, one per worker, always run. On the first failure in a phase no other
step starts; running ones finish and print; every failed step is listed, and
later phases are skipped. Ctrl-C, SIGTERM, or closing the terminal kills the
child processes and exits 128 plus the signal number. Under `nohup`, closing the
terminal stops nothing.

### Sharded tests

A `gate.tests` entry is a script path, or a mapping with `script` and `shards`:

```yaml
gate:
  jobs: auto
  tests:
    - res://tests/run_unit.gd
    - {script: res://tests/run_scenes.gd, shards: 4}
```

A mapping entry with `shards` runs one Godot process per shard, each with
`-- --shard=I/N` after its script (I from 1 to N). That holds at `shards: 1`
too, which passes `-- --shard=1/1`; a plain string entry passes no argument.
Its steps are named like
`tests res://tests/run_scenes.gd [2/4]`. The package does not split the tests:
the runner must read the argument and run only its share. A runner that ignores
it runs every test N times. A runner reads the argument with
`OS.get_cmdline_user_args()` and runs its share. Here the `test_*` methods are
the runner's own and return true on pass:

```gdscript
extends SceneTree

func _init() -> void:
	var shard := 1
	var shards := 1
	for arg in OS.get_cmdline_user_args():
		if arg.begins_with("--shard="):
			var parts := arg.trim_prefix("--shard=").split("/")
			shard = int(parts[0])
			shards = int(parts[1])
	var cases := ["test_movement", "test_combat", "test_inventory", "test_save"]
	var failed := 0
	for i in cases.size():
		if i % shards == shard - 1 and not call(cases[i]):
			failed += 1
	quit(failed)
```

Unknown keys, a non-string `script`, and a `shards` that is not a whole number
of at least 1 are config errors.

`check --json` prints one JSON object instead: `version` (1), `root`, the
effective `limits` and rule `levels`, the `files` it checked, and `problems`,
each with `path`, `line`, `rule`, `level` (`error` or `warn`), and `message`.
It exits as `check` does, and `skipping` notes stay on stderr. `version` rises
only when a key is removed or changes meaning; new keys can appear without a
bump. [SPEC.md](SPEC.md) has the details.

## Config: `.godot-guard.yml`

Every key is optional; the values below are the defaults, except the boundary
example (the default is `[]`). Unknown and repeated keys are errors, and so are YAML
anchors, aliases, and `<<` merge keys; an omitted key or null
takes the default, and a value of the wrong type is an error.

`paths` lists directories and `.gd` files below the project root. A path that
does not exist, a glob, an absolute path, one with `..`, a hidden or excluded
one, or a file that is not a `.gd` script is an error, since it would scan
nothing, and so is an empty list. `exclude` and a boundary's `paths` take globs; a boundary path may not
be absolute or hold `..`.

```yaml
paths: [.]
exclude: [addons/**, .godot/**]
limits: {cognitive: 8, cyclomatic: 16, comment-lines: 2, inputs: 8}
rules:          # error, warn, or off
  cognitive-complexity: error
  cyclomatic-complexity: error
  long-comment: error
  interface-cap: error
  nested-ternary: warn        # error fails the run
  analyzer-config: error
  lookup-in-hot-path: error
  load-in-hot-path: error
  private-export: error
  self-assign: error
  per-frame-allocation: warn  # advisory: warn or off
relaxed-warnings: []  # analyzer warnings project.godot may keep below error
baseline: true        # false: the baseline grants nothing; see Baseline workflow
boundaries:
  - name: simulation-domain
    paths: [scripts/simulation/**]
    forbid: ['\bSprite3D\b', 'res://scenes/']
    message: simulation code must not reference presentation
gate:
  format: true
  lint: true
  steps: []                  # shell commands run from the repository root
  import: true
  analyzer: true
  jobs: 1                    # workers: a whole number, or auto
  tests: []                  # res:// scripts, or {script: res://..., shards: N}
  test-commands: []          # shell commands run with the tests, after the import
  smoke: [--quit-after, "3"] # [] or false skips it
```

[examples/](examples/) holds the hexstead and wingmen configurations.

## Baseline workflow

`.godot-guard-baseline.json` records the items over a limit when a repository
adopts godot-guard; it may only shrink.

1. Adoption: `godot-guard baseline --init` records every current violation.
   Commit it with the config.
2. A recorded item may not grow. Anything new over a limit fails `check`.
3. When an item improves, `check` fails until the baseline follows: run
   `godot-guard baseline` to lower improved entries and drop fixed or deleted
   ones. It never adds or raises an entry.
4. Raising a limit or re-baselining on purpose is `baseline --init --force`,
   reviewed like any other change.

A project that has paid off its debt sets `baseline: false`. The baseline file
then grants nothing: every item over a limit fails as if it had no entry, and
each rule that still has entries fails `check` and the gate once, on its line
in the file, with `Remove all <rule> baseline entries: N remain.` even when the
rule is set to warn or off. `godot-guard baseline` refuses to run. Delete the file, or leave
it with every rule empty.

Keys are the repo-relative path for file rules (`long-comment`,
`interface-cap`, and the counted pattern rules) and `path::name` for the complexity rules, where the name is
qualified with `.`: `Inner.method`, `speed.set`, and `outer.<lambda#2>` for the
second anonymous lambda in `outer`. A name repeated in one file is numbered on
every occurrence (`f#1`, `f#2`).

These keys are positional, so inserting, removing, or reordering a lambda (or a
same-named one) ahead of a baselined lambda renames its key, and `check` reports
the old entry as stale and the lambda as a new violation. Fix it by refactoring
the lambda below the limit, or by renaming the entry's key in the baseline by
hand.

Boundary hits, nested ternaries, `per-frame-allocation`, and `analyzer-config`
are never baselined.

## Development

```
make format     # cargo fmt, ruff format
make lint        # cargo clippy, ruff check
make typecheck   # cargo check, ty check
make test        # cargo test, python -m unittest
```

The Python steps need ruff 0.17.3 and ty 0.0.94 on PATH and the `.venv` below. CI runs the same cargo flags,
ruff and ty (the formatters with `--check`); clippy covers `cargo check` there.
The release workflow tests in `make test` also need `jq` and `sha256sum` on PATH.

`make hooks` enables `.githooks/` for a clone (`git config core.hooksPath .githooks`). pre-commit
checks staged Python with `ruff format --check` and `ruff check`, plus `cargo fmt --check` when Rust is
staged. Both read the index, not unstaged edits. pre-push runs the whole-repo format, lint and
typecheck commands, then the affected Python or Rust tests (both if the comparison base is missing).
It compares the pushed commit to the remote tip, or the `origin/main` merge base for a new ref.
Check out the commit being pushed with no tracked or untracked changes before pushing. Both hooks queue through
`host-check` when available.

CI (`.github/workflows/ci.yml`) runs on ready pull requests and each push to main. Both required
checks, `test (3.9)` and `test (3.13)`, run the Python suite. The 3.13 check also runs file size and
complexity (`NavHur/actions/checks`), ruff, ty, and on PRs, `cargo fmt --check` and clippy when Rust
changes. Main also runs the full Rust job with `cargo test`. Both pre-push and CI treat `clippy.toml` and
the generated hook templates in `src/godot_guard/` as Rust inputs, because the binary embeds the latter.
No hosted CI job has Godot: `GG_REAL_GODOT=1 cargo test --test analyzer_step --test format_lambdas --test imports` runs
the tests that need it.

`scripts/ci-heavy.sh` runs everything CI runs on main plus those Godot tests, from a full clone with uv, rustup, Godot and a
signed-in `gh`. buildbox runs it when main has changed (NavHur/fleet#454).

The Rust workspace is in `crates/`; [docs/rust-port.md](docs/rust-port.md)
maps its crates, the parity tests, and releasing. The Python package in `src/`
is godot-guard 0.4.0, kept as the parity oracle:

```
python3 -m venv .venv && .venv/bin/pip install -e .
.venv/bin/python -m unittest
GODOT_GUARD_PARITY_REPOS=/path/to/hexstead:/path/to/wingmen .venv/bin/python -m unittest tests.test_parity
```

The Python parity tests compare the scores with pedro-best-practices' reference
scripts (`GODOT_GUARD_PBP_SCRIPTS` overrides their location).

CI's `test (3.13)` job checks every tracked Python, Rust, and GDScript function
against cognitive 6 / cyclomatic 18 with `NavHur/actions/checks` (`scope: tree`).
The five deliberately invalid parser fixtures are reported as `UNPARSED`.
Clippy's `cognitive_complexity` also runs at 6 (`clippy.toml`, `[workspace.lints]`).
These limits apply to this repository's code, not the defaults offered to users.
