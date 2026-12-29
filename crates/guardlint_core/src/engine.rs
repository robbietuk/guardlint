mod report;
mod rules;
mod walk;

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use ruff_source_file::UniversalNewlines;

use crate::Ranged;
use crate::ast::visitor::Visitor;
use crate::ast::{Expr, ExprName, ExprStringLiteral, Identifier, StmtClassDef};
use crate::before::{Before, Commit};
use crate::config::{Config, PYTHON, picked, picks};
use crate::context::{FileContext, Reporter, Types};
use crate::files::{self, PathMatcher};
use crate::finding::{Finding, Span};
use crate::ignores::{self, Ignore, Run};
use crate::operators;
use crate::place::{Places, excerpt};
use crate::rule::{Deferred, Plugin, Rule};
use crate::semantic::{NamedFor, OpenFile, Project, Read, Resolver, TargetKind, find_environment};
use crate::source::STACK_SIZE;

pub use report::{Exception, Report};
pub(crate) use report::{Silenced, could_not_check};
pub use rules::RuleEntry;

use report::Missed;
use rules::{
    Removed, build_rules, choose, note_settled, note_too_new, note_unclear, split_by_python,
    split_off_settled,
};
use walk::Walk;

const SYNTAX_ERROR: &str = "guardlint/syntax-error";
const NOT_CHECKED: &str = "guardlint/not-checked";
const INTERNAL_ERROR: &str = "guardlint/internal-error";
/// With one of these, there may be more to find in the file.
const UNREADABLE: [&str; 3] = [SYNTAX_ERROR, NOT_CHECKED, INTERNAL_ERROR];
const BAD_IGNORE: &str = "guardlint/bad-ignore";
/// What to do about a finding of a rule that takes no exceptions in comments.
const ASK: &str = "Fix the code, or ask a person to list the file in `allow-in` for the rule.";
const NO_FILES: &str = "there are no Python files to check. Look at `include` and `exclude` in the \
                        configuration, and at .gitignore.";
const UNUSED_IGNORE: &str = "guardlint/unused-ignore";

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

/// Each distinct target name, and the rules that want to hear about it.
#[derive(Default)]
struct Names {
    all: Vec<String>,
    /// By name: what it is for.
    purposes: Vec<NamedFor>,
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
                let purpose = if target.is_removed {
                    NamedFor::RemovedName
                } else {
                    NamedFor::Rule
                };
                let id = names.add(&target.name, purpose);
                names.wanted_by[id].push((rule, index));
            }
            for class in entry.rule.classes() {
                let id = names.add(class, NamedFor::Rule);
                names.classes.insert(class.clone(), id);
            }
        }
        names
    }

    fn add(&mut self, wanted: &str, purpose: NamedFor) -> usize {
        if let Some(id) = self.all.iter().position(|name| name == wanted) {
            self.purposes[id] = self.purposes[id].max(purpose);
            return id;
        }
        self.all.push(wanted.to_string());
        self.purposes.push(purpose);
        self.wanted_by.push(Vec::new());
        self.all.len() - 1
    }

    /// What to look up when the project is opened.
    fn to_look_up(&self) -> Vec<(&str, NamedFor)> {
        let names = self.all.iter().map(String::as_str);
        names.zip(self.purposes.iter().copied()).collect()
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
                TargetKind::ImportName
                    if self.purposes[id] == NamedFor::Advice && self.wanted_by[id].is_empty() => {}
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
        let (mut rules, settled) = split_off_settled(rules, config.target_version);
        let python_note = note_too_new(&too_new, config.target_version)
            .or_else(|| note_unclear(&rules, config.unclear_python.as_deref()));
        let settled_note = note_settled(&settled, config.target_version);
        unselected.extend(too_new);
        unselected.extend(settled);

        let mut names = Names::wanted(&rules, None);
        let mut replacements = Vec::new();
        for (rule, entry) in rules.iter().enumerate() {
            if let Some(name) = entry.rule.replacement() {
                replacements.push((rule, names.add(name, NamedFor::Advice)));
            }
        }
        let conda = packages.conda_prefix().map(Path::to_path_buf);
        let project = Project::open(&config, packages, &names.to_look_up(), None)?;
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
                let explained = [
                    &project.hidden,
                    &project.only_folders,
                    &project.on_demand,
                    &project.removed,
                ];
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
        let there: Vec<(usize, &String)> = names
            .all
            .iter()
            .enumerate()
            .filter(|&(id, _)| {
                names.purposes[id] == NamedFor::RemovedName
                    && project.kinds[id] != TargetKind::ImportName
            })
            .collect();
        // Mostly there are none, and a resolver takes time.
        let resolver = if there.is_empty() && replacements.is_empty() {
            None
        } else {
            Some(project.resolver()?)
        };
        let is_for_other_python =
            |id| matches!(&resolver, Some(resolver) if resolver.is_for_other_python(id));
        let gone_methods = project.gone_methods.iter().map(|name| {
            let owner = name.rsplit_once('.').map_or("", |(owner, _)| owner);
            format!(
                "`{name}` is gone, but `{owner}` is still there. The ban finds only code that writes the whole name, as in \
                 `{name}(...)`, and not a call on an object. A type checker reports those"
            )
        });
        let still_there: Vec<String> = there
            .into_iter()
            .filter(|&(id, _)| !is_for_other_python(id))
            .map(|(_, name)| {
                format!(
                    "`{name}` is in a ban with `removed = true`, but the version that guardlint sees still has it. The \
                     ban finds it like any other name. If it is there to stay, take out `removed`, so that a \
                     misspelt name is an error again"
                )
            })
            .collect();
        let mut without_replacement = Vec::new();
        if let Some(resolver) = &resolver {
            for (rule, id) in replacements {
                let entry = &mut rules[rule];
                let name = &names.all[id];
                if is_for_other_python(id) {
                    bail!(
                        "`{name}`, which `{}` has in `use`, is only in other versions of Python than the one that \
                         guardlint sees.",
                        entry.id
                    );
                }
                entry.replacement = Some(resolver.how_to_use(id, name));
                if project.kinds[id] == TargetKind::ImportName {
                    without_replacement.push(format!(
                        "`{name}`, which `{}` has in `use`, was not found ({place}), so its advice shows only \
                         that name. Check the spelling, set `python` in the configuration to the project's \
                         environment, or add the folder that holds it to `src`.",
                        entry.id
                    ));
                }
            }
        }
        // What only an advice names is no target.
        let is_target = |name: &&String| names.by_import.contains_key(*name);
        let hidden = project.hidden.iter().filter(is_target).map(|name| {
            let module = name.split('.').next().unwrap_or(name);
            format!(
                "the project has its own module `{module}`, which hides the one in the standard \
                 library, so rules about `{name}` only match by import name, and its spelling is not \
                 fully checked"
            )
        });
        let on_demand = project.on_demand.iter().filter(is_target).map(|name| {
            format!(
                "`{name}` is not defined in its module, which has a `__getattr__` that may import it, so \
                 rules about it only match by import name and miss methods. If the project defines it, \
                 name the place where it does as well, to find it there too"
            )
        });
        let mut only_folders: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for name in project.only_folders.iter().filter(is_target) {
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
            .chain(still_there)
            .chain(gone_methods)
            .chain(without_replacement)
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

    /// The project's own rules that match nothing in its files, not even where an exception or `allow-in` covers it.
    /// The report says which files could not be read.
    pub fn rules_without_matches(&self) -> Result<(Vec<&RuleEntry>, Report)> {
        let found = self.files_of_project()?;
        if found.files.is_empty() {
            bail!(NO_FILES);
        }
        let own: Vec<(usize, &RuleEntry)> = self
            .checker
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.is_own())
            .collect();
        let jobs: Vec<Job> = found
            .files
            .into_iter()
            .map(|path| {
                let shown = files::display_path(&self.config.root, &path);
                let here = own.iter().filter(|(_, rule)| rule.is_about(&shown));
                Job {
                    only: Some(here.map(|(index, _)| *index).collect()),
                    path,
                    purpose: Purpose::Check,
                }
            })
            .collect();
        let mut report = self.run(&jobs, None)?;
        report.notes.extend(found.notes);
        let silent = own.into_iter().map(|(_, rule)| rule);
        let silent = silent.filter(|rule| !report.matched.contains(&rule.id));
        Ok((silent.collect(), report))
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
        // Looking through links takes time, and many files can be named.
        let is_root = |path: &PathBuf| {
            files::absolute(root, path).is_dir() && files::as_in(root, path) == *root
        };
        let shows_all = is_whole || paths.iter().any(is_root);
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
            bail!(NO_FILES);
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
        let gone = gone.iter().map(|path| files::as_in(root, path));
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
        let found = results.iter().flat_map(|result| &result.found);
        let matched = found
            .map(|found| checker.rules[found.rule].id.clone())
            .collect();
        let met = results.iter().flat_map(|result| &result.met);
        let met = met.map(|&rule| checker.rules[rule].id.clone()).collect();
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
            matched,
            met,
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
        let (_, python) = find_environment(&self.config)?;
        let project = Project::open(config, python, &names.to_look_up(), before)?;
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
        let inherits = |class: &StmtClassDef, from: &[String]| {
            let from = from.iter().filter_map(|name| self.names.classes.get(name));
            let from: Vec<usize> = from.copied().collect();
            resolver.inherits(&open, class, &from)
        };
        let target_called = |target: &str| self.names.all.iter().position(|name| name == target);
        let defines = |name: &Identifier, target: &str| {
            target_called(target).is_some_and(|target| resolver.defines(&open, name, target))
        };
        let holds = |name: &ExprName, target: &str| {
            let target = target_called(target);
            target.is_some_and(|target| {
                let found = resolver.name_is(&open, name, &[target], Read::Here, || true);
                !found.is_empty()
            })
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
                inherits: &inherits,
                defines: &defines,
                holds: &holds,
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
            if let Some(problem) = result.problems.last_mut() {
                let code = source.universal_newlines().nth(line - 1);
                problem.code = code.map_or_else(String::new, |code| excerpt(&code, 1));
            }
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
            if reporter.has_met {
                result.met.push(rule);
            }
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
                let (place, code) = if span.is_whole_file() {
                    (WHOLE_FILE.to_string(), String::new())
                } else {
                    (places.describe(&span), places.first_line(&span))
                };
                result.found.push(Found {
                    rule,
                    span,
                    message: reported.message,
                    certain: reported.certain,
                    place,
                    code,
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
            // In old code that `--since` compares with, what is not reported would look new.
            let is_unsure = entry.rule.needs_every_file()
                && unread.get(&rule).is_some_and(|files| !files.is_empty());
            if is_unsure && !goes_on {
                continue;
            }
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
                let (place, code) = match &mut result.places {
                    Some(places) => (places.describe(&span), places.first_line(&span)),
                    None => Default::default(),
                };
                result.found.push(Found {
                    rule,
                    span,
                    message: decision.message,
                    certain: decision.certain,
                    place,
                    code,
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
                    code: found.code.clone(),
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
            let (place, code) = match &mut result.places {
                Some(places) => (
                    places.describe(&ignore.span),
                    places.first_line(&ignore.span),
                ),
                None => Default::default(),
            };
            let mut report = |rule: &str, message: String, help: &str| {
                findings.push(Finding {
                    path: result.path.clone(),
                    span: ignore.span,
                    rule: rule.to_string(),
                    message,
                    certain: true,
                    help: help.to_string(),
                    place: place.clone(),
                    code: code.clone(),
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
    /// See [`Finding::code`].
    code: String,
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
    /// See [`Reporter::meet`].
    met: Vec<usize>,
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
            code: String::new(),
            can_except: false,
        });
    }
}

fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

#[cfg(test)]
mod tests;
