use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::ast::visitor::{Visitor, walk_expr, walk_stmt};
use crate::ast::{Expr, ExprAttribute, ExprCall, ExprName, Stmt, StmtImport, StmtImportFrom};
use crate::config::{Config, Environment, PluginConfig};
use crate::context::{FileContext, Reporter};
use crate::files::{self, PathMatcher};
use crate::finding::{Finding, Span};
use crate::ignores::{self, Ignore};
use crate::place::Places;
use crate::replaced::reads_from_star;
use crate::rule::{Deferred, Plugin, Resolution, Rule, RuleInfo, Target, Use};
use crate::semantic::{
    Bindings, FileTypeSource, OpenFile, Project, Resolver, TargetKind, find_environment,
};
use crate::{Ranged, TextRange, TextSize};

/// ty recurses deeply on some code, so worker threads get more than the default stack.
const STACK_SIZE: usize = 16 * 1024 * 1024;

const SYNTAX_ERROR: &str = "guardlint/syntax-error";
const INTERNAL_ERROR: &str = "guardlint/internal-error";
const BAD_IGNORE: &str = "guardlint/bad-ignore";
const UNUSED_IGNORE: &str = "guardlint/unused-ignore";

/// A rule with its settings.
pub struct RuleEntry {
    /// `plugin/rule`.
    pub id: String,
    rule: Box<dyn Rule>,
    allow_in: PathMatcher,
    message: Option<String>,
}

impl RuleEntry {
    pub fn info(&self) -> &RuleInfo {
        self.rule.info()
    }

    fn help(&self) -> &str {
        self.message.as_deref().unwrap_or(&self.rule.info().help)
    }
}

/// One file to check.
pub(crate) struct Job {
    pub path: PathBuf,
    /// Run this rule alone, ignoring its path exceptions. Used to test rules.
    pub only: Option<usize>,
}

/// What a run found.
#[derive(Debug, Default)]
pub struct Report {
    /// The files that were checked, relative to the project root.
    pub paths: Vec<String>,
    /// Every inline exception that names a rule and gives a reason.
    pub exceptions: Vec<Exception>,
    findings: Vec<Vec<Finding>>,
}

/// A place where someone looked at a finding and decided that the rule does not apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Exception {
    pub path: String,
    pub line: usize,
    pub rules: Vec<String>,
    pub reason: String,
}

impl Report {
    /// Every finding, in order of path and position.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().flatten()
    }

    pub fn into_findings(self) -> Vec<Finding> {
        self.findings.into_iter().flatten().collect()
    }

    /// The files that could be checked.
    pub fn readable(&self) -> impl Iterator<Item = &str> {
        self.paths
            .iter()
            .zip(&self.findings)
            .filter(|(_, findings)| {
                !findings
                    .iter()
                    .any(|found| [SYNTAX_ERROR, INTERNAL_ERROR].contains(&found.rule.as_str()))
            })
            .map(|(path, _)| path.as_str())
    }

    pub(crate) fn findings_of(&self, job: usize) -> impl Iterator<Item = &Finding> {
        self.findings[job].iter()
    }
}

/// The rules, the project they run on, and everything resolved once at the start.
pub struct Engine {
    config: Config,
    project: Project,
    checker: Checker,
    /// The rules that exist but were not selected.
    unselected: Vec<RuleEntry>,
    notes: Vec<String>,
}

/// The part of the engine that every thread shares.
struct Checker {
    root: PathBuf,
    /// The rules that run.
    rules: Vec<RuleEntry>,
    names: Names,
}

/// Each distinct target name, and the rules that want to hear about it.
#[derive(Default)]
struct Names {
    all: Vec<String>,
    /// By name: the rule, and the index of the target within the rule.
    wanted_by: Vec<Vec<(usize, usize)>>,
    /// Names by their last part, for targets compared by definition.
    symbols: HashMap<String, Vec<usize>>,
    /// Every target compared by definition.
    all_symbols: Vec<usize>,
    modules: Vec<usize>,
    /// Modules inside a package by their last part, since `os.path` needs no import of its own.
    submodules: HashMap<String, Vec<usize>>,
    /// Names in packages that are not installed.
    by_import: BTreeMap<String, usize>,
}

impl Names {
    /// Every name that `rules` ask for. What kind each one is comes later.
    fn wanted(rules: &[RuleEntry]) -> Self {
        let mut names = Self::default();
        for (rule, entry) in rules.iter().enumerate() {
            for (index, target) in entry.rule.targets().iter().enumerate() {
                let id = names
                    .all
                    .iter()
                    .position(|name| *name == target.name)
                    .unwrap_or_else(|| {
                        names.all.push(target.name.clone());
                        names.wanted_by.push(Vec::new());
                        names.all.len() - 1
                    });
                names.wanted_by[id].push((rule, index));
            }
        }
        names
    }

    fn group_by_kind(&mut self, kinds: &[TargetKind]) {
        for (id, kind) in kinds.iter().enumerate() {
            let name = &self.all[id];
            let last = name.rsplit('.').next().unwrap_or(name).to_string();
            match kind {
                TargetKind::Symbol(_) => {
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

impl Engine {
    /// `select` replaces the selection in the configuration, as `--select` does.
    pub fn new(config: Config, plugins: &[Box<dyn Plugin>], select: &[String]) -> Result<Self> {
        let (environment, python) = find_environment(&config)?;
        let entries = build_rules(&config, &environment, plugins)?;
        let (rules, unselected) = choose(&config, select, entries)?;

        let mut names = Names::wanted(&rules);
        let borrowed: Vec<&str> = names.all.iter().map(String::as_str).collect();
        let project = Project::open(&config, python, &borrowed)?;
        names.group_by_kind(&project.kinds);

        let missing: BTreeSet<&str> = names
            .by_import
            .keys()
            .filter_map(|name| name.split('.').next())
            .collect();
        let place = environment.prefix.as_ref().map_or_else(
            || "no virtual environment was found".to_string(),
            |prefix| format!("looked in {}", prefix.display()),
        );
        let notes = missing
            .into_iter()
            .map(|package| {
                format!(
                    "the package `{package}` is not installed ({place}), so rules about it \
                     only match by import name and miss methods. Set `python` in the \
                     configuration to the project's environment."
                )
            })
            .collect();
        Ok(Self {
            checker: Checker {
                root: config.root.clone(),
                rules,
                names,
            },
            config,
            project,
            unselected,
            notes,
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

    pub fn unselected_rules(&self) -> &[RuleEntry] {
        &self.unselected
    }

    /// Things the user should know that are not findings.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Checks `paths`, or the project when there are none.
    pub fn check(&self, paths: &[PathBuf]) -> Result<Report> {
        let exclude = PathMatcher::new(&self.config.exclude)?;
        let default = if self.config.include.is_empty() {
            vec![PathBuf::from(".")]
        } else {
            self.config.include.clone()
        };
        let paths = if paths.is_empty() { &default } else { paths };
        let root = &self.config.root;
        let jobs: Vec<Job> = files::find(root, paths, &exclude)?
            .into_iter()
            .map(|path| Job { path, only: None })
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
        self.run(&jobs)
    }

    pub(crate) fn run(&self, jobs: &[Job]) -> Result<Report> {
        let mut results = self.read_all(jobs)?;
        self.checker.finish(&mut results)?;
        let known: BTreeSet<&str> = self
            .checker
            .rules
            .iter()
            .chain(&self.unselected)
            .map(|entry| entry.id.as_str())
            .collect();
        let exceptions = results
            .iter()
            .flat_map(|result| {
                result
                    .ignores
                    .iter()
                    .filter(|ignore| !ignore.rules.is_empty() && !ignore.reason.is_empty())
                    .map(|ignore| Exception {
                        path: result.path.clone(),
                        line: ignore.line,
                        rules: ignore.rules.clone(),
                        reason: ignore.reason.clone(),
                    })
            })
            .collect();
        let paths = results.iter().map(|result| result.path.clone()).collect();
        let findings = results
            .into_iter()
            .map(|result| self.checker.settle(result, &known))
            .collect();
        Ok(Report {
            paths,
            exceptions,
            findings,
        })
    }

    /// Runs the per-file part of every rule, on all cores.
    fn read_all(&self, jobs: &[Job]) -> Result<Vec<FileResult>> {
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(jobs.len());
        let next = AtomicUsize::new(0);
        let done: Mutex<Vec<(usize, FileResult)>> = Mutex::new(Vec::with_capacity(jobs.len()));
        std::thread::scope(|scope| -> Result<()> {
            let mut threads = Vec::new();
            for _ in 0..workers {
                let project = self.project.share();
                let (checker, next, done) = (&self.checker, &next, &done);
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
}

impl Checker {
    fn read_one(&self, resolver: &Resolver, job: &Job) -> FileResult {
        let path = files::display_path(&self.root, &job.path);
        let mut result = FileResult {
            active: (0..self.rules.len())
                .filter(|&rule| match job.only {
                    Some(only) => rule == only,
                    None => !self.rules[rule].allow_in.matches(&path),
                })
                .collect(),
            path,
            ..FileResult::default()
        };
        // A bug in the engine or in a rule must not hide what other files would have shown.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            self.read_open_file(resolver, job, &mut result)
        }));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(error)) => result.problem(SYNTAX_ERROR, 1, format!("could not read: {error:#}")),
            Err(_) => result.problem(
                INTERNAL_ERROR,
                1,
                "guardlint crashed on this file, so it was not fully checked".to_string(),
            ),
        }
        result
    }

    fn read_open_file(
        &self,
        resolver: &Resolver,
        job: &Job,
        result: &mut FileResult,
    ) -> Result<()> {
        let open = resolver.open(&job.path)?;
        let source = open.source.as_str();
        let parsed = &open.module;
        let active_ids = result
            .active
            .iter()
            .map(|&rule| self.rules[rule].id.as_str());
        let file = FileContext::new(
            &result.path,
            source,
            parsed.syntax(),
            open.tokens(),
            open.lines.clone(),
            &open,
            active_ids.collect(),
        );
        if let Some(error) = parsed.errors().first() {
            let line = file.span(error.range()).line;
            let message = format!(
                "could not be parsed, so it was not checked: {}",
                error.error
            );
            result.problem(SYNTAX_ERROR, line, message);
            return Ok(());
        }

        let mut reporters: Vec<Reporter> = Vec::new();
        reporters.resize_with(self.rules.len(), Reporter::default);
        let mut active = vec![false; self.rules.len()];
        for &rule in &result.active {
            active[rule] = true;
        }
        let stmt_rules = self.active_where(&result.active, |rule| rule.wants_stmts());
        let expr_rules = self.active_where(&result.active, |rule| rule.wants_exprs());
        let mut walk = Walk {
            checker: self,
            resolver,
            open: &open,
            file: &file,
            stmt_rules: &stmt_rules,
            expr_rules: &expr_rules,
            active: &active,
            reporters: &mut reporters,
            aliases: HashMap::new(),
            stars: Vec::new(),
            starred: HashSet::new(),
            imports: HashMap::new(),
            reads_from_star: RefCell::default(),
            call: None,
        };
        walk.read_imports();
        walk.visit_body(&file.module().body);

        for &rule in &result.active {
            self.rules[rule].rule.on_file(&file, &mut reporters[rule]);
        }
        let mut found = Vec::new();
        for (rule, reporter) in reporters.into_iter().enumerate() {
            for (range, message) in reporter.findings {
                found.push((rule, file.span(range), message));
            }
            for (range, payload) in reporter.deferred {
                result.deferred.push((rule, file.span(range), payload));
            }
        }
        if !found.is_empty() || !result.deferred.is_empty() {
            let mut places = Places::of(&file);
            for (rule, span, message) in found {
                let place = if span.is_whole_file() {
                    "the whole file".to_string()
                } else {
                    places.describe(&span)
                };
                result.found.push(Found {
                    rule,
                    span,
                    message,
                    place,
                });
            }
            result.places = Some(places);
        }
        result.ignores = ignores::find(source, file.tokens(), |range| file.span(range));
        if !result.ignores.is_empty() {
            result.long_strings = ignores::long_strings(file.tokens(), |range| file.span(range));
        }
        Ok(())
    }

    fn active_where(&self, active: &[usize], wanted: impl Fn(&dyn Rule) -> bool) -> Vec<usize> {
        active
            .iter()
            .copied()
            .filter(|&rule| wanted(&*self.rules[rule].rule))
            .collect()
    }

    /// Gives each rule the chance to decide on what it set aside.
    fn finish(&self, results: &mut [FileResult]) -> Result<()> {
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
            let found = entry
                .rule
                .finish(&items)
                .with_context(|| format!("the rule `{}` failed", entry.id))?;
            for decision in found {
                let item = items
                    .get(decision.item)
                    .with_context(|| format!("the rule `{}` reported an unknown item", entry.id))?;
                let span = decision.span.unwrap_or(item.span);
                let result = &mut results[files[decision.item]];
                // A Python rule that names line 1 may mean that line or the whole file, so the
                // line is recorded in both cases.
                let places = result.places.as_mut();
                let place = places.map_or_else(String::new, |places| places.describe(&span));
                result.found.push(Found {
                    rule,
                    span,
                    message: decision.message,
                    place,
                });
            }
        }
        Ok(())
    }

    /// Applies inline exceptions and turns what is left into findings.
    fn settle(&self, result: FileResult, known: &BTreeSet<&str>) -> Vec<Finding> {
        let mut used = vec![BTreeSet::new(); result.ignores.len()];
        let mut findings = result.problems;
        for found in result.found {
            let entry = &self.rules[found.rule];
            let mut ignored = false;
            for (index, ignore) in result.ignores.iter().enumerate() {
                if ignore.covers(&entry.id, &found.span, &result.long_strings) {
                    used[index].insert(entry.id.as_str());
                    ignored = true;
                }
            }
            if !ignored {
                findings.push(Finding {
                    path: result.path.clone(),
                    span: found.span,
                    rule: entry.id.clone(),
                    message: found.message,
                    help: entry.help().to_string(),
                    place: found.place,
                });
            }
        }
        let active: BTreeSet<&str> = result
            .active
            .iter()
            .map(|&rule| self.rules[rule].id.as_str())
            .collect();
        for (ignore, used) in result.ignores.iter().zip(used) {
            let mut report = |rule: &str, message: String, help: &str| {
                findings.push(Finding {
                    path: result.path.clone(),
                    span: ignore.span,
                    rule: rule.to_string(),
                    message,
                    help: help.to_string(),
                    place: String::new(),
                });
            };
            let form = "Write `# guardlint: ignore[plugin/rule] why this one is fine`.";
            if ignore.rules.is_empty() {
                report(BAD_IGNORE, "this exception names no rule".into(), form);
            } else if ignore.reason.is_empty() {
                report(BAD_IGNORE, "this exception gives no reason".into(), form);
            }
            for rule in &ignore.rules {
                if !known.contains(rule.as_str()) {
                    report(BAD_IGNORE, format!("there is no rule `{rule}`"), form);
                } else if active.contains(rule.as_str()) && !used.contains(rule.as_str()) {
                    report(
                        UNUSED_IGNORE,
                        format!("this exception for `{rule}` no longer matches anything"),
                        "Delete the exception.",
                    );
                }
            }
        }
        findings.sort();
        findings
    }
}

/// A broken rule, before exceptions are applied.
struct Found {
    rule: usize,
    span: Span,
    message: String,
    /// See [`Finding::place`].
    place: String,
}

/// What reading one file produced, before exceptions are applied.
#[derive(Default)]
struct FileResult {
    path: String,
    active: Vec<usize>,
    found: Vec<Found>,
    deferred: Vec<(usize, Span, serde_json::Value)>,
    ignores: Vec<Ignore>,
    long_strings: Vec<(usize, usize)>,
    /// Only when a rule found or set aside something.
    places: Option<Places>,
    problems: Vec<Finding>,
}

impl FileResult {
    fn problem(&mut self, rule: &str, line: usize, message: String) {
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
            help: String::new(),
            place: String::new(),
        });
    }
}

/// What imports bring into the file under one name.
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
    aliases: HashMap<&'a str, Vec<usize>>,
    stars: Vec<&'a StmtImportFrom>,
    /// Names that the star imports were asked for already.
    starred: HashSet<&'a str>,
    /// What each imported name stands for, for code and packages that ty can't resolve. There
    /// can be several, as in `try: import ujson as json`, `except ImportError: import json`.
    imports: HashMap<&'a str, Vec<Import>>,
    reads_from_star: RefCell<ReadsFromStar<'a>>,
    /// The call being visited, until its function has been looked at.
    call: Option<&'a ExprCall>,
}

impl<'a> Walk<'a, '_> {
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
                let (bound, stands_for) = if let Some(name) = &alias.asname {
                    (name.as_str(), full)
                } else {
                    let first = full.split('.').next().unwrap_or(full);
                    (first, first)
                };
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
                        if covers_module(banned, &full) && !covers_module(banned, module) {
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
                    self.aliases.entry(bound).or_default().extend(found);
                }
            }
        }
        for import in self.imports.values_mut().flatten() {
            import.ranges.sort_unstable_by_key(Ranged::start);
        }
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
                self.aliases.entry(name).or_default().extend(found);
            }
        }
    }

    /// Reports `importlib.import_module("subprocess")` and `__import__("subprocess")` like the
    /// import statement. A name that is not written out can't be known.
    fn see_import_call(&mut self, call: &'a ExprCall) {
        let names = &self.checker.names;
        if names.modules.is_empty() && names.by_import.is_empty() {
            return;
        }
        let Some(Expr::StringLiteral(module)) = call.arguments.find_argument_value("name", 0)
        else {
            return;
        };
        let Some(function) = Dotted::read(&call.func) else {
            return;
        };
        let builtin = function.root.id.as_str() == "__import__"
            && function.rest.is_empty()
            && matches!(self.bindings(&function), Bindings::Unknown);
        if builtin
            || self.is_imported(&function, "importlib.import_module")
            || self.is_imported(&function, "importlib.__import__")
            || self.is_imported(&function, "builtins.__import__")
        {
            self.see_module(module.value.to_str(), call.range());
        }
    }

    fn see_import(&mut self, bound: &'a str, range: TextRange, stands_for: &str, asks_for: &str) {
        let all = self.imports.entry(bound).or_default();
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
        let names = &self.checker.names;
        let installed = names.modules.iter().map(|id| (id, Resolution::Definition));
        let missing = names
            .by_import
            .values()
            .map(|id| (id, Resolution::ImportName));
        for (&id, resolution) in installed.chain(missing) {
            if covers_module(&names.all[id], module) {
                self.send(id, range, resolution, None);
            }
        }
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
            if !self.active[rule] || (resolution == Resolution::Unknown && !target.report_unknown) {
                continue;
            }
            let found = Use {
                target,
                range,
                resolution,
                call,
            };
            self.checker.rules[rule]
                .rule
                .on_use(self.file, &found, &mut self.reporters[rule]);
        }
    }

    fn look_up(&mut self, expr: &'a Expr, call: Option<&'a ExprCall>) {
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
                    for id in self.resolver.name_is(self.open, name, &candidates) {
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
                    self.look_up_attribute(expr, attribute, candidates, call);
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
                .imported_names(&dotted)
                .filter_map(|(name, import)| {
                    let id = *names.by_import.get(&name)?;
                    self.refers_to(&dotted, import).then_some(id)
                })
                .collect();
            found.sort_unstable();
            found.dedup();
            for id in found {
                self.send(id, expr.range(), Resolution::ImportName, call);
            }
        }
    }

    /// Looks for targets among `candidates`, whose last part is the attribute's name.
    fn look_up_attribute(
        &mut self,
        expr: &'a Expr,
        attribute: &ExprAttribute,
        candidates: &[usize],
        call: Option<&'a ExprCall>,
    ) {
        let found = self.resolver.attribute_is(self.open, attribute, candidates);
        for &id in &found.targets {
            self.send(id, expr.range(), Resolution::Definition, call);
        }
        if !found.targets.is_empty() {
            return;
        }
        let unreachable = self.open.is_unreachable(&attribute.value);
        if !unreachable && !found.may_be_inherited && !self.open.is_unknown(&attribute.value) {
            return;
        }
        // ty gives code that never runs no type, but its imports still say what it means.
        let dotted = if unreachable {
            Dotted::read(expr)
        } else {
            None
        };
        for &id in candidates {
            let name = &self.checker.names.all[id];
            let resolution = if dotted
                .as_ref()
                .is_some_and(|dotted| self.is_imported(dotted, name))
            {
                Resolution::ImportName
            } else {
                Resolution::Unknown
            };
            self.send(id, expr.range(), resolution, call);
        }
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
        dotted: &'s Dotted<'a>,
    ) -> impl Iterator<Item = (String, &'s Import)> {
        let name = dotted.name();
        let imports_of = |bound: &str| self.imports.get(bound).into_iter().flatten();
        let explicit = imports_of(name)
            .map(|import| (format!("{}{}", import.stands_for, dotted.rest), import));
        let from_stars = imports_of("*")
            .map(move |star| (format!("{}.{name}{}", star.stands_for, dotted.rest), star));
        explicit.chain(from_stars)
    }

    fn is_imported(&self, dotted: &Dotted<'a>, wanted: &str) -> bool {
        self.imported_names(dotted)
            .any(|(name, import)| name == wanted && self.refers_to(dotted, import))
    }

    /// Whether a name may refer to this import, rather than to a parameter or a variable with the
    /// same name.
    fn refers_to(&self, dotted: &Dotted<'a>, import: &Import) -> bool {
        if import.is_star() {
            return self.may_come_from(dotted, import);
        }
        match self.bindings(dotted) {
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
        }
    }

    /// Whether a name may come from `star`, an import such as `from package import *` that ty
    /// could not read.
    fn may_come_from(&self, dotted: &Dotted<'a>, star: &Import) -> bool {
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
        let mut bindings: Vec<TextSize> = imports.iter().chain(others).map(Ranged::start).collect();
        bindings.sort_unstable();
        let name = dotted.root;
        star.ranges.iter().any(|&at| {
            let mut known = self.reads_from_star.borrow_mut();
            let key = (name.id.as_str(), at.start(), bindings.clone());
            let reads = known.entry(key).or_insert_with(|| {
                let never_ends = |expr: &Expr| {
                    let Expr::Call(call) = expr else { return false };
                    // In code that never runs here, ty says this of every call, so go by the name.
                    self.open.is_unreachable(expr)
                        && (!self.open.is_unreachable(&call.func) || is_exit(&call.func))
                };
                let module = &self.file.module().body;
                reads_from_star(module, &name.id, at, &bindings, &never_ends)
            });
            reads.contains(&name.start())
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
        for &rule in self.stmt_rules {
            self.checker.rules[rule]
                .rule
                .on_stmt(self.file, stmt, &mut self.reporters[rule]);
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let call = self
            .call
            .take()
            .filter(|call| std::ptr::eq(&raw const *call.func, expr));
        if !self.checker.names.all.is_empty() {
            self.look_up(expr, call);
            if let Expr::Call(call) = expr {
                self.see_import_call(call);
            }
        }
        for &rule in self.expr_rules {
            self.checker.rules[rule]
                .rule
                .on_expr(self.file, expr, &mut self.reporters[rule]);
        }
        if let Expr::Call(call) = expr {
            self.call = Some(call);
        }
        walk_expr(self, expr);
    }
}

/// Whether a selector, which is a rule, a plugin or `all`, includes the rule `id`.
pub(crate) fn picks(selector: &str, id: &str) -> bool {
    selector == "all" || selector == id || id.split('/').next() == Some(selector)
}

/// Whether a ban on `banned` covers importing `module`: the module itself or one inside it.
fn covers_module(banned: &str, module: &str) -> bool {
    module
        .strip_prefix(banned)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

#[derive(Default)]
struct ImportFinder<'a> {
    plain: Vec<&'a StmtImport>,
    from: Vec<&'a StmtImportFrom>,
}

impl<'a> Visitor<'a> for ImportFinder<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Import(import) => self.plain.push(import),
            Stmt::ImportFrom(import) => self.from.push(import),
            _ => walk_stmt(self, stmt),
        }
    }

    // Imports are statements, so there is nothing to find inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

fn build_rules(
    config: &Config,
    environment: &Environment,
    plugins: &[Box<dyn Plugin>],
) -> Result<Vec<RuleEntry>> {
    let mut entries: Vec<RuleEntry> = Vec::new();
    let mut read = BTreeSet::new();
    for plugin in plugins {
        let mut options = PluginConfig {
            plugin: plugin.name().to_string(),
            config,
            environment,
            read: BTreeSet::new(),
        };
        let rules = plugin
            .rules(&mut options)
            .with_context(|| format!("in the plugin `{}`", plugin.name()))?;
        read.append(&mut options.read);
        for rule in rules {
            let id = format!("{}/{}", plugin.name(), rule.info().name);
            if entries.iter().any(|entry| entry.id == id) {
                bail!("two rules are called `{id}`");
            }
            let settings = config.rules.get(&id).cloned().unwrap_or_default();
            entries.push(RuleEntry {
                allow_in: PathMatcher::new(&settings.allow_in)
                    .with_context(|| format!("in [rules.\"{id}\"]"))?,
                message: settings.message,
                id,
                rule,
            });
        }
    }
    for (id, settings) in &config.rules {
        if !entries.iter().any(|entry| entry.id == *id) {
            bail!("[rules.\"{id}\"] is about a rule that does not exist");
        }
        for key in settings.own.keys() {
            if !read.contains(&(id.clone(), key.clone())) {
                bail!("[rules.\"{id}\"] has no option called `{key}`");
            }
        }
    }
    Ok(entries)
}

/// Splits the rules into those that run and those that do not.
fn choose(
    config: &Config,
    override_select: &[String],
    entries: Vec<RuleEntry>,
) -> Result<(Vec<RuleEntry>, Vec<RuleEntry>)> {
    let picked =
        |selectors: &[String], id: &str| selectors.iter().any(|selector| picks(selector, id));
    let selectors = [&config.extend_select, &config.ignore]
        .into_iter()
        .chain(&config.select)
        .flatten()
        .chain(override_select);
    for selector in selectors {
        if !entries.iter().any(|entry| picks(selector, &entry.id)) {
            bail!("`{selector}` is not a rule or a plugin");
        }
    }
    Ok(entries.into_iter().partition(|entry| {
        if !override_select.is_empty() {
            return picked(override_select, &entry.id);
        }
        // Rules the user wrote run unless they are ignored: writing one is choosing it.
        let own = entry.id.starts_with("local/") || entry.id.starts_with("python/");
        let base = match &config.select {
            Some(select) => picked(select, &entry.id),
            None => entry.info().default,
        };
        (own || base || picked(&config.extend_select, &entry.id))
            && !picked(&config.ignore, &entry.id)
    }))
}
