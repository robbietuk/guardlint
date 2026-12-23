use std::path::PathBuf;

use anyhow::Result;

use crate::engine::{Engine, Job};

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
        for (index, entry) in self.rules().iter().enumerate() {
            if entry.info().bad.is_empty() {
                report.untested.push(entry.id.clone());
            }
            let info = entry.info();
            let bad = info.bad.iter().map(|snippet| (snippet, true));
            let good = info.good.iter().map(|snippet| (snippet, false));
            for (snippet, is_bad) in bad.chain(good) {
                let path: PathBuf = base.join(format!("example_{}.py", jobs.len()));
                std::fs::write(&path, snippet)?;
                jobs.push(Job {
                    path,
                    only: Some(index),
                });
                cases.push((entry.id.clone(), snippet, is_bad));
            }
        }
        report.checked = jobs.len();
        let found = self.run(&jobs)?;
        for (index, (rule, snippet, is_bad)) in cases.into_iter().enumerate() {
            let mine: Vec<_> = found.findings_of(index).collect();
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
}
