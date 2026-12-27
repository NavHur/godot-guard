extends SceneTree

## Loads each listed GDScript so that parse errors, and warnings Godot holds at error, surface.
## Warning severities come from Godot's effective project settings.
## Run: godot --headless --path . --script analyze_scripts.gd -- --scripts LIST [--at-error NAME,NAME]
## LIST holds a JSON array of paths relative to res://. --at-error fails warnings that are effectively lower.

const WARNINGS: String = "debug/gdscript/warnings/"
const ERROR: int = 2
const EXCLUDE: int = 0


func _initialize() -> void:
	var paths: Array[String] = _listed_scripts(_argument("--scripts"))
	var problems: int = 0
	if paths.is_empty():
		problems += 1
		printerr("ANALYZER: no scripts to analyze")
	if OS.get_cmdline_user_args().has("--at-error"):
		problems += _report_lowered(_argument("--at-error").split(",", false))
		problems += _report_ignored(paths)
	var failed: int = _count_failed(paths)
	print("Analyzed %d scripts, %d failed to load." % [paths.size(), failed])
	problems += failed
	if problems > 0:
		# An autoload that quits later replaces the exit status, but not a printed error.
		push_error("ANALYZER: %d problem(s)" % problems)
	quit(1 if problems > 0 else 0)


func _argument(name: String) -> String:
	var arguments: PackedStringArray = OS.get_cmdline_user_args()
	var index: int = arguments.find(name)
	return arguments[index + 1] if index >= 0 and index + 1 < arguments.size() else ""


func _listed_scripts(list: String) -> Array[String]:
	var paths: Array[String] = []
	for path: String in JSON.parse_string(FileAccess.get_file_as_string(list)):
		paths.append("res://" + path)
	return paths


## Loads each script, printing those that fail; returns how many did.
func _count_failed(paths: Array[String]) -> int:
	var failed: int = 0
	for path: String in paths:
		var script: GDScript = load(path) as GDScript
		if script == null or not script.can_instantiate():
			failed += 1
			printerr("ANALYZER: failed to load %s" % path)
	return failed


## Prints each required warning below error once feature tags and override.cfg apply; returns how many.
func _report_lowered(names: PackedStringArray) -> int:
	var lowered: int = 0
	if not ProjectSettings.get_setting_with_override(WARNINGS + "enable"):
		lowered += 1
		printerr("ANALYZER: %senable is off: every warning is ignored" % WARNINGS)
	for name: String in names:
		var level: int = ProjectSettings.get_setting_with_override(WARNINGS + name)
		if level != ERROR:
			lowered += 1
			printerr("ANALYZER: %s%s is effectively %d, not %d" % [WARNINGS, name, level, ERROR])
	return lowered


## Prints the first script under each directory rule that ignores its warnings; returns how many rules do.
func _report_ignored(paths: Array[String]) -> int:
	# A Godot without directory_rules ignores addons through its own switch, and warns if the rules are read.
	if not ProjectSettings.has_setting(WARNINGS + "directory_rules"):
		return _report_excluded_addons(paths)
	var rules: Dictionary[String, int] = _directory_rules()
	var reported: Dictionary[String, bool] = {}
	for path: String in paths:
		var directory: String = _deciding_directory(path, rules)
		if directory == "" or rules[directory] != EXCLUDE or reported.has(directory):
			continue
		reported[directory] = true
		printerr(
			"ANALYZER: %sdirectory_rules ignores warnings under %s, such as in %s: set it to 1 or exclude it"
			% [WARNINGS, directory, path]
		)
	return reported.size()


## Prints the first addon script if exclude_addons ignores its warnings; returns how many settings do.
func _report_excluded_addons(paths: Array[String]) -> int:
	if not ProjectSettings.get_setting_with_override(WARNINGS + "exclude_addons"):
		return 0
	for path: String in paths:
		if path.begins_with("res://addons/"):
			printerr(
				"ANALYZER: %sexclude_addons ignores warnings under res://addons/, such as in %s: set it to false or exclude it"
				% [WARNINGS, path]
			)
			return 1
	return 0


func _directory_rules() -> Dictionary[String, int]:
	var rules: Dictionary[String, int] = {}
	var setting: Dictionary = ProjectSettings.get_setting_with_override(WARNINGS + "directory_rules")
	for key: Variant in setting:
		rules[str(key).simplify_path().trim_suffix("/") + "/"] = setting[key]
	return rules


## The deepest directory with a rule above `path`, whose rule Godot applies; "" without one.
func _deciding_directory(path: String, rules: Dictionary[String, int]) -> String:
	var deciding: String = ""
	for directory: String in rules:
		if path.begins_with(directory) and directory.length() > deciding.length():
			deciding = directory
	return deciding
