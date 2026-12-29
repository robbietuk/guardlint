//! Where the settings and the record of an older version were stricter.
//!
//! The settings are compared by what they do to the files and rules of today, and not by their text. So a
//! pattern can be written in another way, and the settings can move to another file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::{Engine, RuleEntry};
use crate::baseline::Baseline;
use crate::before::{Before, Commit, Old};
use crate::config::{Config, PYTHON, picked};
use crate::files::{self, PathMatcher};

/// Which files the older settings cover, as far as `include` and the patterns say.
struct Scope<'a> {
    before: &'a Before,
    then: &'a Config,
    exclude: PathMatcher,
    /// `only-in` and `allow-in` of each rule that has one.
    limits: BTreeMap<&'a str, (PathMatcher, PathMatcher)>,
}

impl<'a> Scope<'a> {
    fn of(before: &'a Before, then: &'a Config) -> Self {
        // With a mistake in a pattern, nothing was checked. The other settings can still be compared.
        let matcher = |patterns: &[String]| PathMatcher::new(patterns).unwrap_or_default();
        let limits = then.rules.iter().map(|(id, options)| {
            let limits = (matcher(&options.only_in), matcher(&options.allow_in));
            (id.as_str(), limits)
        });
        Self {
            before,
            then,
            exclude: matcher(&then.exclude),
            limits: limits.collect(),
        }
    }

    /// The path that the older settings have for a file of today, unless they leave it out. The patterns may
    /// have been changed because the file moved.
    fn old_path(&self, path: &Path) -> Option<String> {
        let old = self.before.moved_from(path);
        let old = old.unwrap_or_else(|| path.to_path_buf());
        let old = self.before.within(&self.then.root, &old);
        let shown = files::display_path(&self.then.root, &old);
        (self.before.is_included(&old, self.then) && !self.exclude.matches(&shown)).then_some(shown)
    }

    fn has(&self, rule: &str, old_path: &str) -> bool {
        self.limits.get(rule).is_none_or(|(only_in, allow_in)| {
            let is_everywhere = self.then.rules[rule].only_in.is_empty();
            (is_everywhere || only_in.matches(old_path)) && !allow_in.matches(old_path)
        })
    }
}

impl Engine {
    /// How the settings and the record at `commit` were stricter than those of today: a line for each kind. `--select`
    /// has no part in it.
    pub fn loosened(&self, commit: &Commit) -> Result<Vec<String>> {
        let now = &self.config;
        let record = Baseline::path(&now.root);
        let wanted = [Some(&record), now.file.as_ref()];
        let wanted: Vec<&Path> = wanted.into_iter().flatten().map(PathBuf::as_path).collect();
        let before = Before::read(commit, &wanted)?;
        let changed = before.settings(now);
        let has_changed = |file: &PathBuf| matches!(before.at(file), Old::Text(_));
        if changed.is_none() && now.file.as_ref().is_some_and(has_changed) {
            bail!("the older settings have a mistake");
        }
        let then = changed.as_ref().unwrap_or(now);
        let ran = self.ran(then);
        // In another folder, they may be about another part of the project.
        let is_same_place = then.root == now.root;
        let scope = Scope::of(&before, then);
        let mut found = Vec::new();
        if changed.is_some() {
            let gone = ran.iter().filter(|id| !self.runs_now(id));
            let gone: Vec<String> = gone.map(|id| format!("`{id}`")).collect();
            if !gone.is_empty() {
                let verb = if gone.len() == 1 { "does" } else { "do" };
                found.push(format!("{} {verb} not run any more", gone.join(", ")));
            }
            if has_python_rules(then) && !has_python_rules(now) {
                found.push("the rules in Python do not run any more".to_string());
            }
            let refused = |id: &str| {
                let options = then.rules.get(id);
                options.is_some_and(|options| options.inline_exceptions == Some(false))
            };
            let excepts = self.entries().filter(|entry| entry.can_except);
            let excepts = excepts.filter(|entry| refused(&entry.id) && self.runs_now(&entry.id));
            found.extend(
                excepts.map(|entry| format!("`{}` takes exceptions in comments", entry.id)),
            );
            if is_same_place {
                found.extend(self.files_left_out(&scope, &ran)?);
            }
        }
        if is_same_place {
            found.extend(self.recorded_since(&scope, &ran)?);
        }
        Ok(found)
    }

    fn entries(&self) -> impl Iterator<Item = &RuleEntry> {
        self.checker.rules.iter().chain(&self.unselected)
    }

    /// Whether the settings have a rule run, whatever `--select` says.
    fn runs_now(&self, id: &str) -> bool {
        let mut entries = self.entries();
        entries.any(|entry| entry.id == id && self.config.runs(id, entry.info().default))
    }

    /// The rules that ran with older settings. Without running code, nothing says which rules in Python there were, so those of
    /// today stand for them.
    fn ran(&self, then: &Config) -> BTreeSet<String> {
        let own = own_rules(then);
        let known = self.entries().filter(|entry| {
            let id = &entry.id;
            match id.split_once('/') {
                Some(("local", _)) => false,
                Some((PYTHON, _)) => has_python_rules(then) && then.runs(id, true),
                _ => then.runs(id, entry.info().default),
            }
        });
        let known = known.map(|entry| entry.id.clone());
        known
            .chain(own.into_keys().filter(|id| then.runs(id, true)))
            .collect()
    }

    /// The files of today that the older settings cover and today's do not, for all rules or for one of them.
    fn files_left_out(&self, scope: &Scope, ran: &BTreeSet<String>) -> Result<Vec<String>> {
        let then = scope.then;
        let root = &then.root;
        let include = match &then.include[..] {
            [] => vec![PathBuf::from(".")],
            include => include.to_vec(),
        };
        let there = include.into_iter();
        let there = there.filter(|path| files::absolute(root, path).exists());
        let there: Vec<PathBuf> = there.collect();
        let covered = files::find(root, &there, &then.include, &scope.exclude)?.files;
        let still: BTreeSet<PathBuf> = self.files_of_project()?.files.into_iter().collect();
        let rules = self.entries();
        let rules = rules.filter(|entry| ran.contains(&entry.id) && self.runs_now(&entry.id));
        let rules: Vec<&RuleEntry> = rules.collect();
        let mut out = Vec::new();
        let mut out_of: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for path in covered {
            let Some(old) = scope.old_path(&path) else {
                continue;
            };
            let shown = files::display_path(root, &path);
            if !still.contains(&path) {
                out.push(shown);
                continue;
            }
            for entry in &rules {
                if scope.has(&entry.id, &old) && !entry.applies_to(&shown) {
                    out_of.entry(&entry.id).or_default().push(shown.clone());
                }
            }
        }
        let mut found = Vec::new();
        if !out.is_empty() {
            found.push(format!("no rule checks {}", some_of(&out)));
        }
        let each = out_of.into_iter();
        found.extend(each.map(|(id, paths)| format!("`{id}` does not check {}", some_of(&paths))));
        Ok(found)
    }

    /// The rules that have more violations in the record than before, in files that the older settings cover.
    ///
    /// A stricter rule may have been recorded with what it found. So only a rule that is defined as it was counts, and none
    /// in Python, whose code is not compared.
    fn recorded_since(&self, scope: &Scope, ran: &BTreeSet<String>) -> Result<Option<String>> {
        let (then, now) = (scope.then, &self.config);
        let Some(record) = Baseline::load(&now.root)? else {
            return Ok(None);
        };
        let old = match scope.before.at(&Baseline::path(&now.root)) {
            // With one that can't be read, guardlint stopped.
            Old::Text(text) => match serde_json::from_slice(text) {
                Ok(old) => old,
                Err(_) => return Ok(None),
            },
            Old::Same(path) if path.is_file() => return Ok(None),
            Old::Same(_) | Old::Folder(_) | Old::Absent => Baseline::default(),
        };
        // These decide which names can be resolved.
        if then.src != now.src || then.python != now.python {
            return Ok(None);
        }
        let (own_then, own_now) = (own_rules(then), own_rules(now));
        let is_defined_as_before = |entry: &RuleEntry| {
            let id = entry.id.as_str();
            let options = |config: &Config| {
                let options = config.rules.get(id);
                options.map(|options| (options.own.clone(), options.inline_exceptions))
            };
            let depends_on_python =
                entry.info().needs_python.is_some() || entry.info().until_python.is_some();
            !depends_on_python
                && id.split('/').next() != Some(PYTHON)
                && options(then).unwrap_or_default() == options(now).unwrap_or_default()
                && own_then.get(id) == own_now.get(id)
                && (own_now.get(id) != Some(&None) || then.layer == now.layer)
        };
        let same = self.entries().filter(|entry| ran.contains(&entry.id));
        let same = same.filter(|entry| is_defined_as_before(entry));
        let same: BTreeSet<&str> = same.map(|entry| entry.id.as_str()).collect();
        let is_covered = |path: &str, rule: &str| {
            let old = scope.old_path(&files::absolute(&now.root, Path::new(path)));
            old.is_some_and(|old| scope.has(rule, &old))
        };
        let old = old.by_rule(|_, _| true);
        let record = record.by_rule(|path, rule| same.contains(rule) && is_covered(path, rule));
        let more: Vec<String> = record
            .into_iter()
            .filter_map(|(rule, count)| {
                let more = count.saturating_sub(old.get(rule).copied().unwrap_or(0));
                (more > 0).then(|| format!("{more} of `{rule}`"))
            })
            .collect();
        Ok((!more.is_empty())
            .then(|| format!("the record has more violations: {}", more.join(", "))))
    }
}

/// The rules that are written in the settings themselves, each with its table. A layer has none here.
fn own_rules(config: &Config) -> BTreeMap<String, Option<&toml::Table>> {
    let tables = config.sections.values().filter_map(toml::Value::as_array);
    let tables = tables.flatten().filter_map(toml::Value::as_table);
    let tables = tables.filter_map(|table| {
        let id = table.get("id")?.as_str()?;
        Some((format!("local/{id}"), Some(table)))
    });
    let layers = config.layer.iter();
    let layers = layers.filter(|layer| config.layer.iter().any(|other| layer.refuses(other)));
    tables
        .chain(layers.map(|layer| (layer.rule_id(), None)))
        .collect()
}

fn has_python_rules(config: &Config) -> bool {
    config.sections.contains_key("python-plugins") && !picked(&config.ignore, PYTHON)
}

/// As in `3 files that the older settings cover, such as a.py`.
fn some_of(paths: &[String]) -> String {
    match paths {
        [only] => format!("{only}, which the older settings cover"),
        _ => format!(
            "{} files that the older settings cover, such as {}",
            paths.len(),
            paths[0]
        ),
    }
}
