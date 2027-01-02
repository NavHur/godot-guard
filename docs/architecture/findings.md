# godot-guard architecture findings

Reviewed 2027-01-02 on main at `243eef280808fa5e65e7fd3146197ba0225aa6e1`.

## New on 2027-01-02

- **Keep each Baseline entry’s line with its value (Strong, open).**
  A missing function can send the reader to the wrong rule. In
  `crates/godot-guard/src/baseline.rs`, `Judge::new` reads the file for line
  numbers and `load` reads it again for values. JSON allows a newline between
  a key and its colon. The line search in `names` misses that key, and
  `key_line` keeps looking past the end of the rule. If the next rule lists
  the same function with the colon on the same line, both reports point there.
  Have the Baseline reader return rule and entry locations with the values
  from one read. Then `Judge` can drop the raw text and both searches.
  In `crates/godot-guard/tests/baseline.rs`, extend the escaped-key case
  by moving the first entry’s colon to the next line. Check that the two
  missing entries point to lines 4 and 8, as promised in `docs/rust-port.md`.

## New on 2026-12-26

Reviewed 2026-12-26 on main at `b5007a5d78a70e046914240cdbc8216c31812bb5`.

- **Preserve the repository name when exporting a Snapshot (Strong, open).**
  I staged one clean script and ran `godot-guard gate --fast --staged` with
  the CLI built from `b5007a5d78a70e046914240cdbc8216c31812bb5`. It passed
  in `game`. Renaming the same directory to `game ` (one trailing space) made
  the gate exit 1 with “No such file or directory” for `game`. Renaming it back
  restored the pass. In `crates/godot-guard/src/sources.rs`, `export` trims all
  whitespace from Git’s top-level path. The path reader in
  `crates/godot-guard/src/tools.rs` already removes only Git’s final newline.
  Share that decoding while keeping the hook’s working tree selection. Repeat
  the rename test in `crates/godot-guard/tests/staged.rs`.
- **Place a lambda’s closing comma and comments together (Worth exploring,
  open).** In `crates/gdformat/src/lambda_end.rs`, a final `match` puts the
  comma on a line of its own. Then `crates/gdformat/src/expression/lists.rs`
  can remove that comma, move comments and put it back. Have the lambda
  formatter report where the body ends, then place the comma and comments
  once. The comma stays at the enclosing statement’s indentation, because
  Godot rejects it at the next entry’s deeper indentation. The next entry’s
  source indentation only decides which comments stay in the body and which
  go above the entry. The existing cases in
  `crates/godot-guard/tests/format_lambdas.rs` must keep passing, with
  `GG_REAL_GODOT` set so that Godot loads the results. They already cover a
  `match` with comments on both sides of the comma and a second format pass.
  No new formatting failure was observed.

## New on 2026-12-19

Reviewed 2026-12-19 on main at `1afef7c67bb4edbf32d3b02ea4074af79f7c09c2`.

- **Keep temporary directory settings out of staged formatting (Strong,
  resolved December 20, #73).** The gate's format step now passes the
  Snapshot's paths and the project root to `gdformat::cli::check_paths`, as
  lint passes `Roots`, and the Snapshot no longer copies a formatter config.
  The original finding follows.
  A staged script passed with no project formatter config. Adding only a
  .gdformatrc with use_spaces set to 4 under TMPDIR made the staged check fail.
  The identical working-tree file still passed. The formatter searches upward
  from the temporary Snapshot. Give the formatter selected paths and a
  configuration root, as lint already does. Resolve project defaults before
  reading Snapshot files. Run both checks on the same tab-indented script with
  an unrelated temporary config, then repeat with an explicit project config.
  (crates/godot-guard/src/sources.rs, crates/godot-guard/src/gate.rs,
  crates/gdformat/src/cli.rs)

- **Decide once what an empty Scope must check (Worth exploring, open).** The
  staged gate chooses whether to export the Baseline, the fast gate decides
  whether to run checks without scripts, and `Judge` decides whether entries are
  forbidden. Both `gate_staged` and `empty_fast_gate` independently test
  `config.baseline` for an empty Scope. Choose between no work, Baseline only
  and script checks before choosing Sources. Cover an empty named subset and a
  Baseline-only commit with forbidden entries and an unrelated unreadable
  script. Existing tests already cover the staged debt case.
  (crates/godot-guard/src/gate.rs, crates/godot-guard/src/baseline.rs)

## Earlier findings

### Still open on December 26

- **Gate steps and Godot invocation (Worth exploring December 5 and 12, open).**
  The display name “import” still selects the phase. Now “analyzer” also
  selects the step that writes the script list. Keep step kind, phase and
  arguments together so tests can inspect planned invocations without launching
  a fake Godot process.
- **Stopping child processes (Worth exploring December 12, open).** Three
  earlier fixes touched `crates/godot-guard/src/tools.rs`. It owns process and
  temporary-directory cleanup while `crates/godot-guard/src/schedule.rs`
  participates in signal handling. Keep cancellation and cleanup together.
- **Configuration keys (Worth exploring December 12, open).** A new key still
  needs coordinated changes to names, defaults, validation and the generated
  template. Derive these from one declaration.
- **Parse a script once (Speculative November 29, possibly resolved December 5,
  reopened December 12).** Format, lint and rule checks still have separate
  parsing paths. Before sharing a parse, check the compatibility and module
  boundaries in `docs/rust-port.md`.
- **Test checks through their interface (Speculative December 5, possibly
  resolved December 12, partly resolved December 19).** Integration tests
  exercise the command’s reported status and diagnostics. Tests in
  `crates/godot-guard/tests/rules.rs` and `crates/godot-guard/tests/baseline.rs`
  still build the Resource map and call `rules::analyze` directly.

### Resolved earlier findings

- **Where the gate reads scripts (Strong, resolved December 20, #75).**
  Worth exploring November 29 and December 5, Strong top pick December 12.
  Selection now drops `.gd` entries whose target is missing or not a file, so
  `Scope.existing_in` is gone and format, lint and check get one list. #65 had
  already replaced the pointer comparison and temporary Config convention with
  explicit Working tree and Snapshot variants in Sources.
- **YAML 1.1 loading (Strong, resolved December 20, #76).** Speculative
  November 29, possibly resolved December 5, reopened December 12. Both
  loaders now call pycompat's `construct_yaml_int` and `construct_yaml_float`.
  The integer constructor checks the sexagesimal fold and sign multiplication,
  so both loaders report overflow as an invalid integer.

### Possibly resolved earlier findings

- **Rule catalogue and levels.** Strong top pick November 29 after seven facts
  were spread across six tables and a misspelling could panic. Partly done
  December 5, with level resolution still the Strong top pick because defaults
  and off filters were scattered. Possibly resolved December 12 after #61. Rule
  names, defaults and advisory status now come from the catalogue.
- **Baseline item identity (Strong December 5, possibly resolved December 12
  after #61).** Four sites built items by hand and different modules joined and
  split path and function names. `Rule` now supplies `item_key` and `item_path`.
- **Script selection (Strong November 29, likely resolved December 5).** Three
  callers interpreted missing or empty lists differently and the gate selected
  twice. Selection now resolves requests to a Scope.
- **Resource map (Worth exploring November 29, possibly resolved December 5).**
  Resource ancestry and the interface checks needed one owner. Sources now
  supplies the staged overlay for the Resource map.
