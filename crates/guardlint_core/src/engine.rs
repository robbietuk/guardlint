use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use ruff_python_parser::parse_parenthesized_expression_range;
use serde::Serialize;

use crate::ast::visitor::{Visitor, walk_expr, walk_stmt, walk_type_param};
use crate::ast::{
    Expr, ExprAttribute, ExprCall, ExprStringLiteral, ExprSubscript, Stmt, StmtImport,
    StmtImportFrom, TypeParam,
};
use crate::config::{Config, Environment, PluginConfig};
use crate::context::{FileContext, Reporter};
use crate::files::{self, PathMatcher};
use crate::finding::{Finding, Span};
use crate::ignores::{self, Ignore};
use crate::rule::{Deferred, Plugin, Resolution, Rule, RuleInfo, Target, Use};
use crate::semantic::{
    Brackets, FileTypeSource, OpenFile, Project, Resolver, TargetKind, find_environment,
};
use crate::{Ranged, TextRange, TextSize};

/// ty recurses deeply on some code, so worker threads get more than the default stack.
const STACK_SIZE: usize = 16 * 1024 * 1024;

/// Types in quotes are shorter than this many bytes, give or take a very rare one.
const LONG_STRING: usize = 2000;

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
    by_import: Vec<usize>,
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
            match kind {
                TargetKind::Symbol(_) => {
                    let name = &self.all[id];
                    let last = name.rsplit('.').next().unwrap_or(name).to_string();
                    self.symbols.entry(last).or_default().push(id);
                    self.all_symbols.push(id);
                }
                TargetKind::Module => self.modules.push(id),
                TargetKind::ImportName => self.by_import.push(id),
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
            .iter()
            .filter_map(|&id| names.all[id].split('.').next())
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
        let file = FileContext::new(
            &result.path,
            source,
            parsed.syntax(),
            open.tokens(),
            open.lines.clone(),
            &open,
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
            aliases: Rc::default(),
            imports: Rc::default(),
            call: None,
            in_type: false,
            unread: None,
        };
        walk.read_imports();
        walk.visit_body(&file.module().body);

        for &rule in &result.active {
            self.rules[rule].rule.on_file(&file, &mut reporters[rule]);
        }
        for (rule, reporter) in reporters.into_iter().enumerate() {
            for (range, message) in reporter.findings {
                result.found.push((rule, file.span(range), message));
            }
            for (range, payload) in reporter.deferred {
                result.deferred.push((rule, file.span(range), payload));
            }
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
                results[files[decision.item]]
                    .found
                    .push((rule, span, decision.message));
            }
        }
        Ok(())
    }

    /// Applies inline exceptions and turns what is left into findings.
    fn settle(&self, result: FileResult, known: &BTreeSet<&str>) -> Vec<Finding> {
        let mut used = vec![BTreeSet::new(); result.ignores.len()];
        let mut findings = result.problems;
        for (rule, span, message) in result.found {
            let entry = &self.rules[rule];
            let mut ignored = false;
            for (index, ignore) in result.ignores.iter().enumerate() {
                if ignore.covers(&entry.id, &span, &result.long_strings) {
                    used[index].insert(entry.id.as_str());
                    ignored = true;
                }
            }
            if !ignored {
                findings.push(Finding {
                    path: result.path.clone(),
                    span,
                    rule: entry.id.clone(),
                    message,
                    help: entry.help().to_string(),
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

/// What reading one file produced, before exceptions are applied.
#[derive(Default)]
struct FileResult {
    path: String,
    active: Vec<usize>,
    found: Vec<(usize, Span, String)>,
    deferred: Vec<(usize, Span, serde_json::Value)>,
    ignores: Vec<Ignore>,
    long_strings: Vec<(usize, usize)>,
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
        });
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
    /// What each imported name stands for, for code and packages that ty can't resolve. There
    /// can be several, as in `try: import ujson as json`, `except ImportError: import json`.
    imports: Rc<HashMap<&'a str, Vec<String>>>,
    /// The call being visited, until its function has been looked at.
    call: Option<&'a ExprCall>,
    /// Whether a string here is a type in quotes, going by the syntax alone.
    in_type: bool,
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
                let (bound, stands_for) = if let Some(name) = &alias.asname {
                    (name.as_str(), full)
                } else {
                    let first = full.split('.').next().unwrap_or(full);
                    (first, first)
                };
                self.see_import(bound, stands_for.to_string());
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
                    self.see_import(bound, full);
                }
                if symbol == "*" || names.all_symbols.is_empty() {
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
    }

    fn see_import(&mut self, bound: &'a str, stands_for: String) {
        let all = Rc::make_mut(&mut self.imports).entry(bound).or_default();
        if !all.contains(&stands_for) {
            all.push(stands_for);
        }
    }

    fn see_module(&mut self, module: &str, range: TextRange) {
        let names = &self.checker.names;
        for (ids, resolution) in [
            (&names.modules, Resolution::Definition),
            (&names.by_import, Resolution::ImportName),
        ] {
            for &id in ids {
                if covers_module(&names.all[id], module) {
                    self.send(id, range, resolution, None);
                }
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
        if let Some(unread) = self.unread {
            self.look_up_unread(expr, unread);
            return;
        }
        let names = &self.checker.names;
        match expr {
            Expr::Name(name) if name.ctx.is_load() => {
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
            }
            Expr::Attribute(attribute) if attribute.ctx.is_load() => {
                if let Some(candidates) = names.symbols.get(attribute.attr.as_str()) {
                    self.look_up_attribute(expr, attribute, candidates, call);
                }
            }
            _ => return,
        }
        if !names.by_import.is_empty() {
            let imported = self.imported_names(expr);
            for &id in &names.by_import {
                if imported.contains(&names.all[id]) {
                    self.send(id, expr.range(), Resolution::ImportName, call);
                }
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
        self.imported_names(annotation).iter().any(|name| {
            name.rsplit_once('.')
                .is_some_and(|(module, last)| is_typing(module) && last == "TypeAlias")
        })
    }

    /// Looks inside a string if it may be a type that names a target.
    #[inline(never)]
    fn look_in_string(&mut self, string: &ExprStringLiteral) {
        let text = string.value.to_str();
        // Asking ty is slow, so first rule out what needs no types: most strings are text.
        if !self.may_name_target(text) {
            return;
        }
        // A quoted `*args: "*tuple[int, ...]"` is not an expression on its own.
        let text = text.trim();
        let text = text.strip_prefix('*').unwrap_or(text);
        let parse =
            || parse_parenthesized_expression_range(text, TextRange::up_to(TextSize::of(text)));
        // The parser runs out of stack on data like `((((`, so ty has to say that it is code first.
        if text.len() <= LONG_STRING && parse().is_err() {
            return;
        }
        if self.unread.is_none()
            && let Some((inside, open)) = self.open.enter_type(string)
        {
            let file = FileContext::new(
                self.file.path(),
                self.file.source(),
                self.file.module(),
                self.file.tokens(),
                open.lines.clone(),
                &open,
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
        let imported = self.imported_names(expr);
        let by_import = |ids: &[usize]| -> Vec<usize> {
            ids.iter()
                .copied()
                .filter(|&id| imported.contains(&names.all[id]))
                .collect()
        };
        let found = match expr {
            Expr::Name(name) => {
                self.resolver
                    .name_in_string_is(self.open, name, unread.string, &names.all_symbols)
            }
            Expr::Attribute(_) => by_import(&names.all_symbols),
            _ => return,
        };
        for (ids, resolution) in [
            (found, Resolution::Definition),
            (by_import(&names.by_import), Resolution::ImportName),
        ] {
            for id in ids {
                if unread.sent.borrow_mut().insert(id) {
                    self.send(id, unread.string.range(), resolution, None);
                }
            }
        }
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
        self.imports
            .get(first.id.as_str())?
            .iter()
            .find(|name| name.starts_with("typing"))?;
        self.imported_names(&call.func).iter().find_map(|name| {
            let (module, function) = name.rsplit_once('.')?;
            TYPES_IN_CALLS
                .iter()
                .find(|call| is_typing(module) && call.function == function)
        })
    }

    /// What the brackets hold, or `None` when nothing in them could be a target in quotes.
    #[inline(never)]
    fn brackets(&self, subscript: &ExprSubscript) -> Option<Brackets> {
        // What ty did not read has no place of its own in the file, and ty knows nothing about it.
        let unread = self.unread.is_some();
        if !unread {
            let text = self.file.text(&*subscript.slice);
            if !text.contains(['"', '\'']) || !self.may_name_target(text) {
                return None;
            }
        }
        for name in self.imported_names(&subscript.value) {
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
            imports: self.imports.clone(),
            call: None,
            in_type: true,
            unread,
        }
    }

    /// Whether any word in a string could lead to a target.
    fn may_name_target(&self, text: &str) -> bool {
        let names = &self.checker.names;
        // Python reads some other letters as plain ones, so only plain text can be ruled out.
        !text.is_ascii()
            || text
                .split(|letter: char| letter != '_' && !letter.is_ascii_alphanumeric())
                .any(|word| {
                    names.symbols.contains_key(word)
                        || self.aliases.contains_key(word)
                        || (!names.by_import.is_empty() && self.imports.contains_key(word))
                })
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
        for &id in &found {
            self.send(id, expr.range(), Resolution::Definition, call);
        }
        if !found.is_empty() {
            return;
        }
        let unreachable = self.open.is_unreachable(&attribute.value);
        if !unreachable && !self.open.is_unknown(&attribute.value) {
            return;
        }
        // ty gives code that never runs no type, but its imports still say what it means.
        let imported = if unreachable {
            self.imported_names(expr)
        } else {
            Vec::new()
        };
        for &id in candidates {
            let resolution = if imported.contains(&self.checker.names.all[id]) {
                Resolution::ImportName
            } else {
                Resolution::Unknown
            };
            self.send(id, expr.range(), resolution, call);
        }
    }

    /// What `rq.get` can stand for after `import requests as rq`, going by imports alone.
    fn imported_names(&self, expr: &Expr) -> Vec<String> {
        match expr {
            Expr::Name(name) => self
                .imports
                .get(name.id.as_str())
                .cloned()
                .unwrap_or_default(),
            Expr::Attribute(attribute) => {
                let mut names = self.imported_names(&attribute.value);
                for name in &mut names {
                    name.push('.');
                    name.push_str(attribute.attr.as_str());
                }
                names
            }
            _ => Vec::new(),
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
        match stmt {
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(params) = &class.type_params {
                    self.visit_type_params(params);
                }
                for base in class.bases() {
                    self.visit_type(base);
                }
                for keyword in class.keywords() {
                    self.visit_keyword(keyword);
                }
                self.visit_body(&class.body);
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
            if let Expr::StringLiteral(string) = expr {
                self.look_in_string(string);
            }
        }
        self.run_rules(expr);
        if let Expr::Call(call) = expr {
            self.call = Some(call);
        }
        self.walk_inside(expr);
    }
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
    let picks = |selector: &String, id: &str| {
        selector == "all" || selector == id || id.split('/').next() == Some(selector)
    };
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
