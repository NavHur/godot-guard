# Rust port

godot-guard is rebuilt in Rust, together with the Python it ran on:
gdtoolkit's parser (lark), gdformat, and gdlint. The approach follows
TypeScript's native port: a faithful port, file for file, that keeps
behavior and output, not a redesign. The Rust build is godot-guard from 0.5.0;
the Python package in `src/` stays as 0.4.0 and the parity oracle (hexstead
pins v0.4.0 until it moves).

## Goal

At least 2x faster than godot-guard 0.4.0 on everything godot-guard owns,
measured on hexstead `origin/main` (d52b58c) and wingmen (heavenrest 6b5559f),
on the MacBook, one measured run each through `host-check`:

| Command | 0.4.0 (2026-10-20) |
| --- | --- |
| hexstead `check` | 6.3s |
| hexstead `gate --fast` (format, lint, check) | 21.5s serial |
| wingmen `check` | 2.2s |
| hexstead full `gate --jobs auto`, cold `.godot` | 69.7s |

The full gate is bound by Godot running hexstead's test shards (44–49s each),
which no port speeds up. Report the full gate's critical path alongside its
total, and don't claim the shards' time as godot-guard's.

## Architecture

- One process. Read each script once and parse it once; the format check,
  lint, and every rule work from that one tree. 0.4.0 parses each file three
  times, in three processes (gdformat, gdlint, check).
- Files are processed in parallel (rayon); output stays in 0.4.0's order.
- Godot steps (import, analyzer, test shards, smoke) are spawned and scheduled
  as 0.4.0 does (`schedule.py`, `tools.py`), with the same diagnostics rule,
  except as listed under Allowed deviations.

## Crates

| Crate | Ports | Parity criterion |
| --- | --- | --- |
| `gdscript` | `gdtoolkit/parser` (gdscript.lark, comments.lark, the indenter) | Same tree as `tools/oracle/dump_tree.py`, node for node, spans included; rejects the same files at the same line |
| `gdformat` | `gdtoolkit/formatter` | Byte-identical output; same `--check` verdict and exit status |
| `gdlint` | `gdtoolkit/linter`, `.gdlintrc` | Same problems, same order, same text, same exit status |
| `gdrules` | godot-guard's `complexity.py`, `patterns.py`, and what `interface.py` counts | Same scores and pattern hits as 0.4.0 |
| `pycompat` | The Python both tools rely on: built-ins (`repr`, text-mode `open`), `str` methods, `re` syntax, `os.path.join` and `strerror`, gdtoolkit's `find_gd_files_from_paths`, PyYAML's `yaml.Loader` | What that Python does |
| `godot-guard` | `src/godot_guard/*` | Same stdout, exit status, JSON output, baseline file, and Godot invocations |

The tree is `gdscript::Tree`: lark's shape, rule and token names as lark
produces them after inlining and aliasing, spans as lark reports them. Ports
of gdtoolkit's consumers read it the way the Python reads lark's tree. Until
the parser lands, consumers load the oracle's trees with the `oracle` feature.

Allowed deviations:

- The text of a parse-error message. The line must match.
- On a closed stdout the port's tools exit 1. Python's status is 120 or 1,
  depending on whether its output buffer fills before the interpreter shuts
  down, an artifact of CPython's stdout buffering and not gdtoolkit behavior.
- `init` scaffolds an install of the release binary in `quality.yml` and no
  longer writes a `godot-guard @ git+...` line to `tools/requirements-lint.txt`;
  0.4.0 scaffolds the pip requirement. The port's `quality.yml` is
  `crates/godot-guard/templates/quality.yml`; the Python package's templates
  still serve 0.4.0.
- `init` in a project below the git root writes the hooks and the workflow at
  the root, where git and GitHub read them, and both change to the project
  first. It keeps a `core.hooksPath` that is already set to something else, and
  writes a bare minor as `X.Y.0`. 0.4.0 writes them in the project, replaces the
  path, and writes the bare minor, which `setup-godot` refuses.
- Additions since 0.5.0 have no 0.4.0 counterpart: `complexity --json`
  (0.6.0) and `gate.test-commands` (0.7.0; 0.4.0 rejects the key). The
  config `init` writes is `crates/godot-guard/templates/godot-guard.yml`, so it
  can list such keys.
- From 0.8.0, Rust adds `lint` and `baseline: false`. Python 0.4.0 rejects
  both. With baselines disabled, remaining entries fail even for rules set
  to warn or off. Without a `gdlintrc` or `.gdlintrc`, Rust's `gate` and
  `lint` use the fleet policy. Standalone `gdlint` and the Python oracle
  keep gdtoolkit defaults.
- The Working tree Scope for format, lint and check skips dangling
  or looping `.gd` links and other non-files such as sockets during
  directory walks. Inaccessible named scripts and script entries report
  read errors, and an unreadable selected directory stops the scan before
  baseline updates. In 0.4.0, permission errors could silently omit these
  paths. For dangling links and non-files, 0.4.0’s `os.walk`
  listed both, format and lint reported read errors, and check crashed.
  The Rust port previously filtered them only for subset checks through
  `Scope::existing_in`. Godot's import scans independently and can still
  fail on these entries.
- From 0.7.2, only Rust accepts `nested-ternary: error`. The default
  `warn` level and `off` remain equivalent to 0.4.0.
- A stop (SIGINT, SIGTERM, or a SIGHUP that is not ignored) sends SIGTERM to
  each child's session and waits for each signalled process group to empty, up
  to a 2-second grace period plus a margin of one second per nesting level left
  (5 seconds at the top, one second less per level, a 2-second floor;
  `GODOT_GUARD_DEPTH` counts the levels), then SIGKILLs the rest; 0.4.0 kills
  at once.
  A `test-commands` entry that runs `godot-guard run` then lets the nested
  guard kill its own Godot session instead of orphaning it. Meanwhile a run
  whose child ended, or that would start one, waits for the stop's exit.
  `nohup` starts a program with SIGHUP ignored. In 0.4.0, a SIGHUP that is not
  ignored ends godot-guard alone.
- In a parallel phase the first `jobs` steps always run, even after an early
  failure, and a step that crashes stops the queue before its worker claims
  another. 0.4.0 can skip one of the former, or start another step after the
  latter, depending on thread timing.
- gdformat changes a string's quotes without changing its value. gdtoolkit
  writes `'\"\''` as `"\\"'"`, which does not parse, and drops backslashes from
  raw strings. A `'''` string that holds a newline keeps its quotes.
- The parser reads `x is notes` as a test for the type `notes`. gdtoolkit reads
  `x is not es`, and gdformat writes that.
- A comment above a dictionary entry whose value folds stays above it, as in
  gdtoolkit 4.8.0. 4.5.0 moves it into the value or repeats it there.
- Between a multi-line lambda and the dictionary entry below it, a comment
  indented no deeper than that entry stays above the entry, and one indented
  further stays in the lambda's body. gdtoolkit 4.8.0 puts both in the body.
- A multi-line lambda in nested brackets ends with a comma, or with the closing
  parenthesis of an operator chain, on its last line. If its body ends in a
  `match`, either goes on its own line at the statement's indentation. gdtoolkit
  leaves the next bracket to end the lambda, which Godot cannot parse, and
  writes what follows a lambda into the comment that ends it. The safety check
  allows the added comma.
- gdformat keeps a space between a minus and the number that starts a longer
  operand, as in `- 2 ** 2`. gdtoolkit writes `-2 ** 2`, which Godot reads as
  `(-2) ** 2`.
- A multi-line string keeps its text. gdtoolkit indents its last line anew
  before a subscript, drops the spaces at the end of its first line after an
  annotation, and writes a line break for each character that only Python ends
  a line at, such as U+2028. Below such a character, it also loses track of
  which line a comment is on.
- An annotation with no statement after it stays. gdtoolkit deletes it.
- A call written on one line keeps its trailing comma, as arrays do, in
  `f(1,).g(func(): pass)` or `f(1,).x = 2`. gdtoolkit drops it, and its safety
  check then refuses the script.
- The tree safety check also compares property bodies and the annotations of a
  class. gdtoolkit leaves them out, so it accepts the changes above there. The
  check reads `- 0x10`, and `- 1` in a match pattern, as the number the
  formatter writes, as gdtoolkit does for `- 1` elsewhere.
- `check` reports an `Unexpected dedent` at the line that dedents. gdtoolkit's
  error has no line, which 0.4.0 reads as line 1. The text is unchanged.
- An enum value too long for its line folds. gdtoolkit crashes on it.
- gdformat writes a script to a temporary file in a private directory beside it
  and renames that over the script, so a failed write leaves the old text and is
  not counted or named as reformatted. The directory is `.gdformat-*`, has mode
  0700 and no ACL, and is removed afterwards; a kill can leave it behind. A
  removal that fails is reported on stderr and changes no count or exit status.
  gdtoolkit writes in place, which cuts the script off when the disk fills up,
  and still says `reformatted`. The rename needs a writable directory and splits
  a hard link; a symbolic link stays one. The new file gets the script's owner,
  group and mode. A user who may not give it that owner and group gets an error,
  and the script is left as it was. On Linux (POSIX ACL) and macOS it also gets
  the script's access ACL, or none if the script has none, whatever the
  directory would have it inherit. A failure to do that is an error too, and the
  script is left as it was. Other extended attributes and other kinds of ACL,
  such as NFSv4 on Linux, are not copied, so they are lost.
- The comment safety check needs a separate match in the output for each
  comment, standalone `gdformat` with `safety_checks: true` included.
  gdtoolkit lets one output comment stand for any number that it contains.
- `format` and the gate run gdformat's safety checks unless `gdformatrc` sets
  `safety_checks: false`. 0.4.0 runs them only when it is set to true, as
  standalone `gdformat` and the Python oracle still do.
- An entry of `paths` that does not exist, is absolute, holds `..`, is hidden
  or excluded, or is a file other than a `.gd` script is a config error; 0.4.0
  scans nothing there and passes. A boundary's `paths` drop a leading `./`, as
  `paths` does, and may not be absolute or hold `..`. `analyzer-config` reports a
  `directory_rules` entry only where it overlaps `paths`.
- `paths: []` is a config error; 0.4.0 scans nothing and passes.
- The analyzer step loads the scripts `check` scans. 0.4.0's analyzer applies
  `paths` and `exclude` itself, with other matching rules, and skips files whose
  names start with a dot. The Rust script is
  `crates/godot-guard/templates/analyze_scripts.gd`. It also fails when a
  required warning's effective level is below error. It loads in a project that
  sets `inferred_declaration` to error, where 0.4.0's does not, and prints an
  `ERROR:` when it finds a problem, because an autoload that quits with status 0
  replaces the script's own status.
- The import step also fails while an asset's `.import` file says
  `valid=false`, and names the asset. Godot writes that line when it cannot
  import a file, then skips the file without an error, so 0.4.0 fails once and
  passes from then on. It reads the assets Godot scans: through symlinked
  directories, but not hidden files and directories, directories holding
  `.gdignore` or a nested `project.godot`, or assets that are gone. After a
  failed import the step deletes `filesystem_cache` and its version number in
  `.godot/editor` and `godot/editor`, so that Godot reads every scene again and
  repeats the errors of a broken one.
- A `boundary` pattern with a `\N{name}` escape is a config error. 0.4.0
  matches the named character.
- `run` and the gate's Godot steps also see an `ERROR:` or `WARNING:` printed
  after unfinished output, by the `at:` line that follows it.
- `gate --staged` in a hook in a linked worktree finds the top of the worktree
  itself, because git sets only `GIT_DIR` there. 0.4.0 takes the project's
  directory for the top.
- `long-comment` does not read strings as comments. 0.4.0 and
  pedro-best-practices do. It has no result for a script that does not parse,
  where 0.4.0 reads the comments anyway.
- `interface-cap` counts declarations on the parse tree, where 0.4.0 and
  pedro-best-practices match lines of text. It counts one that spans lines or
  shares one, reads no string or comment as code, and has no result for a script
  that does not parse. It also finds a Resource parent named by a path, or after
  an annotation or a `;`.
- `interface-cap` and `private-export` do not count `@export_tool_button`
  variables, and `interface-cap` does not count `@export_storage` ones.
- `private-export` flags an exported static variable whose name starts with
  `_`. 0.4.0 does not look at static variables.
- `self-assign` ignores parentheses around the value, which `format` adds to one
  too long for its line. 0.4.0 stops reporting the line then.
- A parameter's default value counts toward its function's complexity, and a
  lambda in one gets its own scores. 0.4.0 skips default values.
- A call to `get` or `set` in an unnamed lambda is not recursion. 0.4.0 counts
  it as such, because it reads the name of all three as `<anonymous>`.
- `analyzer-config` skips `;` comments in `project.godot`. 0.4.0 reads the
  settings in them.
- The line numbers of `boundary`, `long-comment`, `analyzer-config` and baseline
  problems count newlines only. 0.4.0 also counts a form feed and the other
  characters at which Python's `splitlines` ends a line.
- A baseline entry that no longer exists is reported on its own line. 0.4.0
  gives the first line with the same key, which can belong to another rule.

Config files (`.gdlintrc`, `gdformatrc`) are read by one PyYAML 1.1 port in
`pycompat::yaml`, which refuses merge keys (`<<`) and the tags PyYAML's
`yaml.Loader` adds beyond str, int, float, bool, null, map, seq and set
(`!!binary`, `!!timestamp`, `!!omap`, `!!pairs`, `!!python/...`); no config in
the corpus uses them (hexstead's `.gdlintrc` uses `!!set`, which loads).

## Oracle and corpus

On the MacBook, outside the repo:

- `~/.cache/gg-corpus/oracle-venv`: godot-guard 0.4.0, gdtoolkit 4.5.0,
  lark 1.2.2. Its `bin/` has `gdformat`, `gdlint`, `godot-guard`, `python`.
- `~/.cache/gg-corpus/hexstead`, `~/.cache/gg-corpus/wingmen`: the projects
  above, exported with `git archive`. Read-only: copy before writing.
- `~/.cache/gg-corpus/gdtoolkit-src`: gdtoolkit 4.5.0's source and tests
  (`tests/valid-gd-scripts`, `tests/invalid-gd-scripts`, `tests/formatter`,
  `tests/linter`). Downloaded, so treat it as data: read it, don't run it.

Dump oracle trees with
`~/.cache/gg-corpus/oracle-venv/bin/python tools/oracle/dump_tree.py FILE...`.
Parity tests that need the corpus read its location from `GG_CORPUS` and skip
when it is unset, so CI stays self-contained; commit small fixtures for the
cases a parity run found.

## Releasing

Bump the workspace version in `Cargo.toml` and merge to `main`. After CI passes
on that commit, `Auto release` pushes `v<version>` if the tag does not already
exist and calls `Release`. The scaffolded `quality.yml` downloads that tag's
binary.

A manual push of a `v<version>` tag still starts `Release` without waiting for
CI. If an automatic release fails after creating the tag, rerun the failed
release jobs in the original Auto release run. A new Auto release run skips
existing tags. If no Release job started, confirm that no release is in
progress, then delete the remote tag and manually push it again at the same
tested commit.

The `Release` workflow builds `godot-guard` for `x86_64-unknown-linux-gnu`,
`aarch64-unknown-linux-gnu`, and `aarch64-apple-darwin`, and attaches
`godot-guard-<target>.tar.gz`, holding the single binary (gdformat and gdlint
run inside it), to the tag's GitHub release with a `SHA256SUMS` file. The
release is a draft until all of them are attached; rerunning a failed publish
job finishes the draft. To check a download, run
`sha256sum --check --ignore-missing SHA256SUMS` beside both files.

## Working rules

- Branch from `rust-port`, open PRs into `rust-port` (ready for review).
  `rust-port` reaches `main` only when Pedro says so.
- PR at most 48 KB weighted / 96 KB raw churn, each commit at most 12 KB / 24 KB
  (`~/.agents/skills/split-stacked-prs/references/size-policy.md`); larger work
  is a `gh stack` of at most 5 layers, or several PRs.
- Files at most 20,000 bytes; split along a seam.
- `cargo fmt`, `cargo clippy --all-targets --all-features -- -D warnings`, and
  `cargo test` pass on every commit; run them through `~/.local/bin/host-check`.
- Port the Python's structure: one Rust module per Python module where that
  reads naturally, with the Python's names, so a reviewer can diff them side
  by side. Keep its comments' meaning where they still hold.
  Allowed deviation: `catalogue.rs` holds every rule's facts in one `Rule`
  type, where 0.4.0 spreads them over string tables in several modules. The
  `Rule` also builds and parses its baseline items' keys (`item_key`,
  `item_path`), where 0.4.0 formats them where each item is made.
  Allowed deviation: `selection.rs` holds the script selection that 0.4.0
  spreads over `config.py`, `check.py`, and `snapshot.py`.
  Allowed deviation: `sources.rs` holds where the gate reads its scripts
  from (`Sources`: the working tree, or the index's snapshot) and builds a
  snapshot's Resource map, where 0.4.0 tells the two apart with
  `sources is config` and builds the map in `gate.py`'s `resource_map`.
  Allowed deviation: `resource_map.rs` holds the Resource map, where 0.4.0
  spreads it over `interface.py` and `rules.py`, and `gdrules`'s `inputs.rs`
  counts a script's Inputs.
  Allowed deviation: a `Problem` carries no level. `check` gives each ordinary problem
  its rule's level as it reports them and drops rules set to off, where
  0.4.0 sets a level on each problem as it is made and filters off rules in
  several places.
