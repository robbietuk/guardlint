use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

use crate::ast::PythonVersion;

/// `guardlint.toml`, or `[tool.guardlint]` in `pyproject.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Config {
    /// The folder that every other path is relative to.
    #[serde(skip)]
    pub root: PathBuf,
    /// Where the settings come from, if anywhere.
    #[serde(skip)]
    pub file: Option<PathBuf>,
    /// What to check when no path is given. Defaults to the whole project.
    pub include: Vec<PathBuf>,
    pub exclude: Vec<String>,
    /// Folders that imports start from. Defaults to `src` if it exists, and the root.
    pub src: Vec<PathBuf>,
    /// The project's virtual environment. Defaults to `.venv`, then the active one.
    /// In a hook of pre-commit, that is pre-commit's, with an active conda environment after it.
    pub python: Option<PathBuf>,
    /// The oldest Python that the project supports, such as `py312`. Defaults to the one in
    /// `requires-python`. `None` when nothing says.
    #[serde(deserialize_with = "target_version")]
    pub target_version: Option<PythonVersion>,
    /// What `requires-python` holds, when it does not say which Python is the oldest.
    #[serde(skip)]
    pub(crate) unclear_python: Option<String>,
    /// Replaces the default set of built-in rules.
    pub select: Option<Vec<String>>,
    /// Adds to the default set.
    pub extend_select: Vec<String>,
    pub ignore: Vec<String>,
    /// Settings by rule id.
    pub rules: BTreeMap<String, RuleOptions>,
    /// Parts of the project that may only import some of each other.
    pub layer: Vec<Layer>,
    /// Why the rules in Python are left out, so that nothing in the project is run. `None` runs them.
    #[serde(skip)]
    pub no_python_plugins: Option<String>,
    /// Everything else belongs to a plugin, such as `[[ban]]`.
    #[serde(skip)]
    pub sections: BTreeMap<String, toml::Value>,
    /// The names that `sections` can have. See [`crate::Plugin::sections`].
    #[serde(skip)]
    pub(crate) plugin_sections: Vec<&'static str>,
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
    /// The only files where the rule applies. Everywhere, when there are none.
    pub only_in: Vec<String>,
    /// Files where the rule does not apply.
    pub allow_in: Vec<String>,
    /// Whether a comment can make an exception. Yes, unless it says no.
    pub inline_exceptions: Option<bool>,
    /// Replaces the rule's own help text.
    pub message: Option<String>,
    #[serde(flatten)]
    pub own: toml::Table,
}

/// A part of the project, and the other parts that it may import.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Layer {
    pub id: String,
    /// Files and folders, not patterns.
    pub paths: Vec<String>,
    pub may_import: Vec<String>,
}

impl Layer {
    pub(crate) fn rule_id(&self) -> String {
        format!("local/{}", self.id)
    }

    /// Whether this layer may not import `other`.
    pub fn refuses(&self, other: &Self) -> bool {
        self.id != other.id && !self.may_import.contains(&other.id)
    }
}

/// A file or folder of the project, as the code can import it.
#[derive(Debug, Clone)]
pub struct Importable {
    /// Relative to the root, with forward slashes, and without the `.py` of a file.
    pub path: String,
    /// The full names that it can have, the shortest first. There are several when imports can start in
    /// several folders, as in `app.view` and `src.app.view`.
    pub names: Vec<String>,
}

/// Where the project's Python lives. Plugins that run Python need it.
#[derive(Debug, Clone, Default)]
pub struct Environment {
    pub root: PathBuf,
    /// The folder of the project's environment, when there is one.
    pub prefix: Option<PathBuf>,
    /// The program that the `python` setting names, when it names one instead of a folder.
    pub program: Option<PathBuf>,
}

impl Config {
    /// Finds the nearest settings in `start` and the folders above it.
    ///
    /// A `pyproject.toml` without settings does not end the search, since a package inside a
    /// larger project has one too. The nearest is the project only when there are no settings. One
    /// that can't be read as TOML is an error only when it mentions guardlint, because it may
    /// belong to something else that this project happens to be in.
    ///
    /// `sections` are the names of the sections that belong to plugins, here and below.
    pub fn discover(start: &Path, sections: &[&'static str]) -> Result<Self> {
        if let Some(file) = settings_file(start, &mut HashMap::new())? {
            refuse_two_places(&file)?;
            return Self::from_file(&file, sections);
        }
        Self::from_table(toml::Table::new(), without_settings(start), sections)
    }

    /// The folder that [`Config::discover`] takes for the project, also when the settings there have a mistake.
    pub fn project_around(start: &Path) -> PathBuf {
        start
            .ancestors()
            .find(|folder| !matches!(settings_in(folder), Ok(None)))
            .unwrap_or_else(|| without_settings(start))
            .to_path_buf()
    }

    /// Finds the settings for checking `paths` from the folder `here`.
    ///
    /// Those of `here` hold for everything in their project. Paths elsewhere bring their own.
    pub fn discover_for(
        here: &Path,
        paths: &[PathBuf],
        sections: &[&'static str],
    ) -> Result<Discovered> {
        let mut known = HashMap::new();
        let local = settings_file(here, &mut known)?;
        // By their real path, since a link can lead to the same file. `None` is no settings.
        let real = |file: &Option<PathBuf>| {
            file.as_ref()
                .map(|file| file.canonicalize().unwrap_or_else(|_| file.clone()))
        };
        let mut wanted = BTreeMap::new();
        let mut nearer = Vec::new();
        let mut seen = BTreeSet::new();
        for path in paths {
            let path = crate::files::absolute(here, path);
            let folder = if path.is_dir() {
                path.as_path()
            } else {
                path.parent().unwrap_or(&path)
            };
            // `Engine::check` reports a path that does not exist.
            if !path.exists() || !seen.insert(folder.to_path_buf()) {
                continue;
            }
            let found = if let Some(local) = &local
                && let Some(project) = local.parent()
                && folder.starts_with(project)
            {
                // Settings that can't be read do not matter when they are not used.
                nearer.extend(settings_file(folder, &mut known).ok().flatten());
                Some(local.clone())
            } else {
                settings_file(folder, &mut known)?.or_else(|| local.clone())
            };
            wanted.entry(real(&found)).or_insert((found, path));
        }
        if wanted.len() > 1 {
            let paths: Vec<String> = wanted
                .values()
                .map(|(file, path)| {
                    let file = file.as_ref().map_or_else(
                        || "no settings".to_string(),
                        |file| format!("the settings in {}", file.display()),
                    );
                    format!("  {} has {file}", path.display())
                })
                .collect();
            bail!(
                "these paths need different settings:\n{}\nCheck them one at a time, or choose \
                 the settings with --config.",
                paths.join("\n")
            );
        }
        let chosen = wanted
            .into_values()
            .next()
            .map_or(local.clone(), |one| one.0);
        let mut notes = unreadable_pyprojects(&known);
        let Some(file) = &chosen else {
            let config = Self::discover(here, sections)?;
            return Ok(Discovered { config, notes });
        };
        refuse_two_places(file)?;
        let config = Self::from_file(file, sections)?;
        let beside = file.with_file_name("pyproject.toml");
        if beside.is_file() && read_toml(&beside).is_err() {
            notes.push(format!(
                "{} can't be read, so any `requires-python` or settings in it are not used.",
                beside.display()
            ));
        }
        if !here.starts_with(&config.root) {
            notes.push(uses_settings_in(file));
        }
        nearer.extend(local);
        let passed_over: BTreeSet<PathBuf> = nearer
            .into_iter()
            .filter(|other| real(&Some(other.clone())) != real(&chosen))
            .collect();
        for other in passed_over {
            notes.push(format!(
                "the settings in {} are not used, because this run uses those in {}. Choose \
                 others with --config.",
                other.display(),
                file.display()
            ));
        }
        Ok(Discovered { config, notes })
    }

    /// Whether a rule runs, going by the settings alone.
    pub(crate) fn runs(&self, id: &str, default: bool) -> bool {
        // Rules the user wrote run unless they are ignored: writing one is choosing it.
        let base = match &self.select {
            Some(select) => picked(select, id),
            None => default,
        };
        (is_own(id) || base || picked(&self.extend_select, id)) && !picked(&self.ignore, id)
    }

    /// Whether a rule in Python could run, going by the settings and by `--select`. Reading those rules
    /// means running their files, so that is only done when they are wanted.
    pub(crate) fn wants_python_plugins(&self, select: &[String]) -> bool {
        let is_python =
            |selector: &String| selector == "all" || selector.split('/').next() == Some(PYTHON);
        if select.is_empty() {
            !picked(&self.ignore, PYTHON)
        } else {
            select.iter().any(is_python)
        }
    }

    /// Whether this names a rule in Python, when those were left out. Then nothing can tell whether
    /// it exists.
    pub(crate) fn is_left_out(&self, name: &str) -> bool {
        self.no_python_plugins.is_some()
            && self.sections.contains_key("python-plugins")
            && name.split('/').next() == Some(PYTHON)
    }

    /// Whether the settings stop a rule that would otherwise run.
    pub(crate) fn turns_off(&self, id: &str, default: bool) -> bool {
        !self.runs(id, default) && (default || picked(&self.ignore, id))
    }

    pub fn from_file(path: &Path, sections: &[&'static str]) -> Result<Self> {
        Self::from_document(path, read_toml(path)?, sections)
    }

    /// The settings that a file held when it was `table`.
    pub(crate) fn from_document(
        path: &Path,
        table: toml::Table,
        sections: &[&'static str],
    ) -> Result<Self> {
        let folder = path.parent().unwrap_or(Path::new("."));
        let table = if path.ends_with("pyproject.toml") {
            own_table(path, table)?
                .with_context(|| format!("{} has no [tool.guardlint]", path.display()))?
        } else {
            table
        };
        let mut config = Self::from_table(table, folder, sections)
            .with_context(|| format!("in {}", path.display()))?;
        config.file = Some(crate::files::absolute(
            &std::path::absolute(path)?,
            Path::new(""),
        ));
        Ok(config)
    }

    pub fn from_table(
        mut table: toml::Table,
        root: &Path,
        sections: &[&'static str],
    ) -> Result<Self> {
        // The plugins that own these check them.
        let own = sections
            .iter()
            .filter_map(|&name| Some((name.to_string(), table.remove(name)?)))
            .collect();
        let mut config: Self = table.try_into()?;
        config.sections = own;
        config.plugin_sections = sections.to_vec();
        // Without `..`, so that it looks the same as the paths of the files in it.
        config.root = crate::files::absolute(&std::path::absolute(root)?, Path::new(""));
        config.leave_links();
        config.limit_layers()?;
        if config.target_version.is_none()
            && let Some(required) = required_python(&config.root)
        {
            config.target_version = oldest_allowed(&required);
            if config.target_version.is_none() {
                config.unclear_python = Some(required);
            }
        }
        Ok(config)
    }

    /// Writes absolute paths that lead into the project through a link, such as `/var` on macOS, the way the
    /// root is written. Otherwise they look like they are outside it. [`Self::included`] does it for `include`.
    fn leave_links(&mut self) {
        for path in &mut self.src {
            if let Some(inside) = crate::files::through_link(&self.root, path) {
                *path = inside;
            }
        }
        for path in self.layer.iter_mut().flat_map(|layer| &mut layer.paths) {
            if let Some(inside) = crate::files::through_link(&self.root, Path::new(path)) {
                *path = inside.to_string_lossy().into_owned();
            }
        }
    }

    /// Has the rule of each layer run only in that layer.
    fn limit_layers(&mut self) -> Result<()> {
        for layer in &self.layer {
            if !self.layer.iter().any(|other| layer.refuses(other)) {
                continue;
            }
            let id = layer.rule_id();
            let options = self.rules.entry(id.clone()).or_default();
            if !options.only_in.is_empty() {
                bail!(
                    "[rules.\"{id}\"] has `only-in`, but `paths` of the layer says where it runs"
                );
            }
            // Written like the paths of the files, also when it was `src/../lib` or an absolute path.
            let paths = layer.paths.iter().map(|path| {
                let full = crate::files::absolute(&self.root, Path::new(path));
                crate::files::display_path(&self.root, &full)
            });
            options.only_in = paths.collect();
        }
        Ok(())
    }

    /// The same settings, but with every rule running whatever Python it needs.
    #[must_use]
    pub fn for_any_python(self) -> Self {
        Self {
            target_version: None,
            unclear_python: None,
            ..self
        }
    }

    /// What `include` names, as absolute paths.
    pub fn included(&self) -> impl Iterator<Item = PathBuf> {
        self.include
            .iter()
            .map(|entry| crate::files::as_in(&self.root, entry))
    }

    /// The absolute path of a file, written the way the paths in [`Self::included`] are.
    #[must_use]
    pub fn as_in_project(&self, path: &Path) -> PathBuf {
        crate::files::as_in(&self.root, path)
    }

    /// Fails when `include` leaves `path` out and has an entry that does not exist, which may be the one
    /// that was meant for it. What `exclude` covers is left out whatever `include` says.
    pub fn check_left_out(&self, path: &Path) -> Result<()> {
        let path = &self.as_in_project(path);
        let include: Vec<PathBuf> = self.included().collect();
        if include.iter().any(|entry| path.starts_with(entry)) {
            return Ok(());
        }
        let Some(missing) = include.iter().find(|entry| !entry.exists()) else {
            return Ok(());
        };
        let exclude = crate::files::PathMatcher::new(&self.exclude).context("in `exclude`")?;
        if exclude.matches(&crate::files::display_path(&self.root, path)) {
            return Ok(());
        }
        bail!(
            "`include` names something that does not exist: {}. So nobody can tell whether \
             it should cover {}. It takes files and folders, not patterns.",
            missing.display(),
            path.display()
        );
    }

    /// Folders that imports start from, as absolute paths that exist, which `is_dir` tells.
    pub(crate) fn source_roots(&self, is_dir: impl Fn(&Path) -> bool) -> Result<Vec<PathBuf>> {
        if self.src.is_empty() {
            let src = self.root.join("src");
            let mut roots = Vec::new();
            if is_dir(&src) {
                roots.push(src);
            }
            roots.push(self.root.clone());
            return Ok(roots);
        }
        self.src
            .iter()
            .map(|path| {
                let path = crate::files::absolute(&self.root, path);
                if !is_dir(&path) {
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

/// Where imports of a file or folder start, going by the folders around it.
struct Start<'a> {
    folder: &'a Path,
    /// Its name from there, as in `app.view`.
    name: String,
    /// Whether a package around it or a folder called `src` says so. Otherwise, it is only the folder that it is in.
    is_evident: bool,
}

/// `path` is what `module` names, which has no `.py`.
fn start_of_imports<'a>(root: &Path, path: &'a Path, module: &Path) -> Option<Start<'a>> {
    let parent = path.parent()?;
    let mut around = parent.ancestors();
    // In `src`, imports start there, although a folder on the way may lack its `__init__.py`.
    let src = around.find(|folder| folder.ends_with("src") && !root.starts_with(folder));
    src.into_iter().chain([parent]).find_map(|from| {
        let mut around = from.ancestors();
        let folder = around.find(|folder| !folder.join("__init__.py").is_file())?;
        Some(Start {
            folder,
            name: module_name(module, folder)?,
            is_evident: src == Some(from) || folder != parent,
        })
    })
}

/// The name of a module when imports start in `start`, as in `app.view`. `None` where it is not inside, or
/// when Python has no such name.
fn module_name(module: &Path, start: &Path) -> Option<String> {
    let inside = module.strip_prefix(start).ok()?.iter();
    let parts: Vec<_> = inside.map(|part| part.to_string_lossy()).collect();
    let is_name = |part: &str| {
        !part.starts_with(|c: char| c.is_ascii_digit())
            && !part.is_empty()
            && part.chars().all(|c| c.is_alphanumeric() || c == '_')
    };
    (!parts.is_empty() && parts.iter().all(|part| is_name(part))).then(|| parts.join("."))
}

/// A folder as `src` has it: `libs/core`, `.` for the root, and `..` for the one around it.
fn as_in_src(root: &Path, folder: &Path) -> String {
    if let Ok(above) = root.strip_prefix(folder) {
        let ups = vec![".."; above.iter().count()].join("/");
        return if ups.is_empty() { ".".into() } else { ups };
    }
    crate::files::display_path(root, folder)
}

/// Folders as they are written in the brackets of `src = []`.
fn list_in_src<'a>(root: &Path, folders: impl IntoIterator<Item = &'a PathBuf>) -> String {
    let folders = folders.into_iter();
    let folders = folders.map(|folder| format!("\"{}\"", as_in_src(root, folder)));
    folders.collect::<Vec<_>>().join(", ")
}

/// The plugin for rules in Python.
pub(crate) const PYTHON: &str = "python";

/// Whether the project wrote this rule itself.
pub(crate) fn is_own(id: &str) -> bool {
    id.starts_with("local/") || id.starts_with("python/")
}

/// Whether a selector names this rule: by itself, by its plugin, or as `all`.
pub(crate) fn picks(selector: &str, id: &str) -> bool {
    selector == "all" || selector == id || id.split('/').next() == Some(selector)
}

pub(crate) fn picked(selectors: &[String], id: &str) -> bool {
    selectors.iter().any(|selector| picks(selector, id))
}

/// For a project other than the one that the user is in.
pub fn uses_settings_in(file: &Path) -> String {
    format!(
        "using the settings in {}. Paths are relative to its folder.",
        file.display()
    )
}

/// Refuses settings beside others in the same folder, since only one of them would be used.
fn refuse_two_places(used: &Path) -> Result<()> {
    let pyproject = used.with_file_name("pyproject.toml");
    // One that can't be read is no error while these settings are used, only a note.
    if used.ends_with("guardlint.toml")
        && pyproject.is_file()
        && matches!(pyproject_table(&pyproject), Ok(Some(_)))
    {
        bail!(
            "{} and [tool.guardlint] in {} both have settings, and only one would be used. \
             Keep one of them, or choose with --config.",
            used.display(),
            pyproject.display()
        );
    }
    Ok(())
}

/// The project around `start` when there are no settings.
fn without_settings(start: &Path) -> &Path {
    start
        .ancestors()
        .find(|folder| folder.join("pyproject.toml").is_file())
        .unwrap_or(start)
}

/// The nearest file with settings, in `start` and the folders above it. `known` keeps what each
/// folder has, since many paths share the folders above them.
fn settings_file(
    start: &Path,
    known: &mut HashMap<PathBuf, Option<PathBuf>>,
) -> Result<Option<PathBuf>> {
    for folder in start.ancestors() {
        let own = if let Some(own) = known.get(folder) {
            own.clone()
        } else {
            let own = settings_in(folder)?;
            known.insert(folder.to_path_buf(), own.clone());
            own
        };
        if own.is_some() {
            return Ok(own);
        }
    }
    Ok(None)
}

/// What to say about each `pyproject.toml` that the search passed over because it is no file, such as a
/// link to nothing. Whether it was meant to hold settings can't be known, so that is no error.
fn unreadable_pyprojects(searched: &HashMap<PathBuf, Option<PathBuf>>) -> Vec<String> {
    let paths: BTreeSet<PathBuf> = searched
        .iter()
        .filter(|(_, own)| own.is_none())
        .map(|(folder, _)| folder.join("pyproject.toml"))
        .filter(|path| !path.is_file() && path.symlink_metadata().is_ok())
        .collect();
    paths
        .iter()
        .map(|path| {
            format!(
                "{} is a broken link or can't be read as a file, so any settings in it are not used.",
                path.display()
            )
        })
        .collect()
}

/// The file with settings in this folder. A `pyproject.toml` that can't be read as TOML is an error
/// only when it mentions guardlint.
fn settings_in(folder: &Path) -> Result<Option<PathBuf>> {
    let own = folder.join("guardlint.toml");
    // Also when it can't be read, such as a link to nothing. Reading it then says so. Passing over it
    // would switch off every rule in it without a word.
    if own.symlink_metadata().is_ok() {
        return Ok(Some(own));
    }
    let pyproject = folder.join("pyproject.toml");
    if !pyproject.is_file() {
        return Ok(None);
    }
    let table = match pyproject_table(&pyproject) {
        Err(error) if mentions_guardlint(&pyproject)? => return Err(error),
        found => found.unwrap_or_default(),
    };
    Ok(table.map(|_| pyproject))
}

/// Reads `py312`, the way Ruff writes it.
fn target_version<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PythonVersion>, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.strip_prefix("py3")
        .and_then(number)
        .map(|minor| Some(PythonVersion { major: 3, minor }))
        .ok_or_else(|| {
            serde::de::Error::custom(format!(
                "`target-version` is \"{text}\", but has to look like \"py312\""
            ))
        })
}

/// A number written with digits alone, since `parse` takes `+12` too.
fn number(text: &str) -> Option<u8> {
    let digits = text.chars().all(|letter| letter.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

/// What `requires-python` in the project's `pyproject.toml` holds. A file that
/// can't be read says nothing here: what to do about that is decided where settings are looked for.
fn required_python(root: &Path) -> Option<String> {
    let table = read_toml(&root.join("pyproject.toml")).ok()?;
    let required = table.get("project")?.get("requires-python")?.as_str()?;
    Some(required.to_string())
}

/// The oldest Python that a version specifier such as `>=3.10,<4` allows.
fn oldest_allowed(specifier: &str) -> Option<PythonVersion> {
    specifier
        .split(',')
        .filter_map(|clause| {
            let clause = clause.trim();
            // What `<` and `!=` leave out does not say where the versions start.
            let version = ["===", "==", "~=", ">=", ">"]
                .iter()
                .find_map(|operator| clause.strip_prefix(operator))?;
            let mut parts = version.trim().split('.');
            let major = number(parts.next()?)?;
            let minor = parts.next().map_or(Some(0), |minor| match minor {
                "*" => Some(0),
                // `12rc1` is a version before 3.12, but has what 3.12 brings.
                minor => number(minor.split(|c: char| !c.is_ascii_digit()).next()?),
            })?;
            Some(PythonVersion { major, minor })
        })
        .max()
}

fn read_toml(path: &Path) -> Result<toml::Table> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    text.parse()
        .with_context(|| format!("could not read {}", path.display()))
}

fn mentions_guardlint(path: &Path) -> Result<bool> {
    let text = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    // Without the zeros, UTF-16 can be searched too.
    let text: Vec<u8> = text.into_iter().filter(|&byte| byte != 0).collect();
    Ok(String::from_utf8_lossy(&text).contains("guardlint"))
}

fn pyproject_table(path: &Path) -> Result<Option<toml::Table>> {
    own_table(path, read_toml(path)?)
}

/// The part of a `pyproject.toml` that is for guardlint.
fn own_table(path: &Path, mut table: toml::Table) -> Result<Option<toml::Table>> {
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
    pub(crate) notes: Vec<String>,
    /// Folders that a note asked to add to `src`.
    pub(crate) missing_starts: BTreeSet<PathBuf>,
}

impl PluginConfig<'_> {
    pub fn environment(&self) -> &Environment {
        self.environment
    }

    /// Tells the user something about the settings that is not an error.
    pub fn note(&mut self, note: String) {
        self.notes.push(note);
    }

    /// Whether nothing in the project may be run.
    pub fn no_python_plugins(&self) -> bool {
        self.config.no_python_plugins.is_some()
    }

    /// The oldest Python that the project supports, when that is known.
    pub fn target_version(&self) -> Option<PythonVersion> {
        self.config.target_version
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

    /// Every `[[layer]]`.
    pub fn layers(&self) -> &[Layer] {
        &self.config.layer
    }

    /// How the code can import a file or folder of the project, such as `src/app/view`. An error when that is
    /// not certain.
    pub fn importable(&mut self, path: &str) -> Result<Importable> {
        let config = self.config;
        let full = crate::files::absolute(&config.root, Path::new(path));
        if !full.exists() {
            bail!("`{path}` does not exist. Write files and folders, not patterns.");
        }
        let is_file = full.is_file();
        let module = if is_file {
            full.with_extension("")
        } else {
            full.clone()
        };
        let likely = start_of_imports(&config.root, &full, &module);
        let mut starts = config.source_roots(Path::is_dir)?;
        starts.retain(|start| full.starts_with(start));
        if starts.is_empty() {
            let such_as = likely
                .filter(|start| start.folder.starts_with(&config.root))
                .map(|start| {
                    let folder = as_in_src(&config.root, start.folder);
                    let from_root = module_name(&module, &config.root)
                        .filter(|name| !start.is_evident && *name != start.name)
                        .map(|name| format!(", or \".\" if it is imported as `{name}`"));
                    format!(
                        ", such as \"{folder}\" if it is imported as `{}`{}",
                        start.name,
                        from_root.unwrap_or_default()
                    )
                });
            bail!(
                "`{path}` is outside `src`. Add the folder where its imports start to `src`{}.",
                such_as.unwrap_or_default()
            );
        }
        if starts.contains(&full) {
            bail!(
                "imports start in `{path}`, so it has no name of its own. Name what is inside it."
            );
        }
        if is_file && (!crate::files::is_python(&full) || module.ends_with("__init__")) {
            bail!("`{path}` is not a module of its own. Name a folder or another Python file.");
        }
        let mut names: Vec<String> = starts
            .iter()
            .filter_map(|start| module_name(&module, start))
            .collect();
        names.sort_by_key(|name| name.split('.').count());
        names.dedup();
        if let Some(start) = likely.filter(|start| !starts.iter().any(|it| it == start.folder)) {
            self.check_start(path, &start, &names)?;
        }
        if names.is_empty() {
            bail!("`{path}` can't be imported, because its path is not a name in Python.");
        }
        // `import http.client` in a layer is hardly about the project's `http`.
        let is_taken = |name: &String| crate::standard_library::has_stub(name);
        if let Some(name) = names.iter().find(|name| is_taken(name)) {
            let others = starts
                .iter()
                .filter(|start| module_name(&module, start).is_some_and(|name| !is_taken(&name)));
            let others = list_in_src(&config.root, others);
            let or = names.iter().find(|name| !is_taken(name)).map(|other| {
                format!(" If it is only imported as `{other}`, set `src = [{others}]`.")
            });
            bail!(
                "`{path}` can be imported as `{name}`, which is also a module in the standard library, so \
                 nobody can tell which one an import means. Rename it, or leave it out of the layers.{}",
                or.unwrap_or_default()
            );
        }
        Ok(Importable {
            path: crate::files::display_path(&config.root, &module),
            names,
        })
    }

    /// Fails if only a guess says that imports of `path` start where `src` has them by default, and not at
    /// `start`. A project that sets `src` has said it, but may have forgotten this folder.
    fn check_start(&mut self, path: &str, start: &Start, names: &[String]) -> Result<()> {
        let config = self.config;
        let Start { name, .. } = start;
        let folder = as_in_src(&config.root, start.folder);
        let Some(other) = names.first() else {
            if config.src.is_empty() {
                bail!(
                    "it is not clear where imports of `{path}` start, so `src` has to say it. Set \
                     `src = [\"{folder}\"]` if it is imported as `{name}`."
                );
            }
            bail!(
                "`{path}` can't be imported from the folders in `src`, because its path is not a name in \
                 Python. Add \"{folder}\" to `src` if it is imported as `{name}`."
            );
        };
        if !config.src.is_empty() {
            // With a name of the standard library, adding the folder would be an error.
            let is_missing = start.is_evident && !crate::standard_library::has_stub(name);
            // One folder is often the start of several layers.
            if is_missing && self.missing_starts.insert(start.folder.to_path_buf()) {
                self.note(format!(
                    "imports of `{path}` seem to start in \"{folder}\", which `src` does not have, so \
                     `import {name}` is not found. Add \"{folder}\" to `src`."
                ));
            }
            return Ok(());
        }
        let default = list_in_src(&config.root, &config.source_roots(Path::is_dir)?);
        let or = if start.is_evident {
            format!("`src = [\"{folder}\", {default}]` if it is also imported as `{other}`")
        } else {
            format!("`src = [{default}]`, the default, if it is imported as `{other}`")
        };
        bail!(
            "it is not clear where imports of `{path}` start, so `src` has to say it. Set \
             `src = [\"{folder}\"]` if it is imported as `{name}`, or {or}."
        );
    }

    /// A top-level section, such as every `[[ban]]`. [`crate::Plugin::sections`] has to name it.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_python_comes_from_the_lower_bounds() {
        let cases = [
            (">=3.12", Some((3, 12))),
            (" >= 3.10.2 , < 4", Some((3, 10))),
            ("<3.14,>=3.9,!=3.10.*", Some((3, 9))),
            (">3.11", Some((3, 11))),
            ("~=3.12", Some((3, 12))),
            ("==3.13.*", Some((3, 13))),
            (">=3", Some((3, 0))),
            (">=3.11rc1", Some((3, 11))),
            (">=3.12.0rc1", Some((3, 12))),
            ("==3.*", Some((3, 0))),
            ("<3.14", None),
            ("", None),
            ("^3.12", None),
        ];
        for (specifier, expected) in cases {
            assert_eq!(
                oldest_allowed(specifier),
                expected.map(PythonVersion::from),
                "{specifier}"
            );
        }
    }
}
