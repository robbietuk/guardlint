//! Building the rules from the settings, and choosing those that run.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};

use super::ASK;
use crate::ast::PythonVersion;
use crate::config::{Config, Environment, PluginConfig, is_own, picked, picks};
use crate::files::PathMatcher;
use crate::rule::{Plugin, Rule, RuleInfo};

/// A rule with its settings.
pub struct RuleEntry {
    /// `plugin/rule`.
    pub id: String,
    pub(super) rule: Box<dyn Rule>,
    pub(super) only_in: Option<PathMatcher>,
    pub(super) allow_in: PathMatcher,
    pub(super) can_except: bool,
    pub(super) message: Option<String>,
    /// How to import and call what the rule names as [`Rule::replacement`].
    pub(super) replacement: Option<String>,
}

impl RuleEntry {
    pub fn info(&self) -> &RuleInfo {
        self.rule.info()
    }

    /// Whether the project wrote it itself.
    pub fn is_own(&self) -> bool {
        is_own(&self.id)
    }

    /// See [`Rule::compares_versions`].
    pub fn compares_versions(&self) -> bool {
        self.rule.compares_versions()
    }

    pub(crate) fn compares_files(&self) -> bool {
        self.rule.compares_files()
    }

    pub(super) fn applies_to(&self, path: &str) -> bool {
        self.is_about(path) && !self.allow_in.matches(path)
    }

    /// Whether `only-in` has the file, whatever `allow-in` says.
    pub(super) fn is_about(&self, path: &str) -> bool {
        self.only_in.as_ref().is_none_or(|only| only.matches(path))
    }

    pub(super) fn help(&self) -> String {
        let help = self.message.as_deref().unwrap_or(&self.rule.info().help);
        let help = self.replacement.as_ref().map_or_else(
            || help.to_string(),
            |shown| format!("{}\nThe replacement: {shown}", help.trim_end()),
        );
        if self.can_except {
            return help;
        }
        format!(
            "{}\nThis rule takes no exceptions in comments. {ASK}",
            help.trim_end()
        )
    }
}

/// The rules that guardlint no longer has, by id, and what to use instead.
pub(super) struct Removed(pub(super) BTreeMap<String, &'static str>);

impl Removed {
    pub(super) fn of(plugins: &[Box<dyn Plugin>]) -> Self {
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

pub(super) fn build_rules(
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
                replacement: None,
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
pub(super) fn choose(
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
pub(super) fn split_by_python(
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
pub(super) fn note_too_new(rules: &[RuleEntry], python: Option<PythonVersion>) -> Option<String> {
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
pub(super) fn split_off_settled(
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
pub(super) fn note_settled(rules: &[RuleEntry], python: Option<PythonVersion>) -> Option<String> {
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
pub(super) fn note_unclear(rules: &[RuleEntry], required: Option<&str>) -> Option<String> {
    let required = required?;
    rules
        .iter()
        .find(|entry| entry.info().needs_python.is_some())?;
    Some(format!(
        "`requires-python` is \"{required}\", which does not say which Python is the oldest, so rules \
         that need a newer one run anyway. Set `target-version`."
    ))
}
