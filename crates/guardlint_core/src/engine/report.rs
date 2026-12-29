//! What a run found.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{RuleEntry, UNREADABLE};
use crate::finding::Finding;

/// Rules by id, each with a note for the user if there is something to say.
pub(super) type Missed = BTreeMap<String, Option<String>>;

/// What a run found.
#[derive(Debug, Default)]
pub struct Report {
    /// The files that were checked, relative to the project root.
    pub paths: Vec<String>,
    /// Whether this was a run on the whole project.
    pub(crate) is_whole: bool,
    /// The rules that matched something, also when an exception covers it.
    pub(crate) matched: BTreeSet<String>,
    /// The rules that met what they are about. See [`crate::Rule::is_about`].
    pub(crate) met: BTreeSet<String>,
    /// Every inline exception that names a rule and gives a reason.
    pub exceptions: Vec<Exception>,
    /// Things the user should know that are not findings.
    pub notes: Vec<String>,
    /// The rules that compare files and could not read all of them, so that they may have missed something
    /// in any file. With a note about the files that no finding names, which is in `notes` too.
    pub missed: Missed,
    pub(super) findings: Vec<Vec<Finding>>,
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
    /// What the rule [is about](crate::Rule::is_about), if none of the files has that.
    pub fn never_met<'a>(&self, rule: &'a RuleEntry) -> Option<&'a str> {
        rule.rule
            .is_about()
            .filter(|_| !self.met.contains(&rule.id))
    }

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
