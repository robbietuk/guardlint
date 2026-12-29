//! What a change to the settings and the record keeps guardlint from reporting.
//!
//! The settings are compared by what they do to the files and rules of today, and not by their text. So a
//! pattern can be written in another way, and the settings can move to another file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::{Engine, RuleEntry};
use crate::baseline::Baseline;
use crate::before::{Before, Commit, Old};
use crate::config::{Config, PYTHON, picked};
use crate::files::{self, PathMatcher};

/// Where a rule applied.
struct Scope {
    only_in: Option<PathMatcher>,
    allow_in: PathMatcher,
}

impl Engine {
    /// What guardlint would report with the settings and the record at `commit`, and doesn't with those of today: a line for each
    /// kind. `--select` has no part in it.
    pub fn loosened(&self, commit: &Commit) -> Result<Vec<String>> {
        let now = &self.config;
        let record = Baseline::path(&now.root);
        let wanted = [Some(&record), now.file.as_ref()];
        let wanted: Vec<&Path> = wanted.into_iter().flatten().map(PathBuf::as_path).collect();
        let before = Before::read(commit, &wanted)?;
        let changed = before.settings(now);
        let then = changed.as_ref().unwrap_or(now);
        let ran = self.ran(then);
        let mut found = Vec::new();
        if changed.is_some() {
            let gone: Vec<String> = ran
                .iter()
                .filter(|id| !self.runs_now(id))
                .cloned()
                .collect();
            if !gone.is_empty() {
                let verb = if gone.len() == 1 { "does" } else { "do" };
                found.push(format!("{} {verb} not run any more", quoted(&gone)));
            }
            if has_python_rules(then) && !has_python_rules(now) {
                found.push("the rules in Python do not run any more".to_string());
            }
            found.extend(self.names_taken_out(then));
            let refused = |id: &str| {
                let options = then.rules.get(id);
                options.is_some_and(|options| options.inline_exceptions == Some(false))
            };
            let excepts = self.entries().filter(|entry| entry.can_except);
            let excepts = excepts.filter(|entry| refused(&entry.id) && self.runs_now(&entry.id));
            found.extend(
                excepts.map(|entry| format!("`{}` takes exceptions in comments", entry.id)),
            );
            found.extend(self.files_left_out(&before, then, &ran)?);
        }
        found.extend(self.recorded_since(&before, then, &ran)?);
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

    /// The names that a ban had and lost.
    fn names_taken_out(&self, then: &Config) -> Vec<String> {
        let now = own_rules(&self.config);
        let names = |rule: Option<&toml::Table>| -> Vec<String> {
            let names = rule.and_then(|rule| rule.get("names")?.as_array());
            let names = names.into_iter().flatten().filter_map(toml::Value::as_str);
            names.map(str::to_string).collect()
        };
        let mut found = Vec::new();
        for (id, old) in own_rules(then) {
            if !then.runs(&id, true) || !self.runs_now(&id) {
                continue;
            }
            let left = names(now.get(&id).copied().flatten());
            let mut gone = names(old);
            gone.retain(|name| !left.contains(name));
            if !gone.is_empty() {
                found.push(format!(
                    "`{id}` does not look for {} any more",
                    quoted(&gone)
                ));
            }
        }
        found
    }

    /// The files of today that older settings had checked, by all rules or by one of them.
    fn files_left_out(
        &self,
        before: &Before,
        then: &Config,
        ran: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        // With a mistake in a pattern, nothing was checked. The other settings can still be compared.
        let matcher = |patterns: &[String]| PathMatcher::new(patterns).unwrap_or_default();
        let exclude = matcher(&then.exclude);
        let include = if then.include.is_empty() {
            vec![PathBuf::from(".")]
        } else {
            then.include.clone()
        };
        let include: Vec<PathBuf> = include
            .into_iter()
            .filter(|path| files::absolute(&then.root, path).exists())
            .collect();
        let checked = files::find(&then.root, &include, &then.include, &exclude)?.files;
        let still: BTreeSet<PathBuf> = self.files_of_project()?.files.into_iter().collect();
        let limited: Vec<(&RuleEntry, Scope)> = self
            .entries()
            .filter(|entry| ran.contains(&entry.id) && self.runs_now(&entry.id))
            .map(|entry| {
                let options = then.rules.get(&entry.id).cloned().unwrap_or_default();
                let scope = Scope {
                    only_in: (!options.only_in.is_empty()).then(|| matcher(&options.only_in)),
                    allow_in: matcher(&options.allow_in),
                };
                (entry, scope)
            })
            .collect();
        let mut out = Vec::new();
        let mut out_of: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for path in checked {
            let shown = files::display_path(&self.config.root, &path);
            // The patterns may have been changed because the file moved.
            let old = before.moved_from(&path).unwrap_or_else(|| path.clone());
            let old = files::display_path(&then.root, &before.within(&then.root, &old));
            if exclude.matches(&old) {
                continue;
            }
            if !still.contains(&path) {
                out.push(shown);
                continue;
            }
            for (entry, scope) in &limited {
                let is_inside = scope.only_in.as_ref().is_none_or(|only| only.matches(&old));
                if is_inside && !scope.allow_in.matches(&old) && !entry.applies_to(&shown) {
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

    /// The rules that have more violations in the record than before. One that did not run before may have
    /// been added with what it found.
    fn recorded_since(
        &self,
        before: &Before,
        then: &Config,
        ran: &BTreeSet<String>,
    ) -> Result<Option<String>> {
        let Some(now) = Baseline::load(&self.config.root)? else {
            return Ok(None);
        };
        let old = match before.at(&Baseline::path(&then.root)) {
            // With one that can't be read, guardlint stopped.
            Old::Text(text) => match serde_json::from_slice(text) {
                Ok(old) => old,
                Err(_) => return Ok(None),
            },
            Old::Same(path) if path.is_file() => return Ok(None),
            Old::Same(_) | Old::Folder(_) | Old::Absent => Baseline::default(),
        };
        let old = old.by_rule();
        let more: Vec<String> = now
            .by_rule()
            .into_iter()
            .filter(|(rule, _)| ran.contains(*rule))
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

fn quoted(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    names.join(", ")
}

/// As in `3 files that it did, such as a.py`.
fn some_of(paths: &[String]) -> String {
    match paths {
        [only] => format!("{only}, as it did before"),
        _ => format!(
            "{} files that it did before, such as {}",
            paths.len(),
            paths[0]
        ),
    }
}
