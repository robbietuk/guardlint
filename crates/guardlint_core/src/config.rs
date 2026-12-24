use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// `guardlint.toml`, or `[tool.guardlint]` in `pyproject.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Config {
    /// The folder that every other path is relative to.
    #[serde(skip)]
    pub root: PathBuf,
    /// What to check when no path is given. Defaults to the whole project.
    pub include: Vec<PathBuf>,
    pub exclude: Vec<String>,
    /// Folders that imports start from. Defaults to `src` if it exists, and the root.
    pub src: Vec<PathBuf>,
    /// The project's virtual environment. Defaults to `.venv`, then the active one.
    pub python: Option<PathBuf>,
    /// Replaces the default set of built-in rules.
    pub select: Option<Vec<String>>,
    /// Adds to the default set.
    pub extend_select: Vec<String>,
    pub ignore: Vec<String>,
    /// Settings by rule id.
    pub rules: BTreeMap<String, RuleOptions>,
    /// Everything else belongs to a plugin, such as `[[ban]]`.
    #[serde(skip)]
    pub sections: BTreeMap<String, toml::Value>,
}

/// The settings for some paths, and what the user should know about the choice.
pub struct Discovered {
    pub config: Config,
    pub notes: Vec<String>,
}

/// Settings every rule has, plus the rule's own.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct RuleOptions {
    /// Files where the rule does not apply.
    pub allow_in: Vec<String>,
    /// Replaces the rule's own help text.
    pub message: Option<String>,
    #[serde(flatten)]
    pub own: toml::Table,
}

/// Where the project's Python lives. Plugins that run Python need it.
#[derive(Debug, Clone, Default)]
pub struct Environment {
    pub root: PathBuf,
    /// The folder of the virtual environment, when there is one.
    pub prefix: Option<PathBuf>,
}

impl Config {
    /// Finds the nearest settings in `start` and the folders above it.
    ///
    /// A `pyproject.toml` without settings does not end the search, since a package inside a
    /// larger project has one too. The nearest is the project only when there are no settings.
    pub fn discover(start: &Path) -> Result<Self> {
        if let Some(file) = settings_file(start)? {
            return Self::from_file(&file);
        }
        let nearest = start
            .ancestors()
            .find(|folder| folder.join("pyproject.toml").is_file());
        Self::from_table(toml::Table::new(), nearest.unwrap_or(start))
    }

    /// Finds the settings for checking `paths` from the folder `here`.
    ///
    /// Those of `here` hold for everything in their project. Paths elsewhere bring their own.
    pub fn discover_for(here: &Path, paths: &[PathBuf]) -> Result<Discovered> {
        let same = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let local = settings_file(here)?;
        let folders: BTreeSet<PathBuf> = paths
            .iter()
            .map(|path| crate::files::absolute(here, path))
            .filter(|path| path.exists())
            .filter_map(|path| {
                if path.is_dir() {
                    Some(path)
                } else {
                    path.parent().map(Path::to_path_buf)
                }
            })
            .collect();
        let mut notes = Vec::new();
        // By their real path, since a link can lead to the same file.
        let mut wanted = BTreeMap::new();
        let mut passed_over = BTreeSet::new();
        for folder in folders {
            if let Some(local) = &local
                && let Some(project) = local.parent()
                && folder.starts_with(project)
            {
                wanted.insert(same(local), local.clone());
                // Settings that can't be read do not matter when they are not used.
                if let Ok(Some(own)) = nearest_settings(&folder)
                    && own != *local
                {
                    passed_over.insert(own);
                }
            } else if let Some(own) = settings_file(&folder)? {
                wanted.entry(same(&own)).or_insert(own);
            }
        }
        if wanted.len() > 1 {
            let files: Vec<String> = wanted
                .values()
                .map(|file| format!("  {}", file.display()))
                .collect();
            bail!(
                "these paths belong to projects with different settings:\n{}\n\
                 Check one project at a time, or choose with --config.",
                files.join("\n")
            );
        }
        let Some(file) = wanted.into_values().next() else {
            return Ok(Discovered {
                config: Self::discover(here)?,
                notes,
            });
        };
        for own in passed_over {
            notes.push(format!(
                "{} is not used, because this run started in the project of {}. To use it, run \
                 guardlint in its folder, or pass it to --config.",
                own.display(),
                file.display()
            ));
        }
        let config = Self::from_file(&file)?;
        if !here.starts_with(&config.root) {
            notes.push(format!(
                "using the settings in {}. Paths are relative to its folder.",
                file.display()
            ));
        }
        Ok(Discovered { config, notes })
    }

    /// Whether a rule runs, going by the settings alone.
    pub(crate) fn runs(&self, id: &str, default: bool) -> bool {
        // Rules the user wrote run unless they are ignored: writing one is choosing it.
        let own = id.starts_with("local/") || id.starts_with("python/");
        let base = match &self.select {
            Some(select) => picked(select, id),
            None => default,
        };
        (own || base || picked(&self.extend_select, id)) && !picked(&self.ignore, id)
    }

    /// Whether the settings stop a rule that would otherwise run.
    pub(crate) fn turns_off(&self, id: &str, default: bool) -> bool {
        !self.runs(id, default) && (default || picked(&self.ignore, id))
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let folder = path.parent().unwrap_or(Path::new("."));
        let table = if path
            .file_name()
            .is_some_and(|name| name == "pyproject.toml")
        {
            pyproject_table(path)?
                .with_context(|| format!("{} has no [tool.guardlint]", path.display()))?
        } else {
            read_toml(path)?
        };
        Self::from_table(table, folder).with_context(|| format!("in {}", path.display()))
    }

    pub fn from_table(mut table: toml::Table, root: &Path) -> Result<Self> {
        // Arrays of tables and the `plugins` table are owned by plugins, which check them.
        let mut sections = BTreeMap::new();
        for name in ["ban", "pattern", "text", "python-plugins"] {
            if let Some(value) = table.remove(name) {
                sections.insert(name.to_string(), value);
            }
        }
        let mut config: Self = table.try_into()?;
        config.sections = sections;
        config.root = std::path::absolute(root)?;
        Ok(config)
    }

    /// Folders that imports start from, as absolute paths that exist.
    pub(crate) fn source_roots(&self) -> Result<Vec<PathBuf>> {
        if self.src.is_empty() {
            let src = self.root.join("src");
            let mut roots = Vec::new();
            if src.is_dir() {
                roots.push(src);
            }
            roots.push(self.root.clone());
            return Ok(roots);
        }
        self.src
            .iter()
            .map(|path| {
                let path = crate::files::absolute(&self.root, path);
                if !path.is_dir() {
                    bail!(
                        "`src` names a folder that does not exist: {}",
                        path.display()
                    );
                }
                Ok(path)
            })
            .collect()
    }
}

/// Whether a selector names this rule: by itself, by its plugin, or as `all`.
pub(crate) fn picks(selector: &str, id: &str) -> bool {
    selector == "all" || selector == id || id.split('/').next() == Some(selector)
}

pub(crate) fn picked(selectors: &[String], id: &str) -> bool {
    selectors.iter().any(|selector| picks(selector, id))
}

/// The file with the settings to use, in `start` or the nearest folder above it.
fn settings_file(start: &Path) -> Result<Option<PathBuf>> {
    let found = nearest_settings(start)?;
    if let Some(own) = &found
        && own.ends_with("guardlint.toml")
    {
        // A broken `pyproject.toml` is another tool's problem while these settings are used.
        let pyproject = own.with_file_name("pyproject.toml");
        if pyproject.is_file() && matches!(pyproject_table(&pyproject), Ok(Some(_))) {
            bail!(
                "{} and [tool.guardlint] in {} both have settings, and only one would be used. \
                 Keep one of them, or choose with --config.",
                own.display(),
                pyproject.display()
            );
        }
    }
    Ok(found)
}

fn nearest_settings(start: &Path) -> Result<Option<PathBuf>> {
    for folder in start.ancestors() {
        let own = folder.join("guardlint.toml");
        let pyproject = folder.join("pyproject.toml");
        if own.is_file() {
            return Ok(Some(own));
        }
        if pyproject.is_file() && pyproject_table(&pyproject)?.is_some() {
            return Ok(Some(pyproject));
        }
    }
    Ok(None)
}

fn read_toml(path: &Path) -> Result<toml::Table> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    text.parse()
        .with_context(|| format!("could not read {}", path.display()))
}

fn pyproject_table(path: &Path) -> Result<Option<toml::Table>> {
    let mut table = read_toml(path)?;
    let Some(toml::Value::Table(mut tool)) = table.remove("tool") else {
        return Ok(None);
    };
    match tool.remove("guardlint") {
        None => Ok(None),
        Some(toml::Value::Table(own)) => Ok(Some(own)),
        Some(_) => bail!("[tool.guardlint] in {} must be a table", path.display()),
    }
}

/// The part of the configuration that one plugin may read.
///
/// The core notes what was read, so that a misspelt option is an error, not a silent no-op.
pub struct PluginConfig<'a> {
    pub(crate) plugin: String,
    pub(crate) config: &'a Config,
    pub(crate) environment: &'a Environment,
    pub(crate) read: BTreeSet<(String, String)>,
}

impl PluginConfig<'_> {
    pub fn environment(&self) -> &Environment {
        self.environment
    }

    /// An option of one of this plugin's rules, such as `max` in `[rules."structure/max-file-lines"]`.
    pub fn option<T: DeserializeOwned>(&mut self, rule: &str, key: &str) -> Result<Option<T>> {
        let id = format!("{}/{rule}", self.plugin);
        self.read.insert((id.clone(), key.to_string()));
        let Some(value) = self
            .config
            .rules
            .get(&id)
            .and_then(|options| options.own.get(key))
        else {
            return Ok(None);
        };
        value
            .clone()
            .try_into()
            .map(Some)
            .with_context(|| format!("bad value for `{key}` in [rules.\"{id}\"]"))
    }

    /// A top-level section, such as every `[[ban]]`.
    pub fn section<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.config
            .sections
            .get(name)
            .map(|value| {
                value
                    .clone()
                    .try_into()
                    .with_context(|| format!("in `{name}`"))
            })
            .transpose()
    }
}
