//! Where the gate reads its scope's scripts from: the working tree, or, for the pre-commit gate, a snapshot
//! of the selected staged scripts as they will be committed, exported from the git index.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{BASELINE_NAME, Config};
use crate::error::{Failure, Result};
use crate::rules::Surfaces;
use crate::scripts::Scripts;
use crate::selection::is_script;
use crate::tools::{Scratch, git};

/// Each tool takes the first of its names found from the working directory upward.
const TOOL_CONFIGS: [[&str; 2]; 2] = [["gdlintrc", ".gdlintrc"], ["gdformatrc", ".gdformatrc"]];

/// The sources of a gate over `project`; a snapshot's copy lives as long as its `Sources`.
pub struct Sources<'a>(Kind<'a>);

enum Kind<'a> {
    WorkingTree(&'a Config),
    Snapshot {
        project: &'a Config,
        /// `project` rooted in the copy.
        config: Box<Config>,
        /// The scripts exported into the copy.
        chosen: Vec<String>,
        _copy: Scratch,
    },
}

impl<'a> Sources<'a> {
    pub fn working_tree(project: &'a Config) -> Sources<'a> {
        Sources(Kind::WorkingTree(project))
    }

    /// A temporary copy of the index's `chosen` scripts and baseline, plus the tool configs.
    ///
    /// The baseline falls back to the working tree's when the index has none.
    pub fn snapshot(project: &'a Config, chosen: &[String]) -> Result<Sources<'a>> {
        let (copy, root) = export(project, chosen)?;
        let mut config = project.clone();
        config.root = root;
        Ok(Sources(Kind::Snapshot {
            project,
            config: Box::new(config),
            chosen: chosen.to_vec(),
            _copy: copy,
        }))
    }

    /// The project's config, rooted where the scripts are read.
    pub fn config(&self) -> &Config {
        match &self.0 {
            Kind::WorkingTree(project) => project,
            Kind::Snapshot { config, .. } => config,
        }
    }

    /// For a snapshot: the index's other scripts as in the working tree, overlaid with the scripts the
    /// snapshot exported. None for the working tree, whose map `check` reads from the root.
    pub fn resource_map(&self, scripts: &Scripts) -> Result<Option<Surfaces>> {
        let Kind::Snapshot {
            project,
            config,
            chosen,
            ..
        } = &self.0
        else {
            return Ok(None);
        };
        let mut surfaces = Surfaces::new(scripts, &project.root, Some(indexed(project, chosen)?));
        surfaces.overlay(scripts, &config.root, chosen.clone());
        Ok(Some(surfaces))
    }
}

/// Scripts in the index below the root, submodules' included, other than `chosen` and hidden ones.
fn indexed(config: &Config, chosen: &[String]) -> Result<Vec<String>> {
    let names = git(config, &["ls-files", "-z", "--recurse-submodules"], None)?;
    Ok(names
        .split('\0')
        .filter(|name| is_script(name) && !chosen.iter().any(|c| c == name))
        .map(str::to_owned)
        .collect())
}

fn nearest(start: &Path, names: &[&str]) -> Option<PathBuf> {
    start
        .ancestors()
        .flat_map(|directory| names.iter().map(move |name| directory.join(name)))
        .find(|p| p.is_file())
}

/// Copy the gdlint and gdformat configs the tools would find from `source` into `target`. Without a gdlint
/// config, gdlint in the copy finds none either and uses the fleet policy, as in the working tree.
fn copy_tool_configs(source: &Path, target: &Path) -> Result<()> {
    for names in TOOL_CONFIGS {
        if let Some(found) = nearest(source, &names) {
            let to = target.join(found.file_name().expect("a config file"));
            fs::copy(&found, &to).map_err(|e| Failure::crash(found.display(), e))?;
        }
    }
    Ok(())
}

/// Export the index's `chosen` scripts and baseline into a temporary directory; the copy and the root
/// in it that matches `config.root`.
fn export(config: &Config, chosen: &[String]) -> Result<(Scratch, PathBuf)> {
    let top = git(config, &["rev-parse", "--show-toplevel"], None)?;
    let top = fs::canonicalize(top.trim()).map_err(|e| Failure::crash(top.trim(), e))?;
    let temp = Scratch::new(".tmp")?;
    let base =
        fs::canonicalize(temp.path()).map_err(|e| Failure::crash(temp.path().display(), e))?;
    let below = config
        .root
        .strip_prefix(&top)
        .map_err(|e| Failure::crash(config.root.display(), e))?;
    let root = base.join(below);
    let tracked = git(config, &["ls-files", "-z", "--", BASELINE_NAME], None)?;
    let tracked: Vec<&str> = tracked
        .split('\0')
        .filter(|name| !name.is_empty())
        .collect();
    let listed: Vec<&str> = chosen
        .iter()
        .map(String::as_str)
        .chain(tracked.iter().copied())
        .collect();
    let prefix = format!("--prefix={}/", base.display());
    git(
        config,
        &["checkout-index", "-z", "--stdin", &prefix],
        Some(&listed.join("\0")),
    )?;
    fs::create_dir_all(&root).map_err(|e| Failure::crash(root.display(), e))?;
    copy_tool_configs(&config.root, &root)?;
    let baseline = config.baseline_path();
    if !tracked.contains(&BASELINE_NAME) && baseline.is_file() {
        fs::copy(&baseline, root.join(BASELINE_NAME))
            .map_err(|e| Failure::crash(baseline.display(), e))?;
    }
    Ok((temp, root))
}
