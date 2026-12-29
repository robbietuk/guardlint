use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use ruff_python_parser::{Mode, parse_parenthesized_expression_range};
use serde::Serialize;

use crate::ast::visitor::{Visitor, walk_expr, walk_stmt, walk_type_param};
use crate::ast::{
    Expr, ExprAttribute, ExprBinOp, ExprCall, ExprName, ExprStringLiteral, ExprSubscript, Operator,
    PythonVersion, Stmt, StmtFunctionDef, StmtImportFrom, TypeParam,
};
use crate::before::{Before, Commit};
use crate::config::{Config, Environment, PYTHON, PluginConfig, picked, picks};
use crate::context::{FileContext, Reporter, Types};
use crate::files::{self, PathMatcher};
use crate::finding::{Finding, Span};
use crate::ignores::{self, Ignore, Run};
use crate::imports::{ImportFinder, binding, names_that_may_be_bound, words};
use crate::operators::{self, Called};
use crate::place::Places;
use crate::replaced::reads_from_star;
use crate::rule::{Deferred, Plugin, Resolution, Rule, RuleInfo, Target, UnknownObject, Use};
use crate::semantic::{
    AttributeUse, Bindings, Brackets, FileTypeSource, OpenFile, Project, Read, Resolver,
    TargetKind, attribute_of, find_environment, first_name,
};
use crate::source::{STACK_SIZE, too_deep};
use crate::{Ranged, TextRange, TextSize};

/// Types in quotes are shorter than this many bytes, give or take a very rare one.
const LONG_STRING: usize = 2000;

const SYNTAX_ERROR: &str = "guardlint/syntax-error";
const NOT_CHECKED: &str = "guardlint/not-checked";
const INTERNAL_ERROR: &str = "guardlint/internal-error";
/// With one of these, there may be more to find in the file.
const UNREADABLE: [&str; 3] = [SYNTAX_ERROR, NOT_CHECKED, INTERNAL_ERROR];
const BAD_IGNORE: &str = "guardlint/bad-ignore";
/// What to do about a finding of a rule that takes no exceptions in comments.
const ASK: &str = "Fix the code, or ask a person to list the file in `allow-in` for the rule.";
const UNUSED_IGNORE: &str = "guardlint/unused-ignore";

/// A rule with its settings.
pub struct RuleEntry {
    /// `plugin/rule`.
    pub id: String,
    rule: Box<dyn Rule>,
    only_in: Option<PathMatcher>,
    allow_in: PathMatcher,
    can_except: bool,
    message: Option<String>,
}

impl RuleEntry {
    pub fn info(&self) -> &RuleInfo {
        self.rule.info()
    }

    /// See [`Rule::compares_versions`].
    pub fn compares_versions(&self) -> bool {
        self.rule.compares_versions()
    }

    pub(crate) fn compares_files(&self) -> bool {
        self.rule.compares_files()
    }

    fn applies_to(&self, path: &str) -> bool {
        let is_inside = self.only_in.as_ref().is_none_or(|only| only.matches(path));
        is_inside && !self.allow_in.matches(path)
    }

    fn help(&self) -> String {
        let help = self.message.as_deref().unwrap_or(&self.rule.info().help);
        if self.can_except {
            return help.to_string();
        }
        format!(
            "{}\nThis rule takes no exceptions in comments. {ASK}",
            help.trim_end()
        )
    }
}

/// One file to read.
pub(crate) struct Job {
    pub path: PathBuf,
    /// Just these rules may report on it, whatever `allow-in` says. `None` is what `allow-in` and
    /// `only-in` say.
    pub only: Option<Vec<usize>>,
    pub purpose: Purpose,
}

/// What rules that compare versions set aside in the older version of the files that changed, each with its
/// rule. The paths are those of today.
type Older = Vec<(usize, Deferred)>;

/// Why a file is read. This matters for the rules that [compare files](Rule::compares_files).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// It is checked. The rules that compare files read it also where they may not report.
    #[default]
    Check,
    /// Only the rules that compare files read it, and nothing is reported on it.
    Compare,
    /// It is checked under another name too. The rules that compare files read it only there, because
    /// it is no copy of itself.
    Again,
    /// Only the rules in [`Job::only`] read it, as with an example of a rule.
    Alone,
}

/// Rules by id, each with a note for the user if there is something to say.
type Missed = BTreeMap<String, Option<String>>;

/// What a run found.
#[derive(Debug, Default)]
pub struct Report {
    /// The files that were checked, relative to the project root.
    pub paths: Vec<String>,
    /// Whether this was a run on the whole project.
    pub(crate) is_whole: bool,
    /// Every inline exception that names a rule and gives a reason.
    pub exceptions: Vec<Exception>,
    /// Things the user should know that are not findings.
    pub notes: Vec<String>,
    /// The rules that compare files and could not read all of them, so that they may have missed something
    /// in any file. With a note about the files that no finding names, which is in `notes` too.
    pub missed: Missed,
    findings: Vec<Vec<Finding>>,
}

/// A place where someone looked at a finding and decided that the rule does not apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Exception {
    pub path: String,
    pub line: usize,
    pub rules: Vec<String>,
    pub reason: String,
    /// What it silences, by rule and [`Finding::place`]. Its own text is not part of that place.
    #[serde(skip)]
    pub(crate) silences: BTreeMap<String, BTreeMap<String, Silenced>>,
    /// The place of the code it is about, for the rules that it silences nothing of.
    #[serde(skip)]
    pub(crate) code: String,
}

/// How much is silenced in one place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Silenced {
    /// A finding that two exceptions silence counts for both, so that neither can be added unseen.
    pub matches: usize,
    /// Here it counts only for the first, so that a second finding is seen when one of them moves there.
    pub findings: usize,
    /// Those of `findings` that are certain.
    pub certain: usize,
}

impl Report {
    /// Every finding, in order of path and position.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().flatten()
    }

    pub fn into_findings(self) -> Vec<Finding> {
        self.findings.into_iter().flatten().collect()
    }

    /// The files that every rule could check.
    pub fn readable(&self) -> impl Iterator<Item = &str> {
        self.paths_where(true)
    }

    /// The files that at least one rule could not check.
    pub fn unreadable(&self) -> impl Iterator<Item = &str> {
        self.paths_where(false)
    }

    fn paths_where(&self, readable: bool) -> impl Iterator<Item = &str> {
        self.paths
            .iter()
            .zip(&self.findings)
            .filter(move |(_, findings)| readable != findings.iter().any(could_not_check))
            .map(|(path, _)| path.as_str())
    }

    pub(crate) fn findings_of(&self, job: usize) -> impl Iterator<Item = &Finding> {
        self.findings[job].iter()
    }
}

/// Whether this says that a file could not be checked.
pub(crate) fn could_not_check(finding: &Finding) -> bool {
    UNREADABLE.contains(&finding.rule.as_str())
}

/// The rules, the project they run on, and everything resolved once at the start.
pub struct Engine {
    config: Config,
    exclude: PathMatcher,
    project: Project,
    checker: Checker,
    /// The rules that exist but were not selected.
    unselected: Vec<RuleEntry>,
    removed: Removed,
    notes: Vec<String>,
    /// What the settings or `--select` select.
    selectors: Vec<String>,
}

/// The part of the engine that every thread shares.
struct Checker {
    root: PathBuf,
    /// The rules that run.
    rules: Arc<[RuleEntry]>,
    /// Those of them that compare files.
    comparing: Vec<usize>,
    names: Names,
}

/// The rules that guardlint no longer has, by id, and what to use instead.
struct Removed(BTreeMap<String, &'static str>);

impl Removed {
    fn of(plugins: &[Box<dyn Plugin>]) -> Self {
        let rules = plugins.iter().flat_map(|plugin| {
            let removed = plugin.removed().iter();
            removed.map(|(name, instead)| (format!("{}/{name}", plugin.name()), *instead))
        });
        Self(rules.collect())
    }

    /// Fails if `id` is one of them. `place` is where the settings name it.
    fn refuse(&self, id: &str, place: &str) -> Result<()> {
        if let Some(instead) = self.0.get(id) {
            bail!(
                "{place} names `{id}`, a rule that was removed from guardlint. Take it out. {instead}"
            );
        }
        Ok(())
    }
}

/// Each distinct target name, and the rules that want to hear about it.
#[derive(Default)]
struct Names {
    all: Vec<String>,
    /// By name: the rule, and the index of the target within the rule.
    wanted_by: Vec<Vec<(usize, usize)>>,
    /// Names by their last part, for targets compared by definition.
    symbols: HashMap<String, Vec<usize>>,
    /// Whether each one is in a class, going by its name: `sqlite3.Connection.commit` is, and
    /// `json.dumps` is not.
    in_classes: Vec<bool>,
    /// Every target compared by definition.
    all_symbols: Vec<usize>,
    /// Whether any of them may be a method that Python calls for an operator.
    has_operators: bool,
    modules: Vec<usize>,
    /// Modules inside a package by their last part, since `os.path` needs no import of its own.
    submodules: HashMap<String, Vec<usize>>,
    /// Names in packages that are not installed.
    by_import: BTreeMap<String, usize>,
    /// The classes that rules compare types with.
    classes: BTreeMap<String, usize>,
}

impl Names {
    /// Every name that `rules` ask for, or that one of them does. What kind each one is comes later.
    fn wanted(rules: &[RuleEntry], only: Option<usize>) -> Self {
        let mut names = Self::default();
        let rules = rules.iter().enumerate();
        for (rule, entry) in rules.filter(|(rule, _)| only.is_none_or(|only| only == *rule)) {
            for (index, target) in entry.rule.targets().iter().enumerate() {
                let id = names.add(&target.name);
                names.wanted_by[id].push((rule, index));
            }
            for class in entry.rule.classes() {
                let id = names.add(class);
                names.classes.insert(class.clone(), id);
            }
        }
        names
    }

    fn add(&mut self, wanted: &str) -> usize {
        if let Some(id) = self.all.iter().position(|name| name == wanted) {
            return id;
        }
        self.all.push(wanted.to_string());
        self.wanted_by.push(Vec::new());
        self.all.len() - 1
    }

    fn group_by_kind(&mut self, kinds: &[TargetKind]) {
        for (id, kind) in kinds.iter().enumerate() {
            let name = &self.all[id];
            self.in_classes
                .push(matches!(kind, TargetKind::Symbol { in_class: true, .. }));
            let last = name.rsplit('.').next().unwrap_or(name).to_string();
            match kind {
                // No rule wants to hear about its uses. It is only compared with types.
                TargetKind::Symbol { .. } | TargetKind::Module if self.wanted_by[id].is_empty() => {
                }
                TargetKind::Symbol { .. } => {
                    self.has_operators |= last.starts_with("__") && last.ends_with("__");
                    self.symbols.entry(last).or_default().push(id);
                    self.all_symbols.push(id);
                }
                TargetKind::Module => {
                    self.modules.push(id);
                    self.submodules.entry(last).or_default().push(id);
                }
                TargetKind::ImportName => {
                    self.by_import.insert(name.clone(), id);
                }
            }
        }
    }
}

/// Why the rules in Python do not run when the settings or `--select` leave them out.
const NOT_SELECTED: &str = "none of them is selected";

/// What to do about a package that was not found. `own` has the folders of the project's packages.
fn advice(own: &BTreeMap<&str, String>, package: &str) -> String {
    let own = own.get(package).map(|folder| {
        format!(
            " The project has a `{package}` of its own. If the rules are about that one, add \
             \"{folder}\" to `src` instead."
        )
    });
    format!(
        "Set `python` in the configuration to the project's environment.{}",
        own.unwrap_or_default()
    )
}

impl Engine {
    /// `select` replaces the selection in the configuration, as `--select` does.
    pub fn new(mut config: Config, plugins: &[Box<dyn Plugin>], select: &[String]) -> Result<Self> {
        let left_out = config
            .no_python_plugins
            .as_ref()
            .filter(|_| config.sections.contains_key("python-plugins"))
            .map(|why| format!("the project's rules in Python did not run, because {why}"));
        if !config.wants_python_plugins(select) {
            config.no_python_plugins = Some(NOT_SELECTED.to_string());
        }
        let (environment, packages) = find_environment(&config)?;
        let removed = Removed::of(plugins);
        let (entries, plugin_notes) = build_rules(&config, &environment, plugins, &removed)?;
        let selectors = if select.is_empty() {
            let own = config.select.iter().flatten();
            own.chain(&config.extend_select).cloned().collect()
        } else {
            select.to_vec()
        };
        let (rules, mut unselected) = choose(&config, select, entries, &removed)?;
        let (rules, too_new) = split_by_python(rules, config.target_version);
        let (rules, settled) = split_off_settled(rules, config.target_version);
        let python_note = note_too_new(&too_new, config.target_version)
            .or_else(|| note_unclear(&rules, config.unclear_python.as_deref()));
        let settled_note = note_settled(&settled, config.target_version);
        unselected.extend(too_new);
        unselected.extend(settled);

        let mut names = Names::wanted(&rules, None);
        let borrowed: Vec<&str> = names.all.iter().map(String::as_str).collect();
        let conda = packages.conda_prefix().map(Path::to_path_buf);
        let project = Project::open(&config, packages, &borrowed, None)?;
        names.group_by_kind(&project.kinds);
        if !names.classes.is_empty() {
            let resolver = project.resolver()?;
            for (name, &id) in &names.classes {
                if project.kinds[id] != TargetKind::ImportName && !resolver.is_class(id) {
                    bail!(
                        "`{name}` is not a class that guardlint can recognize, so a rule would never find it."
                    );
                }
            }
        }

        let missing: BTreeSet<&str> = names
            .by_import
            .keys()
            .filter(|name| {
                let explained = [&project.hidden, &project.only_folders, &project.on_demand];
                !explained.iter().any(|names| names.contains(name))
            })
            .filter_map(|name| name.split('.').next())
            .collect();
        let mut place = environment.prefix.as_ref().map_or_else(
            || "no virtual environment was found".to_string(),
            |prefix| format!("looked in {}", prefix.display()),
        );
        if let Some(conda) = conda {
            place = format!(
                "{place} and in the active conda environment {}",
                conda.display()
            );
        }
        let hidden = project.hidden.iter().map(|name| {
            let module = name.split('.').next().unwrap_or(name);
            format!(
                "the project has its own module `{module}`, which hides the one in the standard \
                 library, so rules about `{name}` only match by import name, and its spelling is not \
                 fully checked"
            )
        });
        let on_demand = project.on_demand.iter().map(|name| {
            format!(
                "`{name}` is not defined in its module, which has a `__getattr__` that may import it, so \
                 rules about it only match by import name and miss methods. If the project defines it, \
                 name the place where it does as well, to find it there too"
            )
        });
        let mut only_folders: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for name in &project.only_folders {
            let package = name.split('.').next().unwrap_or(name);
            let names = only_folders.entry(package).or_default();
            names.push(format!("`{name}`"));
        }
        let not_found = missing.iter().chain(only_folders.keys()).copied().collect();
        let mut own = files::folders_of_packages(&config.root, &not_found);
        // To add a folder to `src` that is in it already would change nothing.
        let sources = config.source_roots(Path::is_dir)?;
        own.retain(|_, folder| {
            !sources.contains(&files::absolute(&config.root, Path::new(folder)))
        });
        let only_folders = only_folders.into_iter().map(|(package, names)| {
            format!(
                "there is a folder `{package}`, but nothing in it is called {} ({place}), so rules \
                 about that only match by import name and miss methods. Check the spelling. {}",
                names.join(" or "),
                advice(&own, package)
            )
        });
        let unseen: Vec<String> = names
            .all_symbols
            .iter()
            .filter(|&&id| names.in_classes[id])
            .filter_map(|&id| {
                let name = &names.all[id];
                if let Some(class) = name.strip_suffix(".__eq__") {
                    let other = format!("{class}.__ne__");
                    // Without a `__ne__` of its own, a class has that of `object`, which asks `__eq__`.
                    return (!names.all.contains(&other)).then(|| {
                        format!(
                            "a ban on `{name}` finds `x == 1`, but not `x != 1`, which counts as `__ne__`. Ban \
                             `{other}` too if `{class}` or a parent defines it. If not, that name means \
                             `object.__ne__`, which almost every class shares"
                        )
                    });
                }
                let example = operators::unseen(last_part(name))?;
                Some(format!(
                    "guardlint only finds `{name}` where its name is written, and not where Python calls it \
                     by itself, as for `{example}`"
                ))
            })
            .collect();
        let notes = missing
            .into_iter()
            .map(|package| {
                format!(
                    "the package `{package}` is not installed ({place}), so rules about it \
                     only match by import name and miss methods. {}",
                    advice(&own, package)
                )
            })
            .chain(only_folders)
            .chain(on_demand)
            .chain(hidden)
            .chain(python_note)
            .chain(settled_note)
            .chain(left_out)
            .chain(unseen)
            .chain(plugin_notes)
            .collect();
        Ok(Self {
            checker: Checker::new(config.root.clone(), rules.into(), names),
            exclude: PathMatcher::new(&config.exclude).context("in `exclude`")?,
            config,
            project,
            unselected,
            removed,
            notes,
            selectors,
        })
    }

    /// The project's root folder.
    pub fn root(&self) -> &std::path::Path {
        &self.config.root
    }

    /// The rules that run.
    pub fn rules(&self) -> &[RuleEntry] {
        &self.checker.rules
    }

    /// Whether a rule was selected by its name or its plugin's, and not only through `all`.
    pub fn is_named(&self, id: &str) -> bool {
        let mut selectors = self.selectors.iter();
        selectors.any(|selector| selector != "all" && picks(selector, id))
    }

    pub fn unselected_rules(&self) -> &[RuleEntry] {
        &self.unselected
    }

    /// What to use instead of a rule that guardlint no longer has.
    pub(crate) fn instead_of_removed(&self, id: &str) -> Option<&'static str> {
        self.removed.0.get(id).copied()
    }

    /// Whether the project has rules in Python that were not loaded, so that nothing here lists them.
    pub fn leaves_out_python(&self) -> bool {
        self.config.is_left_out(PYTHON)
    }

    /// Things the user should know that are not findings.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// What the settings keep from being reported: a line for each kind.
    pub fn exceptions_in_settings(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !self.config.include.is_empty() {
            let paths: Vec<_> = self
                .config
                .include
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            found.push(format!("only checked: {}", paths.join(", ")));
        }
        if !self.config.exclude.is_empty() {
            let paths = self.config.exclude.join(", ");
            found.push(format!("not checked: {paths}"));
        }
        // Not one that the settings turn off and `--select` turned on.
        let mut off: Vec<&str> = self
            .unselected
            .iter()
            .filter(|rule| self.config.turns_off(&rule.id, rule.info().default))
            .map(|rule| rule.id.as_str())
            .collect();
        if self.leaves_out_python() && picked(&self.config.ignore, PYTHON) {
            off.push(PYTHON);
        }
        if !off.is_empty() {
            found.push(format!("not running: {}", off.join(", ")));
        }
        for rule in self.checker.rules.iter() {
            let Some(options) = self.config.rules.get(&rule.id) else {
                continue;
            };
            if !options.only_in.is_empty() {
                let paths = options.only_in.join(", ");
                found.push(format!("{} is only running in: {paths}", rule.id));
            }
            if !options.allow_in.is_empty() {
                let paths = options.allow_in.join(", ");
                found.push(format!("{} is not running in: {paths}", rule.id));
            }
        }
        found
    }

    /// Checks `paths`, or the project when there are none. Rules that compare find nothing.
    pub fn check(&self, paths: &[PathBuf]) -> Result<Report> {
        self.check_after(paths, None)
    }

    /// The same, and rules that compare do so with the code at `commit`. What the others found there is
    /// not taken out: see [`crate::Compared::since`].
    pub fn check_after(&self, paths: &[PathBuf], commit: Option<&Commit>) -> Result<Report> {
        // Without this, one line of settings would make every check pass.
        if self.checker.rules.is_empty() {
            let why = self.config.no_python_plugins.as_deref();
            if self.config.is_left_out(PYTHON) && why != Some(NOT_SELECTED) {
                bail!(
                    "nothing was checked, because the project's rules in Python were left out and no \
                     other rule is running."
                );
            }
            bail!(
                "no rule is running, so nothing would be found. Look at `select` and `ignore` in \
                 the configuration, and at `guardlint rules`."
            );
        }
        let default = self.include();
        let is_whole = paths.is_empty();
        let root = &self.config.root;
        let shows_all = is_whole
            || paths
                .iter()
                .any(|path| files::absolute(root, path) == *root);
        let paths = if is_whole { &default } else { paths };
        let found = files::find(root, paths, &self.config.include, &self.exclude)?;
        let mut jobs: Vec<Job> = found
            .files
            .into_iter()
            .map(|path| Job {
                path,
                only: None,
                purpose: Purpose::Check,
            })
            .collect();
        // A run that looked at nothing must not pass. Files are different: pre-commit names
        // the ones that changed, and all of them may be excluded.
        if jobs.is_empty()
            && paths
                .iter()
                .any(|path| files::absolute(root, path).is_dir())
        {
            bail!(
                "there are no Python files to check. Look at `include` and `exclude` in the \
                 configuration, and at .gitignore."
            );
        }
        let older = commit
            .filter(|_| self.checker.rules.iter().any(RuleEntry::compares_versions))
            .map(|commit| {
                self.read_before(commit, &jobs)
                    .with_context(|| format!("while reading the code at `{}`", commit.name))
            })
            .transpose()?;
        let mut other_notes = Vec::new();
        if !jobs.is_empty() && !self.checker.comparing.is_empty() {
            let mut known = self.mark_other_names(&mut jobs);
            if !is_whole {
                let others = self.files_of_project()?;
                other_notes = others.notes;
                let others = others.files.into_iter();
                jobs.extend(
                    others
                        .filter(|path| known.insert(real(path)))
                        .map(|path| Job::to_compare(path, None)),
                );
                // The rules get everything in the same order as in a run on the project.
                jobs.sort_by(|one, other| one.path.cmp(&other.path));
            }
        }
        let mut report = self.run(&jobs, older.as_ref())?;
        report.is_whole = is_whole;
        other_notes.retain(|note| !found.notes.contains(note));
        report.notes.extend(found.notes);
        report.notes.extend(other_notes);
        // Only a run on the whole project can tell that a pattern matches nothing in it.
        if shows_all {
            report.notes.extend(self.unused_patterns(&report.paths)?);
        }
        Ok(report)
    }

    /// Where a run on the whole project looks.
    fn include(&self) -> Vec<PathBuf> {
        if self.config.include.is_empty() {
            vec![PathBuf::from(".")]
        } else {
            self.config.include.clone()
        }
    }

    /// Finds the files that are named more than once, through links, and leaves one name of each to the rules
    /// that compare files. Gives where they really are.
    fn mark_other_names(&self, jobs: &mut [Job]) -> HashSet<PathBuf> {
        let root = real(&self.config.root);
        let is_link = |path: &Path, real: &Path| {
            let inside = path.strip_prefix(&self.config.root);
            inside.is_ok_and(|inside| root.join(inside) != real)
        };
        // Its own name is the one that a run on the project has.
        let mut names: Vec<(bool, PathBuf, usize)> = jobs
            .iter()
            .enumerate()
            .map(|(index, job)| {
                let real = real(&job.path);
                (is_link(&job.path, &real), real, index)
            })
            .collect();
        names.sort();
        let mut known = HashSet::new();
        for (_, real, index) in names {
            if !known.insert(real) {
                jobs[index].purpose = Purpose::Again;
            }
        }
        known
    }

    /// What a run on the whole project looks at, for the rules that compare files. What `include` names and
    /// is not there is one of the files, which then can't be read: that should not stop a run on others.
    fn files_of_project(&self) -> Result<files::Found> {
        let config = &self.config;
        let root = &config.root;
        let (there, gone): (Vec<_>, Vec<_>) = self
            .include()
            .into_iter()
            .partition(|path| files::absolute(root, path).exists());
        let mut found = files::find(root, &there, &config.include, &self.exclude)?;
        let gone = gone.iter().map(|path| files::absolute(root, path));
        found.files.extend(gone);
        Ok(found)
    }

    /// Whether the configuration excludes a file, given relative to the project root.
    pub(crate) fn excludes(&self, path: &str) -> bool {
        self.exclude.matches(path)
    }

    /// Says which patterns match nothing in the project, now that its files were looked at.
    fn unused_patterns(&self, checked: &[String]) -> Result<Vec<String>> {
        let root = &self.config.root;
        let mut notes = Vec::new();
        for rule in self.checker.rules.iter() {
            let Some(only_in) = &rule.only_in else {
                continue;
            };
            let layers = &self.config.layer;
            let setting = if layers.iter().any(|it| it.rule_id() == rule.id) {
                "`paths` of the layer"
            } else {
                "`only-in`"
            };
            // Only files that were checked count. The rule is off everywhere else, so a folder that is
            // empty or excluded must not look as if the rule had found nothing in it.
            if !checked.iter().any(|path| rule.applies_to(path)) {
                bail!(
                    "`{}` would never run: {setting} and `allow-in` leave it none of the files that \
                     are checked. Look at both, and at `include` and `exclude`.",
                    rule.id
                );
            }
            notes.extend(only_in.unmatched().map(|pattern| {
                format!(
                    "{setting} for `{}` has `{pattern}`, which matches none of the files that are \
                     checked.",
                    rule.id
                )
            }));
        }
        let mut lists = vec![("`exclude`".to_string(), &self.exclude)];
        for rule in self.checker.rules.iter() {
            lists.push((format!("`allow-in` for `{}`", rule.id), &rule.allow_in));
        }
        let mut skipped = Vec::new();
        if lists
            .iter()
            .any(|(_, list)| list.unused(root).next().is_some())
        {
            // A pattern can be about something that was not looked at, for several reasons.
            let (paths, folders) = files::with_skipped(root);
            skipped = folders;
            for folder in &skipped {
                for (_, list) in &lists {
                    // For patterns such as `**/build/*.py`.
                    list.matches(&format!("{folder}/_.py"));
                }
            }
            for path in paths {
                for (_, list) in &lists {
                    list.matches(&path);
                    // What is in it was not listed, and `folder/**` is about that.
                    list.matches(&format!("{path}/_"));
                }
            }
        }
        // Nobody looked into a folder that git ignores, so nothing is known about a pattern for that.
        let is_known = |pattern: &&str| {
            !skipped.iter().any(|folder| {
                let inside = pattern.strip_prefix(folder.as_str());
                inside.is_some_and(|rest| rest.starts_with('/'))
            })
        };
        notes.extend(lists.iter().flat_map(|(name, list)| {
            list.unused(root).filter(is_known).map(move |pattern| {
                format!(
                    "{name} has `{pattern}`, which matches nothing in the project. Check the \
                     spelling."
                )
            })
        }));
        Ok(notes)
    }

    /// Without `older`, rules that compare find nothing.
    pub(crate) fn run(&self, jobs: &[Job], older: Option<&Older>) -> Result<Report> {
        self.run_on(&self.project, &self.checker, jobs, older, false)
    }

    /// What rules that compare versions need to know about the code before a change.
    fn read_before(&self, commit: &Commit, now: &[Job]) -> Result<Older> {
        let paths: Vec<&Path> = now.iter().map(|job| job.path.as_path()).collect();
        let before = Before::read(commit, &paths)?;
        let rules = self.checker.rules.iter().enumerate();
        let rules = rules.filter(|(_, rule)| rule.compares_versions());
        let rules: Vec<usize> = rules.map(|(rule, _)| rule).collect();
        let mut shown = Vec::new();
        let mut jobs = Vec::new();
        for path in paths {
            let old = before.old_path(path, &self.config, &self.exclude);
            if let Some(old) = old.filter(|old| old != path || !before.is_same(path)) {
                shown.push(files::display_path(&self.config.root, path));
                jobs.push(Job::alone(old, rules.clone()));
            }
        }
        if jobs.is_empty() {
            return Ok(Older::new());
        }
        let (project, checker) = self.open_other(&self.config, None, Some(Arc::new(before)))?;
        let read = Self::read_all(&project, &checker, &jobs)?;
        let read = shown.iter().zip(read);
        Ok(read.flat_map(|(now, old)| set_aside(now, old)).collect())
    }

    /// What a rule sets aside in one snippet of its own, for [`Self::run`] on another one at `path`.
    pub(crate) fn read_older(&self, job: Job, path: &Path) -> Result<Older> {
        let now = files::display_path(&self.config.root, path);
        let read = Self::read_all(&self.project, &self.checker, &[job])?;
        Ok(read
            .into_iter()
            .flat_map(|old| set_aside(&now, old))
            .collect())
    }

    /// When `goes_on`, a rule that fails is a note and not an error.
    fn run_on(
        &self,
        project: &Project,
        checker: &Checker,
        jobs: &[Job],
        older: Option<&Older>,
        goes_on: bool,
    ) -> Result<Report> {
        let mut results = Self::read_all(project, checker, jobs)?;
        let (mut notes, missed) = checker.finish(&mut results, older, goes_on)?;
        notes.extend(missed.values().flatten().cloned());
        results.retain(|result| result.purpose != Purpose::Compare);
        let known: BTreeSet<&str> = checker
            .rules
            .iter()
            .chain(&self.unselected)
            .map(|entry| entry.id.as_str())
            .collect();
        let paths = results.iter().map(|result| result.path.clone()).collect();
        let mut exceptions = Vec::new();
        let findings = results
            .into_iter()
            .map(|result| {
                let (findings, excepted) =
                    checker.settle(result, &known, &self.removed, &self.config);
                exceptions.extend(excepted);
                findings
            })
            .collect();
        Ok(Report {
            paths,
            is_whole: false,
            exceptions,
            notes,
            missed,
            findings,
        })
    }

    /// Runs the per-file part of every rule, on all cores.
    fn read_all(project: &Project, checker: &Checker, jobs: &[Job]) -> Result<Vec<FileResult>> {
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(jobs.len());
        let next = AtomicUsize::new(0);
        let done: Mutex<Vec<(usize, FileResult)>> = Mutex::new(Vec::with_capacity(jobs.len()));
        std::thread::scope(|scope| -> Result<()> {
            let mut threads = Vec::new();
            for _ in 0..workers {
                let project = project.share();
                let (next, done) = (&next, &done);
                let work = move || -> Result<()> {
                    let resolver = project.resolver()?;
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(job) = jobs.get(index) else { break };
                        mine.push((index, checker.read_one(&resolver, job)));
                    }
                    done.lock().expect("no thread panics here").extend(mine);
                    Ok(())
                };
                threads.push(
                    std::thread::Builder::new()
                        .stack_size(STACK_SIZE)
                        .spawn_scoped(scope, work)?,
                );
            }
            for thread in threads {
                match thread.join() {
                    Ok(result) => result?,
                    Err(_) => bail!("a worker thread stopped unexpectedly"),
                }
            }
            Ok(())
        })?;
        let mut done = done.into_inner().expect("no thread panics here");
        done.sort_by_key(|(index, _)| *index);
        Ok(done.into_iter().map(|(_, result)| result).collect())
    }

    /// The rules that `only-in` and `allow-in` in older settings let run on a file.
    fn rules_that_ran(&self, then: &Config, path: &Path) -> Vec<usize> {
        let path = files::display_path(&then.root, path);
        // `None` for a pattern with a mistake in it, which did nothing.
        let matches = |patterns: &[String]| {
            let matcher = PathMatcher::new(patterns).ok()?;
            Some(matcher.matches(&path))
        };
        let ran = |entry: &RuleEntry| {
            then.rules.get(&entry.id).is_none_or(|options| {
                let is_inside =
                    options.only_in.is_empty() || matches(&options.only_in) != Some(false);
                is_inside && matches(&options.allow_in) != Some(true)
            })
        };
        let rules = self.checker.rules.iter().enumerate();
        rules
            .filter(|(_, entry)| ran(entry))
            .map(|(rule, _)| rule)
            .collect()
    }

    /// What `paths`, given relative to the project root, had before a change. The findings and exceptions of a
    /// renamed file are given with its new path. The settings and rules are today's. `if_failed` tells the
    /// user what it means when a rule fails on the old code.
    pub(crate) fn check_before(
        &self,
        commit: &Commit,
        paths: &BTreeSet<&str>,
        if_failed: &str,
    ) -> Result<Report> {
        let root = &self.config.root;
        let new: Vec<PathBuf> = paths
            .iter()
            .map(|path| files::absolute(root, Path::new(path)))
            .collect();
        let wanted: Vec<&Path> = new
            .iter()
            .chain(&self.config.file)
            .map(PathBuf::as_path)
            .collect();
        let mut before = Before::read(commit, &wanted)?;
        let then = before.settings(&self.config);
        // Once each, since a file can be named through a link as well.
        let mut new_paths: BTreeMap<PathBuf, Vec<&str>> = BTreeMap::new();
        for (new, shown) in new.iter().zip(paths) {
            if let Some(old) = before.old_path(new, &self.config, &self.exclude) {
                new_paths.entry(old).or_default().push(*shown);
            }
        }
        // Where a file was before it moved, the settings of that time say what ran.
        let ran = |path: &Path, has_moved: bool| {
            let then = then.as_ref().filter(|_| has_moved)?;
            Some(self.rules_that_ran(then, &before.within(&then.root, path)))
        };
        let mut jobs: Vec<Job> = new_paths
            .iter()
            .map(|(path, now)| Job {
                path: path.clone(),
                only: ran(path, !now.contains(&&*files::display_path(root, path))),
                purpose: Purpose::Check,
            })
            .collect();
        if !jobs.is_empty() && !self.checker.comparing.is_empty() {
            let now = self.files_of_project()?.files;
            let others = before.others(new_paths.keys(), now, &self.config, &self.exclude);
            jobs.extend(others.into_iter().map(|path| {
                let only = ran(&path, !path.is_file());
                Job::to_compare(path, only)
            }));
            // Those of `new_paths` stay in their order.
            jobs.sort_by(|one, other| one.path.cmp(&other.path));
        }
        let mut notes = std::mem::take(&mut before.notes);
        if jobs.is_empty() {
            return Ok(Report {
                notes,
                ..Report::default()
            });
        }
        let (project, checker) = self.open_other(&self.config, None, Some(Arc::new(before)))?;
        let report = self.run_on(&project, &checker, &jobs, None, true)?;
        let mut old = Report::default();
        let mut excepted: HashMap<String, Vec<Exception>> = HashMap::new();
        for exception in report.exceptions {
            let same_file = excepted.entry(exception.path.clone()).or_default();
            same_file.push(exception);
        }
        let files = report.paths.iter().zip(report.findings);
        for ((then, found), paths) in files.zip(new_paths.values()) {
            for path in paths {
                old.paths.push((*path).to_string());
                old.findings.push(
                    found
                        .iter()
                        .map(|finding| Finding {
                            path: (*path).to_string(),
                            ..finding.clone()
                        })
                        .collect(),
                );
                let exceptions = excepted.get(then).into_iter().flatten();
                old.exceptions.extend(exceptions.map(|exception| Exception {
                    path: (*path).to_string(),
                    ..exception.clone()
                }));
            }
        }
        notes.extend(
            report
                .notes
                .into_iter()
                .map(|why| format!("on the code at `{}`, {why}\n{if_failed}", commit.name)),
        );
        old.notes = notes;
        Ok(old)
    }

    /// The same rules, or one of them, on other code. `config` says where that is.
    fn open_other(
        &self,
        config: &Config,
        only: Option<usize>,
        before: Option<Arc<Before>>,
    ) -> Result<(Project, Checker)> {
        let mut names = Names::wanted(&self.checker.rules, only);
        let borrowed: Vec<&str> = names.all.iter().map(String::as_str).collect();
        let (_, python) = find_environment(&self.config)?;
        let project = Project::open(config, python, &borrowed, before)?;
        names.group_by_kind(&project.kinds);
        let rules = self.checker.rules.clone();
        Ok((project, Checker::new(config.root.clone(), rules, names)))
    }

    /// Runs one rule on a project that has only these files, in `root`. Its imports can't lead to the real
    /// project, which may have a package with the same name.
    pub(crate) fn run_alone(
        &self,
        rule: usize,
        root: &Path,
        mut paths: Vec<PathBuf>,
    ) -> Result<Report> {
        paths.sort();
        let config = Config {
            root: root.to_path_buf(),
            src: Vec::new(),
            ..self.config.clone()
        };
        let (project, checker) = self.open_other(&config, Some(rule), None)?;
        let jobs: Vec<Job> = paths
            .into_iter()
            .map(|path| Job::alone(path, vec![rule]))
            .collect();
        self.run_on(&project, &checker, &jobs, None, false)
    }
}

/// Where a file is, wherever links to it are.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

impl Job {
    pub(crate) fn alone(path: PathBuf, rules: Vec<usize>) -> Self {
        Self {
            path,
            only: Some(rules),
            purpose: Purpose::Alone,
        }
    }

    fn to_compare(path: PathBuf, only: Option<Vec<usize>>) -> Self {
        Self {
            path,
            only,
            purpose: Purpose::Compare,
        }
    }
}

impl Checker {
    fn new(root: PathBuf, rules: Arc<[RuleEntry]>, names: Names) -> Self {
        let comparing = rules.iter().enumerate();
        let comparing = comparing.filter(|(_, entry)| entry.compares_files());
        Self {
            root,
            comparing: comparing.map(|(rule, _)| rule).collect(),
            rules,
            names,
        }
    }

    fn read_one(&self, resolver: &Resolver, job: &Job) -> FileResult {
        let path = files::display_path(&self.root, &job.path);
        let mut result = FileResult {
            purpose: job.purpose,
            ..FileResult::default()
        };
        // A rule can ask for these, so they are the same whichever files are checked.
        let may_report: Vec<usize> = (0..self.rules.len())
            .filter(|rule| match &job.only {
                Some(only) => only.contains(rule),
                None => self.rules[*rule].applies_to(&path),
            })
            .collect();
        result.path = path;
        let compares = |rule: &usize| self.comparing.contains(rule);
        let mut active = may_report.clone();
        match job.purpose {
            Purpose::Check => {
                let comparing = self.comparing.iter().copied();
                result.dropped = comparing.filter(|rule| !active.contains(rule)).collect();
            }
            Purpose::Compare => {
                active.clear();
                result.dropped.clone_from(&self.comparing);
            }
            Purpose::Again => active.retain(|rule| !compares(rule)),
            Purpose::Alone => {}
        }
        result.active = active;
        // A bug in the engine or in a rule must not hide what other files would have shown.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            self.read_open_file(resolver, job, &may_report, &mut result)
        }));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(error)) => result.problem(
                SYNTAX_ERROR,
                1,
                format!("could not read: {error:#}"),
                if job.path.to_str().is_none() {
                    "Rename the file or folder whose name is not valid Unicode, or ask a person to list it in \
                     `exclude`, with `*` for what can't be read in the name, as in `caf*.py`."
                } else if job.path.extension().is_some_and(|kind| kind == "ipynb") {
                    "If Jupyter can't open the notebook either, repair it. If it is in an old format, save it \
                     again in Jupyter. Otherwise ask a person to list it in `exclude`."
                } else {
                    "Save the file as UTF-8 without declaring another encoding, and make it readable, or ask a person to \
                     list it in `exclude`."
                },
            ),
            Err(_) => result.problem(
                INTERNAL_ERROR,
                1,
                "guardlint crashed on this file, so it was not fully checked".to_string(),
                "This is not caused by the code. Tell a person, and don't rewrite the code to avoid it.",
            ),
        }
        result
    }

    fn read_open_file(
        &self,
        resolver: &Resolver,
        job: &Job,
        may_report: &[usize],
        result: &mut FileResult,
    ) -> Result<()> {
        let open = resolver.open(&job.path)?;
        let source = open.source.as_str();
        let parsed = &open.module;
        let active_ids = may_report.iter().map(|&rule| self.rules[rule].id.as_str());
        let may_be = |expr: &Expr, class: &str| self.may_be(resolver, &open, expr, class);
        let catches = |caught: Option<&Expr>, named: &str, docstring: &ExprStringLiteral| {
            resolver.catches(&open, caught, named, docstring)
        };
        let file = FileContext::new(
            &self.root,
            &result.path,
            source,
            parsed.syntax(),
            open.tokens(),
            open.lines.clone(),
            Types {
                of_file: &open,
                may_be: &may_be,
                catches: &catches,
            },
            active_ids.collect(),
        );
        if let Some(error) = parsed.errors().first() {
            let line = file.span(error.range()).line;
            let message = format!(
                "could not be parsed, so it was not checked: {}",
                error.error
            );
            result.problem(
                SYNTAX_ERROR,
                line,
                message,
                "Correct the syntax. If the file is not meant to be Python that runs, such as a \
                 template, ask a person to list it in `exclude`.",
            );
            return Ok(());
        }

        let mut reporters: Vec<Reporter> = Vec::new();
        reporters.resize_with(self.rules.len(), Reporter::default);
        let mut active = vec![false; self.rules.len()];
        let readers: Vec<usize> = [&result.active[..], &result.dropped].concat();
        for &rule in &readers {
            active[rule] = true;
        }
        let stmt_rules = self.active_where(&readers, |rule| rule.wants_stmts());
        let expr_rules = self.active_where(&readers, |rule| rule.wants_exprs());
        let wants_types = !self
            .active_where(&readers, |rule| rule.wants_types())
            .is_empty();
        let mut walk = Walk {
            checker: self,
            resolver,
            open: &open,
            file: &file,
            stmt_rules: &stmt_rules,
            expr_rules: &expr_rules,
            active: &active,
            reporters: &mut reporters,
            aliases: Rc::default(),
            stars: Vec::new(),
            starred: HashSet::new(),
            imports: Rc::default(),
            reads_from_star: RefCell::default(),
            bound: OnceCell::new(),
            call: None,
            needs: None,
            in_setter: None,
            in_type: false,
            wants_types,
            in_string: false,
            unread: None,
        };
        walk.read_imports();
        walk.visit_body(&file.module().body);

        for &rule in &readers {
            self.rules[rule].rule.on_file(&file, &mut reporters[rule]);
        }
        let mut found = Vec::new();
        for (rule, reporter) in reporters.into_iter().enumerate() {
            if !result.dropped.contains(&rule) {
                for reported in reporter.findings {
                    found.push((rule, file.span(reported.range), reported));
                }
            }
            for (range, payload) in reporter.deferred {
                result.deferred.push((rule, file.span(range), payload));
            }
        }
        if job.purpose == Purpose::Compare {
            return Ok(());
        }
        result.ignores = ignores::find(source, file.tokens(), |range| file.span(range));
        if !result.ignores.is_empty() {
            result.runs = ignores::runs(source, file.tokens(), |range| file.span(range));
            result.statement_ends =
                ignores::statement_ends(file.tokens(), |range| file.span(range));
        }
        if !found.is_empty() || !result.deferred.is_empty() || !result.ignores.is_empty() {
            let mut places = Places::of(&file);
            for (rule, span, reported) in found {
                let place = if span.is_whole_file() {
                    WHOLE_FILE.to_string()
                } else {
                    places.describe(&span)
                };
                result.found.push(Found {
                    rule,
                    span,
                    message: reported.message,
                    certain: reported.certain,
                    place,
                });
            }
            result.places = Some(places);
        }
        Ok(())
    }

    /// See [`FileContext::may_be`].
    fn may_be<'db>(
        &self,
        resolver: &Resolver<'db>,
        open: &OpenFile<'db>,
        expr: &Expr,
        class: &str,
    ) -> bool {
        let class = self.names.classes.get(class);
        class.is_some_and(|&class| resolver.may_be(open, expr, class))
    }

    fn active_where(&self, active: &[usize], wanted: impl Fn(&dyn Rule) -> bool) -> Vec<usize> {
        active
            .iter()
            .copied()
            .filter(|&rule| wanted(&*self.rules[rule].rule))
            .collect()
    }

    /// Gives each rule the chance to decide on what it set aside. Returns what the user should know, and
    /// [`Report::missed`].
    fn finish(
        &self,
        results: &mut [FileResult],
        older: Option<&Older>,
        goes_on: bool,
    ) -> Result<(Vec<String>, Missed)> {
        let mut notes = Vec::new();
        // The files that each rule that compares files knows nothing about.
        let mut unread: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for &rule in &self.comparing {
            let files = results.iter().enumerate();
            let files = files.filter(|(_, result)| result.problems.iter().any(could_not_check));
            unread.insert(rule, files.map(|(file, _)| file).collect());
        }
        let mut waiting: BTreeMap<usize, (Vec<usize>, Vec<Deferred>)> = BTreeMap::new();
        for (index, result) in results.iter_mut().enumerate() {
            for (rule, span, payload) in std::mem::take(&mut result.deferred) {
                let (files, items) = waiting.entry(rule).or_default();
                files.push(index);
                items.push(Deferred {
                    path: result.path.clone(),
                    span,
                    payload,
                });
            }
        }
        for (rule, (files, items)) in waiting {
            let entry = &self.rules[rule];
            let found = if !entry.compares_versions() {
                entry.rule.finish(&items)
            } else if let Some(older) = older {
                let before = older.iter().filter(|(of, _)| *of == rule);
                let before: Vec<Deferred> = before.map(|(_, item)| item.clone()).collect();
                entry.rule.compare(&before, &items)
            } else {
                continue;
            };
            let found = found.with_context(|| format!("the rule `{}` failed", entry.id));
            let found = match found {
                Err(error) if goes_on => {
                    notes.push(format!("{error:#}"));
                    // Otherwise, every exception for it would look unused.
                    for result in results.iter_mut() {
                        result.active.retain(|&active| active != rule);
                    }
                    continue;
                }
                found => found?,
            };
            for decision in found {
                let item = items
                    .get(decision.item)
                    .with_context(|| format!("the rule `{}` reported an unknown item", entry.id))?;
                let span = decision.span.unwrap_or(item.span);
                let result = &mut results[files[decision.item]];
                if decision.not_checked {
                    if let Some(unread) = unread.get_mut(&rule) {
                        unread.insert(files[decision.item]);
                    }
                    if result.dropped.contains(&rule) {
                        continue;
                    }
                    // Its exceptions may be needed, and nothing can tell.
                    result.active.retain(|&active| active != rule);
                    let message = format!(
                        "`{}` could not check this file: {}",
                        entry.id, decision.message
                    );
                    result.problem(
                        NOT_CHECKED,
                        span.line,
                        message,
                        "Set `python` to one that can read the file, or ask a person to list the file in `allow-in` \
                         for the rule.",
                    );
                    continue;
                }
                if result.dropped.contains(&rule) {
                    continue;
                }
                // A Python rule that names line 1 may mean that line or the whole file, so the
                // line is recorded in both cases.
                let places = result.places.as_mut();
                let place = places.map_or_else(String::new, |places| places.describe(&span));
                result.found.push(Found {
                    rule,
                    span,
                    message: decision.message,
                    certain: decision.certain,
                    place,
                });
            }
        }
        let mut missed = Missed::new();
        for (rule, files) in unread.into_iter().filter(|(_, files)| !files.is_empty()) {
            // The other half of what an exception is about may be in there.
            for result in results.iter_mut() {
                result.active.retain(|&active| active != rule);
            }
            let is_reported = |result: &FileResult| {
                result.purpose != Purpose::Compare && result.problems.iter().any(could_not_check)
            };
            let files = files.into_iter().map(|file| &results[file]);
            let files: Vec<String> = files
                .filter(|result| !is_reported(result))
                .map(|result| format!("`{}`", result.path))
                .collect();
            let id = &self.rules[rule].id;
            let note = (!files.is_empty()).then(|| {
                let files = files.join(", ");
                format!(
                    "`{id}` compares files and could not read {files}, so it may have missed something"
                )
            });
            missed.insert(id.clone(), note);
        }
        Ok((notes, missed))
    }

    /// Applies inline exceptions and turns what is left into findings. Also gives the exceptions to review.
    fn settle(
        &self,
        mut result: FileResult,
        known: &BTreeSet<&str>,
        removed: &Removed,
        config: &Config,
    ) -> (Vec<Finding>, Vec<Exception>) {
        // By rule, the places of what each exception silences.
        let mut used: Vec<BTreeMap<&str, BTreeMap<String, Silenced>>> =
            vec![BTreeMap::new(); result.ignores.len()];
        let mut exceptions = Vec::new();
        let mut findings = result.problems;
        let lines: Vec<_> = result
            .found
            .iter()
            .map(|found| ignores::places(&found.span, &result.runs))
            .collect();
        let covers = |ignore: &Ignore, found: &Found, lines: &[usize]| {
            let entry = &self.rules[found.rule];
            entry.can_except && ignore.covers(&entry.id, &found.span, lines)
        };
        // The findings whose exceptions are about a statement in them.
        let is_about_inner = |ignore: &Ignore, outer: &Found| {
            let mut all = result.found.iter().zip(&lines);
            outer.span.line != outer.span.end_line
                && all.any(|(inner, lines)| {
                    inner.rule == outer.rule
                        && ignore.is_only_about(&inner.span, &outer.span, &result.statement_ends)
                        && covers(ignore, inner, lines)
                })
        };
        // The exceptions that are about a rule's finding in their own comment, and so not about others.
        let is_about_comment: Vec<BTreeSet<usize>> = result
            .ignores
            .iter()
            .map(|ignore| {
                let own = result.found.iter();
                own.filter(|found| ignore.is_about(&found.span))
                    .map(|found| found.rule)
                    .collect()
            })
            .collect();
        for (found, lines) in result.found.iter().zip(&lines) {
            let entry = &self.rules[found.rule];
            let mut ignored = false;
            let mut is_counted = false;
            for (index, ignore) in result.ignores.iter().enumerate() {
                if covers(ignore, found, lines)
                    && !is_about_inner(ignore, found)
                    && (!is_about_comment[index].contains(&found.rule)
                        || ignore.is_in_comment(&found.span))
                {
                    let places = used[index].entry(entry.id.as_str()).or_default();
                    let place = match &mut result.places {
                        Some(all) if found.place != WHOLE_FILE => {
                            all.describe_silenced(&found.span)
                        }
                        _ => found.place.clone(),
                    };
                    let silenced = places.entry(place).or_default();
                    silenced.matches += 1;
                    // One without a reason is not in the list, so what it silences would be lost.
                    if !is_counted && !ignore.reason.is_empty() {
                        silenced.findings += 1;
                        silenced.certain += usize::from(found.certain);
                        is_counted = true;
                    }
                    ignored = true;
                }
            }
            if !ignored {
                findings.push(Finding {
                    path: result.path.clone(),
                    span: found.span,
                    rule: entry.id.clone(),
                    message: found.message.clone(),
                    certain: found.certain,
                    help: entry.help(),
                    place: found.place.clone(),
                    can_except: entry.can_except,
                });
            }
        }
        let active: BTreeMap<&str, &RuleEntry> = result
            .active
            .iter()
            .map(|&rule| (self.rules[rule].id.as_str(), &self.rules[rule]))
            .collect();
        // An exception that has no effect is a finding, and not one to review.
        let refused = |rule: &String| {
            let options = config.rules.get(rule);
            options.is_some_and(|options| options.inline_exceptions == Some(false))
        };
        for (ignore, used) in result.ignores.iter().zip(used) {
            if !ignore.rules.is_empty()
                && !ignore.reason.is_empty()
                && !ignore.rules.iter().all(refused)
            {
                let places = result.places.as_mut();
                let code = places.map(|places| places.describe_silenced(&ignore.code()));
                let silences = used.iter();
                exceptions.push(Exception {
                    path: result.path.clone(),
                    line: ignore.line,
                    rules: ignore.rules.clone(),
                    reason: ignore.reason.clone(),
                    silences: silences
                        .map(|(rule, places)| ((*rule).to_string(), places.clone()))
                        .collect(),
                    code: code.unwrap_or_default(),
                });
            }
            let code = match &mut result.places {
                Some(places) => places.describe(&ignore.span),
                None => String::new(),
            };
            let mut report = |rule: &str, message: String, help: &str| {
                findings.push(Finding {
                    path: result.path.clone(),
                    span: ignore.span,
                    rule: rule.to_string(),
                    message,
                    certain: true,
                    help: help.to_string(),
                    place: code.clone(),
                    can_except: false,
                });
            };
            let form = "Delete this comment, run guardlint again to see what the rule finds, and fix \
                        that. Only if the rule does not apply here, write `# guardlint: ignore[plugin/rule] why it does not`. The \
                        reason needs at least four letters.";
            // Then a reason would not help either.
            let takes_none = ignore.rules.iter().all(|rule| {
                active
                    .get(rule.as_str())
                    .is_some_and(|entry| !entry.can_except)
            });
            if ignore.rules.is_empty() {
                report(BAD_IGNORE, "this exception names no rule".into(), form);
            } else if ignore.reason.is_empty() && !takes_none {
                report(BAD_IGNORE, "this exception gives no reason".into(), form);
            }
            if ignore.has_another {
                report(
                    BAD_IGNORE,
                    "only the first exception in a comment counts".into(),
                    "Write one exception with all the rules: `# guardlint: ignore[plugin/a, plugin/b] why`.",
                );
            }
            for rule in &ignore.rules {
                if let Some(instead) = removed.0.get(rule) {
                    report(
                        BAD_IGNORE,
                        format!("the rule `{rule}` was removed from guardlint"),
                        &format!(
                            "Take the rule out of the exception, or delete it if that is the only one. {instead}"
                        ),
                    );
                } else if !known.contains(rule.as_str()) && !config.is_left_out(rule) {
                    report(
                        BAD_IGNORE,
                        format!("there is no rule `{rule}`"),
                        "Correct the name, as `guardlint rules` lists it, or take it out of the exception. Delete the exception if that is the only one.",
                    );
                } else if active
                    .get(rule.as_str())
                    .is_some_and(|entry| !entry.can_except)
                {
                    report(
                        BAD_IGNORE,
                        format!("`{rule}` takes no exceptions in comments"),
                        &format!(
                            "Take the rule out of the exception, or delete it if that is the only one. {ASK}"
                        ),
                    );
                } else if active
                    .get(rule.as_str())
                    .is_some_and(|entry| !entry.compares_versions())
                    && !used.contains_key(rule.as_str())
                {
                    report(
                        UNUSED_IGNORE,
                        format!("this exception for `{rule}` no longer matches anything"),
                        "Take the rule out of the exception, or delete it if that is the only one.",
                    );
                }
            }
        }
        findings.sort();
        (findings, exceptions)
    }
}

/// What rules set aside in a file, as if it were at `path`.
fn set_aside(path: &str, result: FileResult) -> Older {
    let items = result.deferred.into_iter();
    let items = items.map(|(rule, span, payload)| {
        let path = path.to_string();
        (
            rule,
            Deferred {
                path,
                span,
                payload,
            },
        )
    });
    items.collect()
}

/// The place of a finding about the file and none of its lines.
const WHOLE_FILE: &str = "the whole file";

/// A broken rule, before exceptions are applied.
struct Found {
    rule: usize,
    span: Span,
    message: String,
    certain: bool,
    /// See [`Finding::place`].
    place: String,
}

/// What reading one file produced, before exceptions are applied.
#[derive(Default)]
struct FileResult {
    path: String,
    purpose: Purpose,
    active: Vec<usize>,
    /// The rules that compare files and may not report on this one, but read it for the others.
    dropped: Vec<usize>,
    found: Vec<Found>,
    deferred: Vec<(usize, Span, serde_json::Value)>,
    ignores: Vec<Ignore>,
    runs: Vec<Run>,
    /// Only when there are exceptions, as with `runs`.
    statement_ends: Vec<usize>,
    /// Only when a rule found or set aside something.
    places: Option<Places>,
    problems: Vec<Finding>,
}

impl FileResult {
    fn problem(&mut self, rule: &str, line: usize, message: String, help: &str) {
        self.problems.push(Finding {
            path: self.path.clone(),
            span: Span {
                line,
                column: 1,
                end_line: line,
                end_column: 1,
            },
            rule: rule.to_string(),
            message,
            certain: true,
            help: help.to_string(),
            place: String::new(),
            can_except: false,
        });
    }
}

/// What imports bring into the file under one name.
#[derive(Clone)]
struct Import {
    /// The full name of what it holds: `xml` after `import xml.etree`.
    stands_for: String,
    /// The full name of what the statement asks for: `xml.etree` in that example.
    asks_for: String,
    /// Each place in the file that imports this under the same name, in order.
    ranges: Vec<TextRange>,
}

impl Import {
    fn is_star(&self) -> bool {
        self.asks_for.ends_with('*')
    }
}

/// The single pass over one file that serves every rule.
struct Walk<'a, 'db> {
    checker: &'a Checker,
    resolver: &'a Resolver<'db>,
    open: &'a OpenFile<'db>,
    file: &'a FileContext<'a>,
    stmt_rules: &'a [usize],
    expr_rules: &'a [usize],
    active: &'a [bool],
    reporters: &'a mut [Reporter],
    /// Names imported from another module that turned out to be targets.
    aliases: Rc<HashMap<&'a str, Vec<usize>>>,
    stars: Vec<&'a StmtImportFrom>,
    /// Names that the star imports were asked for already.
    starred: HashSet<&'a str>,
    /// What each imported name stands for, for code and packages that ty can't resolve. There
    /// can be several, as in `try: import ujson as json`, `except ImportError: import json`.
    imports: Rc<HashMap<&'a str, Vec<Import>>>,
    reads_from_star: RefCell<ReadsFromStar<'a>>,
    /// The names that the file binds, once they are needed.
    bound: OnceCell<HashSet<&'a str>>,
    /// The call being visited, until its function has been looked at.
    call: Option<&'a ExprCall>,
    /// An expression that is awaited or the like, and the method that what it gives needs for that: one of
    /// [`crate::semantic::WAITED_FOR`].
    needs: Option<(TextRange, &'static str)>,
    /// The first name in the last `@size.setter`. That is a part of defining `size`, not a use of it.
    in_setter: Option<TextRange>,
    /// Whether a string here is a type in quotes, going by the syntax alone. Without `wants_types`, that is
    /// all it says: brackets without a string in them, as in `list[object]`, don't change it.
    in_type: bool,
    /// Whether a rule asks if a name is a type.
    wants_types: bool,
    /// Whether this is the code inside such a string.
    in_string: bool,
    /// Set inside a string that ty did not read, although it is a type.
    unread: Option<Unread<'a>>,
}

#[derive(Clone, Copy)]
struct Unread<'a> {
    string: &'a ExprStringLiteral,
    /// The targets reported so far. All are reported at the string, so once each is enough.
    sent: &'a RefCell<BTreeSet<usize>>,
}

impl<'a, 'db> Walk<'a, 'db> {
    /// Reads every import first, since a function may use one that comes later in the file.
    fn read_imports(&mut self) {
        let names = &self.checker.names;
        if names.all.is_empty() {
            return;
        }
        let mut finder = ImportFinder::default();
        finder.visit_body(&self.file.module().body);
        for import in finder.plain {
            for alias in &import.names {
                let full = alias.name.as_str();
                self.see_module(full, alias.range());
                let (bound, stands_for) = binding(alias);
                self.see_import(bound, alias.range(), stands_for, full);
            }
        }
        for import in finder.from {
            let absolute = if import.level == 0 {
                import.module.as_ref().map(ToString::to_string)
            } else {
                self.resolver.module_name(self.open, import)
            };
            if let Some(module) = &absolute {
                self.see_module(module, import.range());
            }
            for alias in &import.names {
                let symbol = alias.name.as_str();
                let bound = alias.asname.as_ref().map_or(symbol, |name| name.as_str());
                if let Some(module) = &absolute {
                    let full = format!("{module}.{symbol}");
                    // `from xml import etree` imports a module too. Skip it when `xml` was
                    // reported already.
                    for &id in &names.modules {
                        let banned = &names.all[id];
                        if self.imports_module(banned, &full)
                            && !self.imports_module(banned, module)
                        {
                            self.send(id, alias.range(), Resolution::Definition, None);
                        }
                    }
                    self.see_import(
                        bound,
                        alias.range(),
                        if symbol == "*" { module } else { &full },
                        &full,
                    );
                }
                if names.all_symbols.is_empty() {
                    continue;
                }
                if symbol == "*" {
                    self.stars.push(import);
                    continue;
                }
                let found = self
                    .resolver
                    .import_is(self.open, import, symbol, &names.all_symbols);
                if !found.is_empty() {
                    Rc::make_mut(&mut self.aliases)
                        .entry(bound)
                        .or_default()
                        .extend(found);
                }
            }
        }
        for import in Rc::make_mut(&mut self.imports).values_mut().flatten() {
            import.ranges.sort_unstable_by_key(Ranged::start);
        }
    }

    /// Whether anything in the file may give `name` another meaning than the builtin.
    fn may_bind(&self, name: &ExprName) -> bool {
        self.in_string
            || !self.stars.is_empty()
            || self.imports.contains_key("*")
            || self
                .bound
                .get_or_init(|| names_that_may_be_bound(self.file.module()))
                .contains(name.id.as_str())
    }

    /// Asks each star import whether it brings `name`, and what that is. The module it reads from
    /// may have imported a target under this name.
    fn see_starred(&mut self, name: &'a str) {
        let targets = &self.checker.names.all_symbols;
        if self.stars.is_empty() || targets.is_empty() || !self.starred.insert(name) {
            return;
        }
        for import in &self.stars {
            let found = self.resolver.import_is(self.open, import, name, targets);
            if !found.is_empty() {
                Rc::make_mut(&mut self.aliases)
                    .entry(name)
                    .or_default()
                    .extend(found);
            }
        }
    }

    /// Asks for every word of a string that may be a type in quotes.
    fn see_starred_in(&mut self, text: &'a str) {
        let is_code = |text: &str| {
            parse_parenthesized_expression_range(text, TextRange::up_to(TextSize::of(text))).is_ok()
        };
        if !self.stars.is_empty() && text.len() <= LONG_STRING && is_code(text) {
            for word in words(text) {
                self.see_starred(word);
            }
        }
    }

    /// Reports `importlib.import_module("subprocess")` and `__import__("subprocess")` like the
    /// import statement. A name that is not written out can't be known.
    fn see_import_call(&mut self, call: &'a ExprCall) {
        let names = &self.checker.names;
        if self.in_string || (names.modules.is_empty() && names.by_import.is_empty()) {
            return;
        }
        let text_of = |name, position| match call.arguments.find_argument_value(name, position) {
            Some(Expr::StringLiteral(text)) => Some(text.value.to_str()),
            _ => None,
        };
        let Some(module) = text_of("name", 0) else {
            return;
        };
        // `__import__("xml", {}, {}, [], 1)` is about a module beside this file.
        let level = call.arguments.find_argument_value("level", 4);
        if level.is_some_and(|level| self.file.text(level) != "0") {
            return;
        }
        let Some(function) = Dotted::read(&call.func) else {
            return;
        };
        let is_builtin = (function.root.id.as_str() == "__import__"
            && function.rest.is_empty()
            && matches!(self.bindings(&function), Bindings::Unknown))
            || self.is_imported(&function, "importlib.__import__")
            || self.is_imported(&function, "builtins.__import__");
        if is_builtin {
            // As in `from xml import etree`.
            let from = call.arguments.find_argument_value("fromlist", 3);
            let listed = match from {
                Some(Expr::List(list)) => &*list.elts,
                Some(Expr::Tuple(tuple)) => &*tuple.elts,
                _ => &[],
            };
            let listed = listed.iter().filter_map(Expr::as_string_literal_expr);
            let inside: Vec<String> = listed
                .map(|name| format!("{module}.{}", name.value.to_str()))
                .collect();
            let all: Vec<&str> = std::iter::once(module)
                .chain(inside.iter().map(String::as_str))
                .collect();
            self.see_modules(&all, call.range());
        } else if self.is_imported(&function, "importlib.import_module") {
            // Each dot after the first goes up from the package.
            let inside = module.trim_start_matches('.');
            let dots = module.len() - inside.len();
            let mut package = text_of("package", 1).unwrap_or_default();
            for _ in 1..dots {
                package = package.rsplit_once('.').map_or("", |(parent, _)| parent);
            }
            if dots == 0 {
                self.see_module(module, call.range());
            } else if !package.is_empty() {
                self.see_module(&format!("{package}.{inside}"), call.range());
            }
        }
    }

    fn see_import(&mut self, bound: &'a str, range: TextRange, stands_for: &str, asks_for: &str) {
        let all = Rc::make_mut(&mut self.imports).entry(bound).or_default();
        if let Some(same) = all
            .iter_mut()
            .find(|import| import.stands_for == stands_for && import.asks_for == asks_for)
        {
            same.ranges.push(range);
        } else {
            all.push(Import {
                stands_for: stands_for.to_string(),
                asks_for: asks_for.to_string(),
                ranges: vec![range],
            });
        }
    }

    fn see_module(&mut self, module: &str, range: TextRange) {
        self.see_modules(&[module], range);
    }

    /// Reports each target once, however many of the modules it covers.
    fn see_modules(&mut self, modules: &[&str], range: TextRange) {
        let names = &self.checker.names;
        let installed = names.modules.iter().map(|id| (id, Resolution::Definition));
        let missing = names
            .by_import
            .values()
            .map(|id| (id, Resolution::ImportName));
        for (&id, resolution) in installed.chain(missing) {
            let banned = &names.all[id];
            if modules
                .iter()
                .any(|module| self.imports_module(banned, module))
            {
                self.send(id, range, resolution, None);
            }
        }
    }

    /// Whether importing `module` here imports `banned`, also when `banned` is another name of its file.
    fn imports_module(&self, banned: &str, module: &str) -> bool {
        covers_module(banned, module) || self.resolver.is_other_name(self.open, module, banned)
    }

    fn send(
        &mut self,
        id: usize,
        range: TextRange,
        resolution: Resolution,
        call: Option<&'a ExprCall>,
    ) {
        for &(rule, index) in &self.checker.names.wanted_by[id] {
            let target: &Target = &self.checker.rules[rule].rule.targets()[index];
            if !self.active[rule] {
                continue;
            }
            let found = Use {
                target,
                range,
                resolution,
                call,
                candidates: &[],
                is_type: self.in_type,
            };
            self.checker.rules[rule]
                .rule
                .on_use(self.file, &found, &mut self.reporters[rule]);
        }
    }

    /// Sends an attribute that may be any of the targets `ids`. `found` has those in each of the types
    /// that a type variable stands for, and those that were sent already, whose rules need no more.
    /// `doubt` says why it may be something else.
    fn send_possible(
        &mut self,
        ids: &[usize],
        doubt: Resolution,
        object: &Expr,
        found: &AttributeUse,
        range: TextRange,
        call: Option<&'a ExprCall>,
    ) {
        let wanted_by = &self.checker.names.wanted_by;
        let in_types = &found.in_types;
        // A rule that bans it in every one of the types is right in any case.
        let is_certain = |rule: usize| {
            let wants = |&id: &usize| wanted_by[id].iter().any(|&(other, _)| other == rule);
            !in_types.is_empty() && in_types.iter().all(|ids| ids.iter().any(wants))
        };
        let has_sent = |rule: usize| {
            let mut sent = found.targets.iter().flat_map(|&id| &wanted_by[id]);
            sent.any(|&(other, _)| other == rule)
        };
        // A module is not an object of a class that has the method.
        let is_module = OnceCell::new();
        let mut wanted: BTreeMap<usize, Vec<&Target>> = BTreeMap::new();
        for &id in ids {
            for &(rule, index) in &wanted_by[id] {
                let target: &Target = &self.checker.rules[rule].rule.targets()[index];
                let is_sent = self.active[rule]
                    && !has_sent(rule)
                    && if is_certain(rule) {
                        in_types.iter().flatten().any(|&other| other == id)
                    } else {
                        match target.unknown {
                            UnknownObject::Ignore => false,
                            UnknownObject::Likely => {
                                self.is_likely(id, call)
                                    && !is_module.get_or_init(|| self.is_imported_module(object))
                            }
                            UnknownObject::Report => true,
                        }
                    };
                if is_sent {
                    wanted.entry(rule).or_default().push(target);
                }
            }
        }
        for (rule, candidates) in wanted {
            let resolution = if is_certain(rule) {
                Resolution::Definition
            } else {
                doubt
            };
            for target in &candidates {
                let found = Use {
                    target,
                    range,
                    resolution,
                    call,
                    candidates: &candidates,
                    is_type: self.in_type,
                };
                self.checker.rules[rule]
                    .rule
                    .on_use(self.file, &found, &mut self.reporters[rule]);
            }
        }
    }

    /// See [`UnknownObject::Likely`].
    fn is_likely(&self, id: usize, call: Option<&ExprCall>) -> bool {
        self.checker.names.in_classes[id]
            && !self.needs.is_some_and(|(range, method)| {
                call.is_some_and(|call| call.range() == range) && self.resolver.lacks(id, method)
            })
    }

    /// Whether a look at the code for any version of Python may say more about `object.method`.
    ///
    /// Not for `Name[...]`, unless the name is a variable of a function. It may well be a type, and
    /// ty can hang on types that refer to each other. Bans on `type.__getitem__` need the look.
    fn may_look_again(&self, object: &Expr, method: &str, candidates: &[usize]) -> bool {
        self.open.may_be_for_another_version(object)
            && (method != "__getitem__"
                || self.open.is_of_function(object)
                || candidates
                    .iter()
                    .any(|&id| self.resolver.is_of_form(id) || self.resolver.is_of_metaclass(id)))
    }

    /// Looks for targets that an operator calls, such as `str.__mod__` in `text % value`.
    #[inline(never)]
    fn look_up_operators(&mut self, at: &'a Expr, called: Vec<Called<'a>>) {
        // In a type, `int | None` and `list[int]` call nothing that a rule could mean.
        if self.in_type || self.in_string || self.unread.is_some() {
            return;
        }
        for Called { object, method } in called {
            let Some(candidates) = self.checker.names.symbols.get(method) else {
                continue;
            };
            // ty looks attributes up from code, so ask as if the method were named.
            let question = attribute_of(object, method);
            // `list[int]` would be a method of the class of the class. Working out its type can take long.
            let by_name = (method == "__getitem__"
                && !candidates.iter().any(|&id| self.resolver.is_of_form(id)))
            .then(|| {
                self.resolver
                    .metaclass_attribute_by_name(self.open, &question, candidates)
            })
            .flatten();
            let mut is_class = by_name.is_some() || self.open.is_class(object);
            let mut found = by_name.unwrap_or_else(|| {
                if is_class {
                    self.resolver
                        .metaclass_attribute_is(self.open, &question, candidates)
                } else {
                    AttributeUse::default()
                }
            });
            let is_in_doubt = if is_class {
                // Asking more about a class than its name says can hang too.
                found.targets.is_empty()
                    && (found.may_be_inherited || !found.in_some_types(candidates).is_empty())
                    && self.may_look_again(object, method, candidates)
            } else {
                self.may_look_again(object, method, candidates)
                    && (self.open.is_unknown(object)
                        || self.open.is_unreachable(object)
                        || self.resolver.is_partly_unknown(self.open, object))
            };
            if is_in_doubt
                && let Some((resolver, open)) =
                    self.resolver.for_any_version(self.open, object, candidates)
            {
                is_class = open.is_class(object);
                if is_class {
                    found = resolver.metaclass_attribute_is(open, &question, candidates);
                }
            }
            if is_class {
                for &id in &found.targets {
                    self.send(id, at.range(), Resolution::Definition, None);
                }
                let possible = found.in_some_types(candidates);
                let doubt = Resolution::SomeTypes;
                self.send_possible(&possible, doubt, object, &found, at.range(), None);
                continue;
            }
            self.look_up_attribute(at, &question, candidates, None, true);
        }
    }

    fn look_up(&mut self, expr: &'a Expr, call: Option<&'a ExprCall>) {
        if let Some(unread) = self.unread {
            self.look_up_unread(expr, unread);
            return;
        }
        if self.in_setter == Some(expr.range()) {
            return;
        }
        let names = &self.checker.names;
        match expr {
            Expr::Name(name) if name.ctx.is_load() => {
                self.see_starred(name.id.as_str());
                // Resolving is the slow part, so only try names that could be a target.
                let mut candidates = names
                    .symbols
                    .get(name.id.as_str())
                    .cloned()
                    .unwrap_or_default();
                if let Some(more) = self.aliases.get(name.id.as_str()) {
                    candidates.extend(more);
                    candidates.sort_unstable();
                    candidates.dedup();
                }
                if !candidates.is_empty() {
                    for id in
                        self.resolver
                            .name_is(self.open, name, &candidates, self.read(), || {
                                self.may_bind(name)
                            })
                    {
                        self.send(id, expr.range(), Resolution::Definition, call);
                    }
                }
                // `from os import *` brings in `path` without naming it.
                if let Some(modules) = names.submodules.get(name.id.as_str())
                    && self.imports.contains_key("*")
                    && !self.imports.contains_key(name.id.as_str())
                {
                    for &id in modules {
                        if self.open.name_is_module(name, &names.all[id]) {
                            self.send(id, expr.range(), Resolution::Definition, None);
                        }
                    }
                }
            }
            // Assigning to `os.environ`, or deleting it, is a use too.
            Expr::Attribute(attribute) => {
                if let Some(candidates) = names.symbols.get(attribute.attr.as_str()) {
                    self.look_up_attribute(expr, attribute, candidates, call, false);
                }
                if attribute.ctx.is_load() {
                    self.look_up_renamed(expr, attribute, call);
                }
                if let Some(candidates) = names.submodules.get(attribute.attr.as_str()) {
                    self.look_up_module(expr, attribute, candidates);
                }
            }
            _ => return,
        }
        if !names.by_import.is_empty()
            && let Some(dotted) = Dotted::read(expr)
        {
            let mut found: Vec<usize> = self
                .missing_names(&dotted)
                .filter(|(ids, import)| !ids.is_empty() && self.may_hold(&dotted, import))
                .flat_map(|(ids, _)| ids.to_vec())
                .collect();
            found.sort_unstable();
            found.dedup();
            for id in found {
                self.send(id, expr.range(), Resolution::ImportName, call);
            }
        }
    }

    fn run_rules(&mut self, expr: &Expr) {
        for &rule in self.expr_rules {
            self.checker.rules[rule]
                .rule
                .on_expr(self.file, expr, &mut self.reporters[rule]);
        }
    }

    fn is_type_alias(&self, annotation: &Expr) -> bool {
        self.names_by_text(annotation).iter().any(|name| {
            name.rsplit_once('.')
                .is_some_and(|(module, last)| is_typing(module) && last == "TypeAlias")
        })
    }

    /// Looks inside a string if it may be a type that names a target.
    #[inline(never)]
    fn look_in_string(&mut self, string: &'a ExprStringLiteral) {
        let text = string.value.to_str();
        self.see_starred_in(text);
        // Asking ty is slow, so first rule out what needs no types: most strings are text.
        if !self.may_name_target(text) {
            return;
        }
        // A quoted `*args: "*tuple[int, ...]"` is not an expression on its own.
        let text = text.trim();
        let text = text.strip_prefix('*').unwrap_or(text);
        let parse =
            || parse_parenthesized_expression_range(text, TextRange::up_to(TextSize::of(text)));
        // Parsing a long string is slow, so ty has to say that it is code first. Code that nests too
        // deeply can't be read without running out of stack.
        if (text.len() <= LONG_STRING && parse().is_err())
            || too_deep(text, Mode::ParenthesizedExpression).is_some()
        {
            return;
        }
        if self.unread.is_none()
            && let Some((inside, open)) = self.open.enter_type(string)
        {
            let may_be =
                |expr: &Expr, class: &str| self.checker.may_be(self.resolver, &open, expr, class);
            let catches = |caught: Option<&Expr>, named: &str, docstring: &ExprStringLiteral| {
                self.resolver.catches(&open, caught, named, docstring)
            };
            let file = FileContext::new(
                &self.checker.root,
                self.file.path(),
                self.file.source(),
                self.file.module(),
                self.file.tokens(),
                open.lines.clone(),
                Types {
                    of_file: &open,
                    may_be: &may_be,
                    catches: &catches,
                },
                self.file.active(),
            );
            self.inside(&open, &file, None).visit_expr(inside.expr());
        } else if self.in_type
            && let Ok(parsed) = parse()
        {
            // ty skips code that never runs, and strings such as `r"Any"` and `"A" "ny"`.
            let sent = RefCell::default();
            let unread = self.unread.unwrap_or(Unread {
                string,
                sent: &sent,
            });
            let mut walk = self.inside(self.open, self.file, Some(unread));
            walk.visit_expr(parsed.expr());
        }
    }

    /// [`Self::look_up`] without types: by scope for a name, and by imports for `typing.Any`.
    fn look_up_unread(&mut self, expr: &Expr, unread: Unread) {
        let names = &self.checker.names;
        let imported = self.names_by_text(expr);
        let dotted = Dotted::read(expr);
        let missing = dotted.iter().flat_map(|dotted| self.missing_names(dotted));
        let missing = missing.flat_map(|(ids, _)| ids.to_vec()).collect();
        let found = match expr {
            Expr::Name(name) => {
                self.resolver
                    .name_in_string_is(self.open, name, unread.string, &names.all_symbols)
            }
            Expr::Attribute(_) => {
                let mut symbols = names.all_symbols.clone();
                symbols.retain(|&id| imported.contains(&names.all[id]));
                symbols.extend(imported.iter().flat_map(|name| self.renamed(name)));
                symbols
            }
            _ => return,
        };
        let modules = self.modules_by_text(expr);
        for (ids, resolution) in [
            (found, Resolution::Definition),
            (modules, Resolution::Definition),
            (missing, Resolution::ImportName),
        ] {
            for id in ids {
                if unread.sent.borrow_mut().insert(id) {
                    self.send(id, unread.string.range(), resolution, None);
                }
            }
        }
    }

    /// Banned modules that are reached through their package, going by imports. Those that an
    /// import names were reported there.
    fn modules_by_text(&self, expr: &Expr) -> Vec<usize> {
        let names = &self.checker.names;
        let Some(dotted) = Dotted::read(expr) else {
            return Vec::new();
        };
        let modules = names.modules.iter().copied();
        modules
            .filter(|&id| {
                let banned = &names.all[id];
                let mut reached = self
                    .imported_names(&dotted)
                    .filter(|(name, _)| name == banned)
                    .peekable();
                reached.peek().is_some()
                    && reached.all(|(_, import)| !covers_module(banned, &import.asks_for))
            })
            .collect()
    }

    /// Visits an expression where a string would be a type.
    fn visit_type(&mut self, expr: &'a Expr) {
        let before = std::mem::replace(&mut self.in_type, true);
        self.visit_expr(expr);
        self.in_type = before;
    }

    /// Visits what is inside an expression, keeping track of where a string would be a type.
    fn walk_inside(&mut self, expr: &'a Expr) {
        let before = self.in_type;
        match expr {
            Expr::Subscript(subscript) => {
                if let Some(brackets) = self.brackets(subscript) {
                    self.walk_brackets(subscript, brackets);
                    return;
                }
            }
            Expr::BinOp(union) if self.wants_types && self.is_union(union) => self.in_type = true,
            Expr::Attribute(_)
            | Expr::BinOp(_)
            | Expr::List(_)
            | Expr::Starred(_)
            | Expr::Tuple(_) => {}
            _ => self.in_type = false,
        }
        if let Expr::Call(call) = expr
            && let Some(types) = self.types_in_call(call)
        {
            self.walk_typing_call(call, types);
        } else {
            walk_expr(self, expr);
        }
        self.in_type = before;
    }

    #[inline(never)]
    fn walk_typing_call(&mut self, call: &'a ExprCall, types: &TypesInCall) {
        self.visit_expr(&call.func);
        for (index, argument) in call.arguments.args.iter().enumerate() {
            self.in_type = types.positions.contains(&index);
            self.visit_expr(argument);
        }
        for keyword in &call.arguments.keywords {
            let name = keyword.arg.as_ref();
            self.in_type = name.is_some_and(|name| types.keywords.contains(&name.as_str()));
            self.visit_expr(&keyword.value);
        }
    }

    /// Which arguments of a call are types, going by imports. ty misses some, such as `cast` in a
    /// decorator.
    fn types_in_call(&self, call: &ExprCall) -> Option<&'static TypesInCall> {
        let first = match &*call.func {
            Expr::Name(name) => name,
            Expr::Attribute(attribute) => attribute.value.as_name_expr()?,
            _ => return None,
        };
        // Nearly every call stops here, before anything is copied.
        [first.id.as_str(), "*"]
            .iter()
            .filter_map(|bound| self.imports.get(bound))
            .flatten()
            .find(|import| import.stands_for.starts_with("typing"))?;
        self.names_by_text(&call.func).iter().find_map(|name| {
            let (module, function) = name.rsplit_once('.')?;
            TYPES_IN_CALLS
                .iter()
                .find(|call| is_typing(module) && call.function == function)
        })
    }

    /// Whether this is a union with a target in it, as in `object | None`. A class before or after `|`
    /// makes one.
    fn is_union(&self, union: &ExprBinOp) -> bool {
        // What ty did not read has no place of its own in the file.
        union.op == Operator::BitOr
            && self.unread.is_none()
            && [&*union.left, &*union.right].into_iter().any(|side| {
                (side.is_name_expr() || side.is_attribute_expr())
                    && self.may_name_target(self.file.text(side))
                    && self.open.is_class(side)
            })
    }

    /// What the brackets hold, or `None` when that makes no difference for what is in them.
    #[inline(never)]
    fn brackets(&mut self, subscript: &'a ExprSubscript) -> Option<Brackets> {
        // What ty did not read has no place of its own in the file, and ty knows nothing about it.
        let unread = self.unread.is_some();
        if !unread {
            let text = self.file.text(&*subscript.slice);
            self.see_starred_in(text);
            let may_matter = self.wants_types || text.contains(['"', '\'']);
            if !may_matter || !self.may_name_target(text) {
                return None;
            }
        }
        for name in self.names_by_text(&subscript.value) {
            match name.rsplit_once('.') {
                Some((module, "Literal")) if is_typing(module) => return Some(Brackets::Values),
                Some((module, "Annotated")) if is_typing(module) => {
                    return Some(Brackets::TypeThenValues);
                }
                _ => {}
            }
        }
        Some(if unread {
            Brackets::Unknown
        } else {
            self.open.brackets(&subscript.value)
        })
    }

    #[inline(never)]
    fn walk_brackets(&mut self, subscript: &'a ExprSubscript, brackets: Brackets) {
        let before = self.in_type;
        self.visit_expr(&subscript.value);
        let arguments = match &*subscript.slice {
            Expr::Tuple(tuple) => {
                self.run_rules(&subscript.slice);
                &*tuple.elts
            }
            other => std::slice::from_ref(other),
        };
        for (index, argument) in arguments.iter().enumerate() {
            self.in_type = match brackets {
                Brackets::Types => true,
                Brackets::TypeThenValues => index == 0,
                Brackets::Values => false,
                Brackets::Unknown => before,
            };
            self.visit_expr(argument);
        }
        self.in_type = before;
    }

    /// The same walk, for the code inside a string.
    fn inside<'s>(
        &'s mut self,
        open: &'s OpenFile<'db>,
        file: &'s FileContext<'s>,
        unread: Option<Unread<'s>>,
    ) -> Walk<'s, 'db> {
        Walk {
            checker: self.checker,
            resolver: self.resolver,
            open,
            file,
            stmt_rules: &[],
            expr_rules: &[],
            active: self.active,
            reporters: self.reporters,
            aliases: self.aliases.clone(),
            stars: self.stars.clone(),
            starred: HashSet::new(),
            imports: self.imports.clone(),
            reads_from_star: RefCell::default(),
            bound: OnceCell::new(),
            call: None,
            needs: None,
            in_setter: None,
            in_type: true,
            wants_types: self.wants_types,
            in_string: true,
            unread,
        }
    }

    /// Whether any word in a string could lead to a target.
    fn may_name_target(&self, text: &str) -> bool {
        let names = &self.checker.names;
        let has_star = self.imports.contains_key("*");
        // Python reads some other letters as plain ones, so only plain text can be ruled out.
        !text.is_ascii()
            || words(text).any(|word| {
                names.symbols.contains_key(word)
                    || names.submodules.contains_key(word)
                    || self.aliases.contains_key(word)
                    || (!names.by_import.is_empty() && self.imports.contains_key(word))
                    || (has_star && names.by_import.keys().any(|name| last_part(name) == word))
            })
            || self.may_name_renamed(text)
    }

    /// Whether a string has something like `socket.error`, which leads to a target with another name.
    fn may_name_renamed(&self, text: &str) -> bool {
        let is_in_name = |letter: char| matches!(letter, '_' | '.') || letter.is_alphanumeric();
        !self.checker.names.all_symbols.is_empty()
            && text.split(|letter| !is_in_name(letter)).any(|dotted| {
                let Some(dot) = dotted.find('.') else {
                    return false;
                };
                let (name, rest) = dotted.split_at(dot);
                // What follows may be an attribute of the target. No real name has many more parts.
                let ends = rest.match_indices('.').skip(1).take(20).map(|(at, _)| at);
                ends.chain([rest.len()]).any(|end| {
                    self.names_from_imports(name, &rest[..end])
                        .any(|(full_name, _)| !self.renamed(&full_name).is_empty())
                })
            })
    }

    /// Looks for targets among `candidates`, whose last part is the attribute's name.
    fn look_up_attribute(
        &mut self,
        expr: &'a Expr,
        attribute: &ExprAttribute,
        candidates: &[usize],
        call: Option<&'a ExprCall>,
        by_operator: bool,
    ) {
        let object = &attribute.value;
        let mut found = self
            .resolver
            .attribute_is(self.open, attribute, candidates, by_operator);
        for &id in &found.targets {
            self.send(id, expr.range(), Resolution::Definition, call);
        }
        if !found.targets.is_empty() && found.in_types.is_empty() {
            return;
        }
        let (mut possible, mut doubt) = self
            .resolver
            .may_also_be(self.open, attribute, &found, candidates);
        // In code that runs, that is no reason for a finding, but code for another version of Python can tell.
        let is_ruled_out = possible.is_empty();
        if !possible.is_empty() {
            // ty gives code that never runs no type, but its imports still say what it means. The same
            // goes for `unittest.mock.patch` when this file only imports `unittest`.
            let dotted = if self.open.is_unreachable(object) || self.may_be_in_module(object) {
                Dotted::read(expr)
            } else {
                None
            };
            let imported: Vec<usize> = possible
                .extract_if(.., |id| {
                    let name = &self.checker.names.all[*id];
                    dotted
                        .as_ref()
                        .is_some_and(|dotted| self.is_imported(dotted, name))
                })
                .collect();
            for id in imported {
                self.send(id, expr.range(), Resolution::ImportName, call);
            }
        }
        // This comes last, and only for what is in doubt, so that it can't change what is certain. That is not
        // only an object with no known type: of a class with the base `Db`, after `Db = sqlite3.Connection`,
        // ty knows all but that base.
        let mut asked = if !self.may_look_again(object, attribute.attr.as_str(), candidates) {
            Vec::new()
        } else if !is_ruled_out {
            possible.clone()
        } else if self.resolver.is_partly_unknown(self.open, object) {
            candidates.to_vec()
        } else {
            Vec::new()
        };
        asked.retain(|id| !found.targets.contains(id));
        if !asked.is_empty()
            && !self.in_string
            && let Some((resolver, open)) = self.resolver.for_any_version(self.open, object, &asked)
        {
            let sent = std::mem::take(&mut found.targets);
            found = resolver.attribute_is(open, attribute, &asked, by_operator);
            for &id in &found.targets {
                self.send(id, expr.range(), Resolution::Definition, call);
            }
            if !found.targets.is_empty() && found.in_types.is_empty() {
                return;
            }
            (possible, doubt) = resolver.may_also_be(open, attribute, &found, &asked);
            // Knowing less there is no reason to doubt what was ruled out here.
            if is_ruled_out && doubt == Resolution::Unknown {
                return;
            }
            found.targets.extend(sent);
        }
        if !possible.is_empty() {
            self.send_possible(&possible, doubt, object, &found, expr.range(), call);
        }
    }

    /// Looks for targets that a module has under another name, as in `socket.error` for `OSError`.
    /// Asking ty for every attribute would take several times as long as all the rest, so the text of the
    /// imports has to say that it is one of a module.
    fn look_up_renamed(
        &mut self,
        expr: &'a Expr,
        attribute: &ExprAttribute,
        call: Option<&'a ExprCall>,
    ) {
        let is_imported = |name: &str| self.imports.contains_key(name);
        if self.checker.names.all_symbols.is_empty()
            || !first_name(expr).is_some_and(|name| is_imported(&name.id) || is_imported("*"))
        {
            return;
        }
        let Some(dotted) = Dotted::read(expr) else {
            return;
        };
        let unreachable = OnceCell::new();
        let mut ids: Vec<usize> = Vec::new();
        for (name, import) in self.imported_names(&dotted) {
            let renamed = self.renamed(&name);
            // ty gives code that never runs no type.
            if !renamed.is_empty()
                && (!unreachable.get_or_init(|| self.open.is_unreachable(&attribute.value))
                    || self.refers_to(&dotted, import))
            {
                ids.extend(renamed);
            }
        }
        if ids.is_empty() {
            return;
        }
        ids.sort_unstable();
        ids.dedup();
        let resolution = if unreachable.get() == Some(&true) {
            Resolution::ImportName
        } else {
            let found = self
                .resolver
                .attribute_is(self.open, attribute, &ids, false);
            ids = found.targets;
            Resolution::Definition
        };
        for id in ids {
            self.send(id, expr.range(), resolution, call);
        }
    }

    /// The targets that a module has under another name, for a full name such as `socket.error`.
    fn renamed(&self, full_name: &str) -> Vec<usize> {
        let Some((module, name)) = full_name.rsplit_once('.') else {
            return Vec::new();
        };
        let held = self.resolver.held_by_module(self.open, module, name);
        let same_name = self.checker.names.symbols.get(name);
        held.iter()
            .copied()
            .filter(|id| same_name.is_none_or(|same| !same.contains(id)))
            .collect()
    }

    /// Looks for targets that a module has under another name, as in `socket.error` for `OSError`.
    /// Asking ty for every attribute would take several times as long as all the rest, so the text of the
    /// imports has to say that it is one of a module.
    fn look_up_renamed(
        &mut self,
        expr: &'a Expr,
        attribute: &ExprAttribute,
        call: Option<&'a ExprCall>,
    ) {
        let is_imported = |name: &str| self.imports.contains_key(name);
        if self.checker.names.all_symbols.is_empty()
            || !first_name(expr).is_some_and(|name| is_imported(&name.id) || is_imported("*"))
        {
            return;
        }
        let Some(dotted) = Dotted::read(expr) else {
            return;
        };
        let unreachable = OnceCell::new();
        let mut ids: Vec<usize> = Vec::new();
        for (name, import) in self.imported_names(&dotted) {
            let renamed = self.renamed(&name);
            // ty gives code that never runs no type.
            if !renamed.is_empty()
                && (!unreachable.get_or_init(|| self.open.is_unreachable(&attribute.value))
                    || self.refers_to(&dotted, import))
            {
                ids.extend(renamed);
            }
        }
        if ids.is_empty() {
            return;
        }
        ids.sort_unstable();
        ids.dedup();
        let resolution = if unreachable.get() == Some(&true) {
            Resolution::ImportName
        } else {
            let found = self
                .resolver
                .attribute_is(self.open, attribute, &ids, false);
            ids = found.targets;
            Resolution::Definition
        };
        for id in ids {
            self.send(id, expr.range(), resolution, call);
        }
    }

    /// The targets that a module has under another name, for a full name such as `socket.error`.
    fn renamed(&self, full_name: &str) -> Vec<usize> {
        let Some((module, name)) = full_name.rsplit_once('.') else {
            return Vec::new();
        };
        let held = self.resolver.held_by_module(self.open, module, name);
        let same_name = self.checker.names.symbols.get(name);
        held.iter()
            .copied()
            .filter(|id| same_name.is_none_or(|same| !same.contains(id)))
            .collect()
    }

    /// Whether ty finds nothing at any step of an expression such as `unittest.mock`, so that it may be
    /// a module that this file does not import.
    fn may_be_in_module(&self, object: &Expr) -> bool {
        let Expr::Attribute(attribute) = object else {
            return false;
        };
        let inner = &attribute.value;
        self.open.is_module(attribute, "").is_none()
            && (inner.is_name_expr() || self.may_be_in_module(inner))
    }

    /// Whether this is a name that only statements such as `import plots as p` bind.
    fn is_imported_module(&self, object: &Expr) -> bool {
        object.as_name_expr().is_some_and(|name| {
            matches!(
                self.open.bindings(name),
                Bindings::Known {
                    only_modules: true,
                    ..
                }
            )
        })
    }

    /// Looks for banned modules that are reached through their package, as in `os.path.join`.
    fn look_up_module(&mut self, expr: &'a Expr, attribute: &ExprAttribute, candidates: &[usize]) {
        let dotted = Dotted::read(expr);
        for &id in candidates {
            let banned = &self.checker.names.all[id];
            // `import os.path` was reported already.
            let reported = dotted.as_ref().is_some_and(|dotted| {
                self.imports
                    .get(dotted.name())
                    .into_iter()
                    .flatten()
                    .any(|import| {
                        covers_module(banned, &import.asks_for) && self.refers_to(dotted, import)
                    })
            });
            if reported {
                continue;
            }
            let found = self.open.is_module(attribute, banned).unwrap_or_else(|| {
                dotted
                    .as_ref()
                    .is_some_and(|dotted| self.is_imported(dotted, banned))
            });
            if found {
                self.send(id, expr.range(), Resolution::Definition, None);
            }
        }
    }

    /// The full names that code such as `rq.get`, after `import requests as rq`, can stand for,
    /// going by the text of the imports alone.
    fn imported_names<'s>(
        &'s self,
        dotted: &'s Dotted<'s>,
    ) -> impl Iterator<Item = (String, &'s Import)> {
        self.names_from_imports(dotted.name(), &dotted.rest)
    }

    /// The same for the first name and what follows it, such as `rq` and `.get`.
    fn names_from_imports<'s>(
        &'s self,
        name: &'s str,
        rest: &'s str,
    ) -> impl Iterator<Item = (String, &'s Import)> {
        let imports_of = |bound: &str| self.imports.get(bound).into_iter().flatten();
        let explicit =
            imports_of(name).map(move |import| (format!("{}{rest}", import.stands_for), import));
        let from_stars =
            imports_of("*").map(move |star| (format!("{}.{name}{rest}", star.stands_for), star));
        explicit.chain(from_stars)
    }

    /// The targets in packages that are not installed that the code can stand for, and the import
    /// that leads to them. Nothing asks here what the name refers to.
    fn missing_names<'s>(
        &'s self,
        dotted: &'s Dotted<'s>,
    ) -> impl Iterator<Item = (Rc<[usize]>, &'s Import)> {
        let by_import = &self.checker.names.by_import;
        let target = |name: &str| by_import.get(name).copied();
        // Without such targets, there is nothing to look for.
        let names = (!by_import.is_empty()).then(|| self.imported_names(dotted));
        names.into_iter().flatten().map(move |(name, import)| {
            let ids = target(&name).map_or_else(
                || {
                    let by_star = import.is_star();
                    self.resolver
                        .re_exported(self.open, name.clone(), by_star, &target)
                },
                |id| Rc::from([id]),
            );
            (ids, import)
        })
    }

    /// The same as [`Self::imported_names`], without asking what the name refers to, for code that
    /// ty did not read.
    fn names_by_text(&self, expr: &Expr) -> Vec<String> {
        Dotted::read(expr).map_or_else(Vec::new, |dotted| {
            let names = self.imported_names(&dotted);
            names.map(|(name, _)| name).collect()
        })
    }

    fn is_imported(&self, dotted: &Dotted<'a>, wanted: &str) -> bool {
        self.imported_names(dotted)
            .any(|(name, import)| name == wanted && self.refers_to(dotted, import))
    }

    /// Whether a name may refer to this import, rather than to a parameter or a variable with the
    /// same name.
    fn refers_to(&self, dotted: &Dotted<'a>, import: &Import) -> bool {
        if import.is_star() {
            return self.may_come_from(dotted, import, &|expr| self.never_ends(expr));
        }
        let refers = match self.bindings(dotted) {
            Bindings::Unknown
            | Bindings::Known {
                in_functions: true, ..
            } => true,
            Bindings::Known { imports, .. } => imports.iter().any(|range| {
                import
                    .ranges
                    .binary_search_by_key(&range.start(), Ranged::start)
                    .is_ok()
            }),
        };
        refers
            && !self
                .open
                .is_replaced(dotted.root, &import.ranges, self.read())
    }

    /// When the code that is being visited runs.
    fn read(&self) -> Read {
        if self.in_string {
            Read::Quoted
        } else if self.in_type {
            Read::AsType
        } else {
            Read::Here
        }
    }

    /// [`Self::refers_to`], for an import that leads to a package that is not installed.
    fn may_hold(&self, dotted: &Dotted<'a>, import: &Import) -> bool {
        if !import.is_star() || !self.resolver.reads_project(self.open, &import.stands_for) {
            return self.refers_to(dotted, import);
        }
        if let Bindings::Known { imports, .. } = self.bindings(dotted)
            && import.ranges.iter().any(|star| imports.contains(star))
        {
            return true;
        }
        // Star imports in the project can form a circle, and working out types there can take all
        // the memory.
        self.may_come_from(dotted, import, &|expr| {
            expr.as_call_expr().is_some_and(|call| is_exit(&call.func))
        })
    }

    /// Whether a name may come from `star`, an import such as `from package import *` that ty
    /// could not read. `never_ends` tells whether an expression never gives a value, such as `sys.exit()`.
    fn may_come_from(
        &self,
        dotted: &Dotted<'a>,
        star: &Import,
        never_ends: &dyn Fn(&Expr) -> bool,
    ) -> bool {
        let Bindings::Known {
            imports,
            others,
            at_top_level,
            ..
        } = self.bindings(dotted)
        else {
            return true;
        };
        if !at_top_level {
            return false;
        }
        if self.in_string {
            // It is read when something asks for the type, after the whole file has run.
            return star
                .ranges
                .iter()
                .any(|at| !self.is_replaced_after(*at, others, imports));
        }
        let mut bindings: Vec<TextSize> = imports.iter().chain(others).map(Ranged::start).collect();
        bindings.sort_unstable();
        let name = dotted.root;
        star.ranges.iter().any(|&at| {
            let mut known = self.reads_from_star.borrow_mut();
            let key = (name.id.as_str(), at.start(), bindings.clone());
            let reads = known.entry(key).or_insert_with(|| {
                let module = &self.file.module().body;
                reads_from_star(module, &name.id, at, &bindings, never_ends)
            });
            reads.contains(&name.start())
        })
    }

    fn never_ends(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else { return false };
        // In code that never runs here, ty says this of every call, so go by the name.
        self.open.is_unreachable(expr)
            && (!self.open.is_unreachable(&call.func) || is_exit(&call.func))
    }

    /// Whether a statement that always runs binds the name below `star`.
    fn is_replaced_after(
        &self,
        star: TextRange,
        others: &[TextRange],
        imports: &[TextRange],
    ) -> bool {
        self.file.module().body.iter().any(|stmt| {
            let always_runs = matches!(
                stmt,
                Stmt::ClassDef(_)
                    | Stmt::FunctionDef(_)
                    | Stmt::Assign(_)
                    | Stmt::Import(_)
                    | Stmt::ImportFrom(_)
            );
            always_runs
                && stmt.start() > star.start()
                && others
                    .iter()
                    .chain(imports)
                    .any(|binding| stmt.range().contains_range(*binding))
        })
    }

    fn bindings<'d>(&self, dotted: &'d Dotted) -> &'d Bindings {
        dotted
            .bindings
            .get_or_init(|| self.open.bindings(dotted.root))
    }
}

/// Whether this is a well-known function that never returns, going by its name.
fn is_exit(function: &Expr) -> bool {
    let name = match function {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute)
            if matches!(&*attribute.value, Expr::Name(module)
                if matches!(module.id.as_str(), "os" | "sys" | "typing" | "typing_extensions")) =>
        {
            attribute.attr.as_str()
        }
        _ => return false,
    };
    matches!(name, "exit" | "_exit" | "quit" | "abort" | "assert_never")
}

/// Where a name may hold what a star import gave it, by the name, where the import is, and what
/// else binds the name.
type ReadsFromStar<'a> = HashMap<(&'a str, TextSize, Vec<TextSize>), HashSet<TextSize>>;

/// A name and the attributes read from it: `rq` and `.api.get` in `rq.api.get`.
struct Dotted<'a> {
    root: &'a ExprName,
    rest: String,
    /// What the name refers to, once something asks.
    bindings: OnceCell<Bindings>,
}

impl<'a> Dotted<'a> {
    fn name(&self) -> &'a str {
        self.root.id.as_str()
    }

    fn read(expr: &'a Expr) -> Option<Self> {
        match expr {
            Expr::Name(root) => Some(Self {
                root,
                rest: String::new(),
                bindings: OnceCell::new(),
            }),
            Expr::Attribute(attribute) => {
                let mut dotted = Self::read(&attribute.value)?;
                dotted.rest.push('.');
                dotted.rest.push_str(attribute.attr.as_str());
                Some(dotted)
            }
            _ => None,
        }
    }
}

impl<'a> Visitor<'a> for Walk<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if self.checker.names.has_operators {
            for called in operators::in_stmt(stmt) {
                self.look_up_operators(called.object, vec![called]);
            }
            if let Stmt::AugAssign(assign) = stmt {
                let in_place = operators::in_place_method(assign.op);
                let mut methods = vec![in_place];
                if self.open.has_attribute(&assign.target, in_place) != Some(true) {
                    methods.push(operators::binary_method(assign.op));
                }
                let object = &*assign.target;
                // `a[b] += c` reads the item before it writes it.
                if let Expr::Subscript(item) = object {
                    let object = &*item.value;
                    let method = "__getitem__";
                    self.look_up_operators(&assign.target, vec![Called { object, method }]);
                }
                let called = methods.into_iter().map(|method| Called { object, method });
                self.look_up_operators(object, called.collect());
            }
        }
        for &rule in self.stmt_rules {
            self.checker.rules[rule]
                .rule
                .on_stmt(self.file, stmt, &mut self.reporters[rule]);
        }
        match stmt {
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(params) = &class.type_params {
                    self.visit_type_params(params);
                }
                for base in class.bases() {
                    // In `class Box(list[Thing])`, only what is in the brackets is a type.
                    if base.is_subscript_expr() {
                        self.visit_type(base);
                    } else {
                        self.visit_expr(base);
                    }
                }
                for keyword in class.keywords() {
                    self.visit_keyword(keyword);
                }
                self.visit_body(&class.body);
            }
            Stmt::FunctionDef(function) => {
                self.in_setter = extended_property(function).or(self.in_setter);
                walk_stmt(self, stmt);
            }
            Stmt::TypeAlias(alias) => {
                self.visit_type(&alias.value);
                if let Some(params) = &alias.type_params {
                    self.visit_type_params(params);
                }
                self.visit_expr(&alias.name);
            }
            Stmt::AnnAssign(assign) if self.is_type_alias(&assign.annotation) => {
                if let Some(value) = &assign.value {
                    self.visit_type(value);
                }
                self.visit_annotation(&assign.annotation);
                self.visit_expr(&assign.target);
            }
            Stmt::With(with) if with.is_async => {
                for item in &with.items {
                    self.needs = Some((item.context_expr.range(), "__aenter__"));
                    self.visit_with_item(item);
                }
                self.visit_body(&with.body);
            }
            Stmt::For(inner) if inner.is_async => {
                // What it goes through is visited first.
                self.needs = Some((inner.iter.range(), "__aiter__"));
                walk_stmt(self, stmt);
            }
            // Text on its own, such as a docstring, is never a type.
            Stmt::Expr(text) if text.value.is_string_literal_expr() => self.run_rules(&text.value),
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_annotation(&mut self, expr: &'a Expr) {
        self.visit_type(expr);
    }

    fn visit_type_param(&mut self, param: &'a TypeParam) {
        let before = std::mem::replace(&mut self.in_type, true);
        walk_type_param(self, param);
        self.in_type = before;
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let call = self
            .call
            .take()
            .filter(|call| std::ptr::eq(&raw const *call.func, expr));
        if !self.checker.names.all.is_empty() {
            self.look_up(expr, call);
            if self.checker.names.has_operators {
                self.look_up_operators(expr, operators::in_expr(expr));
            }
            if let Expr::Call(call) = expr {
                self.see_import_call(call);
            }
            if let Expr::StringLiteral(string) = expr {
                self.look_in_string(string);
            }
        }
        self.run_rules(expr);
        match expr {
            Expr::Call(call) => self.call = Some(call),
            Expr::Await(awaited) => self.needs = Some((awaited.value.range(), "__await__")),
            _ => {}
        }
        self.walk_inside(expr);
    }
}

/// The name in `@size.setter`, `@size.deleter` or `@size.getter` on a function called `size`.
fn extended_property(function: &StmtFunctionDef) -> Option<TextRange> {
    function.decorator_list.iter().find_map(|decorator| {
        let attribute = decorator.expression.as_attribute_expr()?;
        let name = attribute.value.as_name_expr()?;
        let extends = ["setter", "deleter", "getter"].contains(&attribute.attr.as_str());
        (extends && name.id == function.name.id).then_some(name.range())
    })
}

fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The arguments that are types in calls to functions from `typing`.
struct TypesInCall {
    function: &'static str,
    positions: std::ops::Range<usize>,
    keywords: &'static [&'static str],
}

const TYPES_IN_CALLS: [TypesInCall; 4] = [
    TypesInCall {
        function: "cast",
        positions: 0..1,
        keywords: &["typ"],
    },
    TypesInCall {
        function: "assert_type",
        positions: 1..2,
        keywords: &["typ"],
    },
    TypesInCall {
        function: "NewType",
        positions: 1..2,
        keywords: &["tp"],
    },
    TypesInCall {
        function: "TypeVar",
        positions: 1..usize::MAX,
        keywords: &["bound", "default"],
    },
];

fn is_typing(module: &str) -> bool {
    ["typing", "typing_extensions"].contains(&module)
}

/// Whether a ban on `banned` covers importing `module`: the module itself or one inside it.
fn covers_module(banned: &str, module: &str) -> bool {
    module
        .strip_prefix(banned)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn build_rules(
    config: &Config,
    environment: &Environment,
    plugins: &[Box<dyn Plugin>],
    removed: &Removed,
) -> Result<(Vec<RuleEntry>, Vec<String>)> {
    let mut entries: Vec<RuleEntry> = Vec::new();
    let mut notes = Vec::new();
    let mut read = BTreeSet::new();
    for plugin in plugins {
        let mut options = PluginConfig {
            plugin: plugin.name().to_string(),
            config,
            environment,
            read: BTreeSet::new(),
            notes: Vec::new(),
            missing_starts: BTreeSet::new(),
        };
        let rules = plugin
            .rules(&mut options)
            .with_context(|| format!("in the plugin `{}`", plugin.name()))?;
        read.append(&mut options.read);
        notes.append(&mut options.notes);
        for rule in rules {
            let id = format!("{}/{}", plugin.name(), rule.info().name);
            if entries.iter().any(|entry| entry.id == id) {
                bail!("two rules are called `{id}`");
            }
            let settings = config.rules.get(&id).cloned().unwrap_or_default();
            let only_in =
                (!settings.only_in.is_empty()).then(|| PathMatcher::new(&settings.only_in));
            if settings
                .message
                .as_ref()
                .is_some_and(|message| message.trim().is_empty())
            {
                bail!("`message` in [rules.\"{id}\"] is empty: say what to do instead");
            }
            entries.push(RuleEntry {
                only_in: only_in
                    .transpose()
                    .with_context(|| format!("in [rules.\"{id}\"]"))?,
                allow_in: PathMatcher::new(&settings.allow_in)
                    .with_context(|| format!("in [rules.\"{id}\"]"))?,
                can_except: settings.inline_exceptions.unwrap_or(true),
                message: settings.message,
                id,
                rule,
            });
        }
    }
    for (id, settings) in &config.rules {
        if config.is_left_out(id) {
            continue;
        }
        if !entries.iter().any(|entry| entry.id == *id) {
            removed.refuse(id, "`[rules]`")?;
            bail!("[rules.\"{id}\"] is about a rule that does not exist");
        }
        for key in settings.own.keys() {
            if !read.contains(&(id.clone(), key.clone())) {
                bail!("[rules.\"{id}\"] has no option called `{key}`");
            }
        }
    }
    Ok((entries, notes))
}

/// Splits the rules into those that run and those that do not.
fn choose(
    config: &Config,
    override_select: &[String],
    entries: Vec<RuleEntry>,
    removed: &Removed,
) -> Result<(Vec<RuleEntry>, Vec<RuleEntry>)> {
    let selectors = [
        ("`extend-select`", Some(&config.extend_select)),
        ("`ignore`", Some(&config.ignore)),
        ("`select`", config.select.as_ref()),
    ]
    .into_iter()
    .flat_map(|(place, selectors)| selectors.into_iter().flatten().map(move |it| (place, it)))
    .chain(override_select.iter().map(|it| ("`--select`", it)));
    for (place, selector) in selectors {
        if !entries.iter().any(|entry| picks(selector, &entry.id)) && !config.is_left_out(selector)
        {
            removed.refuse(selector, place)?;
            bail!("`{selector}` is not a rule or a plugin");
        }
    }
    Ok(entries.into_iter().partition(|entry| {
        if override_select.is_empty() {
            config.runs(&entry.id, entry.info().default)
        } else {
            picked(override_select, &entry.id)
        }
    }))
}

/// Splits off the rules that ask for something the oldest supported Python does not have.
fn split_by_python(
    rules: Vec<RuleEntry>,
    python: Option<PythonVersion>,
) -> (Vec<RuleEntry>, Vec<RuleEntry>) {
    rules
        .into_iter()
        .partition(|entry| match (python, entry.info().needs_python) {
            (Some(python), Some(needed)) => python >= needed,
            _ => true,
        })
}

/// One line about all the selected rules that do not run because of the project's Python.
fn note_too_new(rules: &[RuleEntry], python: Option<PythonVersion>) -> Option<String> {
    let python = python?;
    let names: Vec<String> = rules
        .iter()
        .filter_map(|entry| Some(format!("{} ({})", entry.id, entry.info().needs_python?)))
        .collect();
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "the project supports Python {python}, so these rules do not run, because what they ask for \
         needs a newer one: {}. The version comes from `target-version`, or else from \
         `requires-python`.",
        names.join(", ")
    ))
}

/// Splits off the rules that ask for what every supported Python does by itself.
fn split_off_settled(
    rules: Vec<RuleEntry>,
    python: Option<PythonVersion>,
) -> (Vec<RuleEntry>, Vec<RuleEntry>) {
    rules
        .into_iter()
        .partition(|entry| match (python, entry.info().until_python) {
            (Some(python), Some(settled)) => python < settled,
            _ => true,
        })
}

/// One line about all the selected rules that the project's Python has made needless.
fn note_settled(rules: &[RuleEntry], python: Option<PythonVersion>) -> Option<String> {
    let python = python?;
    let names: Vec<String> = rules
        .iter()
        .filter_map(|entry| Some(format!("{} ({})", entry.id, entry.info().until_python?)))
        .collect();
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "the project supports no Python before {python}, so these rules do not run, because Python does what \
         they ask for by itself since the version in brackets: {}. The version comes from \
         `target-version`, or else from `requires-python`.",
        names.join(", ")
    ))
}

/// Says that rules run although they may ask for something that the project can't use.
fn note_unclear(rules: &[RuleEntry], required: Option<&str>) -> Option<String> {
    let required = required?;
    rules
        .iter()
        .find(|entry| entry.info().needs_python.is_some())?;
    Some(format!(
        "`requires-python` is \"{required}\", which does not say which Python is the oldest, so rules \
         that need a newer one run anyway. Set `target-version`."
    ))
}

#[cfg(test)]
mod tests;
