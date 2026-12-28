use std::path::Path;

use anyhow::{Context, Result};

use crate::engine::{Engine, Job, Report};
use crate::finding::Finding;

/// The line between the code before and after a change, in a snippet of a rule that compares the two.
pub const CHANGE: &str = "# --- after the change ---\n";

/// Both versions in such a snippet.
pub fn before_and_after(snippet: &str) -> Option<(&str, &str)> {
    snippet.split_once(CHANGE)
}

/// A snippet that did not behave as its rule promised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleFailure {
    pub rule: String,
    pub snippet: String,
    pub problem: String,
}

#[derive(Debug, Default)]
pub struct ExampleReport {
    /// How many snippets were run.
    pub checked: usize,
    pub failures: Vec<ExampleFailure>,
    /// Rules without a bad snippet, so nothing shows that they work.
    pub untested: Vec<String>,
}

impl Engine {
    /// Runs every selected rule on its own snippets.
    ///
    /// Each snippet becomes a file that only its own rule sees. Path exceptions do not apply.
    pub fn test_examples(&self) -> Result<ExampleReport> {
        let folder = tempfile::tempdir()?;
        let base = folder.path().canonicalize()?;
        let mut report = ExampleReport::default();
        let mut jobs = Vec::new();
        let mut cases = Vec::new();
        // Each compares two versions of a project of its own.
        let mut changes = Vec::new();
        for (index, entry) in self.rules().iter().enumerate() {
            let info = entry.info();
            if info.bad.is_empty() {
                report.untested.push(entry.id.clone());
            }
            let bad = info.bad.iter().map(|snippet| (snippet, true));
            let good = info.good.iter().map(|snippet| (snippet, false));
            for (snippet, is_bad) in bad.chain(good) {
                if entry.compares() {
                    let found = self.test_change(index, (changes.len(), snippet), &base)?;
                    changes.push((entry.id.clone(), snippet, is_bad, found));
                    continue;
                }
                let path = base.join(format!("example_{}.py", jobs.len()));
                std::fs::write(&path, snippet)?;
                jobs.push(Job {
                    path,
                    only: Some(vec![index]),
                });
                cases.push((entry.id.clone(), snippet, is_bad));
            }
        }
        report.checked = jobs.len() + changes.len();
        let found = self.run(&jobs, None)?;
        let cases = cases.into_iter().enumerate();
        let cases = cases.map(|(index, (rule, snippet, is_bad))| {
            (rule, snippet, is_bad, found.findings_of(index).collect())
        });
        let changes = changes.iter().map(|(rule, snippet, is_bad, found)| {
            (rule.clone(), *snippet, *is_bad, found.findings().collect())
        });
        for (rule, snippet, is_bad, mine) in cases.chain(changes) {
            let mine: Vec<&Finding> = mine;
            let broken = mine.iter().find(|finding| finding.rule != rule);
            let problem = if let Some(finding) = broken {
                finding.message.clone()
            } else if is_bad && mine.is_empty() {
                "this bad example was not flagged".to_string()
            } else if !is_bad && !mine.is_empty() {
                format!(
                    "this good example was flagged on line {}",
                    mine[0].span.line
                )
            } else {
                continue;
            };
            report.failures.push(ExampleFailure {
                rule,
                snippet: snippet.clone(),
                problem,
            });
        }
        Ok(report)
    }

    fn test_change(
        &self,
        rule: usize,
        (number, snippet): (usize, &str),
        folder: &Path,
    ) -> Result<Report> {
        let (before, after) = before_and_after(snippet).with_context(|| {
            format!(
                "this snippet has no line `{}`:\n{snippet}",
                CHANGE.trim_end()
            )
        })?;
        let job = |name: &str, text: &str| -> Result<Job> {
            let path = folder.join(name);
            std::fs::write(&path, text)?;
            Ok(Job {
                path,
                only: Some(vec![rule]),
            })
        };
        // What is known about a file is kept, so each has a name of its own.
        let now = job(&format!("after_{number}.py"), after)?;
        let older = self.read_older(job(&format!("before_{number}.py"), before)?, &now.path)?;
        self.run(&[now], Some(&older))
    }
}
