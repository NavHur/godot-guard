# godot-guard

Guardrails for Godot 4 projects: format, lint, analyzer, and rule checks over a
project's GDScript, gated by a ratchet baseline.

## Language

### Selecting scripts

**Scope**:
The scripts a command covers, resolved from what it was asked for (every
scanned script, named files or directories, or the staged scripts).
_Avoid_: selection (that is the request, not its result), file list

**Sources**:
Where the gate reads the scripts in its **Scope** from: the **Working tree** or
a **Snapshot**.
_Avoid_: sources config, copy

**Working tree**:
The project's files on disk as they are now; the **Sources** of every run that
is not staged.

**Snapshot**:
The index's content of the staged scripts and the **Baseline**, exported to a
temporary copy so the pre-commit gate judges what will be committed.
_Avoid_: staged copy, sources

**Resource map**:
Each script's `extends` chain and `class_name`, used to exempt scripts that
extend `Resource` from the interface cap. For a **Snapshot**, the **Scope**'s
scripts come from the **Snapshot** and the index's other scripts from the
**Working tree**.
_Avoid_: surfaces (an implementation name)

### Checking

**Inputs**:
What a parent decides when it uses a script, and what the interface cap limits:
the script's exported variables, its signals, and the parameters of its
`_init`, `setup` and `configure` methods. `@export_storage` and
`@export_tool_button` variables are not **Inputs**: a parent sets no value
through them. A script that does not parse has none to measure.
_Avoid_: surface, interface (that is a module's)

**Baseline**:
The committed file recording over-limit measurements for ratcheted rules.
New or worse violations fail `check`. When an in-scope violation improves or
disappears, `check` fails until the entry is lowered or removed. With
`baseline: false` it grants nothing, and any entry left in it fails.

**Fleet policy**:
The gdlint config godot-guard lints with when a project has no `gdlintrc` or
`.gdlintrc`: gdlint's defaults, with a leading `_` allowed on local variable
names and `.godot` and `.venv` excluded from directory walks.
_Avoid_: default gdlintrc (gdlint's own defaults differ)
