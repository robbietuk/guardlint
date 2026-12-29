use std::path::{Component, Path};

use anyhow::{Context, Result, bail};

use crate::engine::{Engine, Job, Report};
use crate::finding::Finding;

/// Starts each file in an example of a rule that compares files.
const FILE: &str = "# file: ";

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
    /// Each snippet becomes a file that only its own rule sees, or a project of its own for a rule that
    /// compares files. Path exceptions do not apply.
    pub fn test_examples(&self) -> Result<ExampleReport> {
        let folder = tempfile::tempdir()?;
        let base = folder.path().canonicalize()?;
        let mut report = ExampleReport::default();
        let mut jobs = Vec::new();
        let mut cases = Vec::new();
        for (index, entry) in self.rules().iter().enumerate() {
            let info = entry.info();
            if info.bad.is_empty() {
                report.untested.push(entry.id.clone());
            }
            let bad = info.bad.iter().map(|snippet| (snippet, true));
            let good = info.good.iter().map(|snippet| (snippet, false));
            for (snippet, is_bad) in bad.chain(good) {
                report.checked += 1;
                if entry.compares_versions() {
                    let found = self
                        .test_change(index, (report.checked, snippet), &base)
                        .with_context(|| format!("in an example of `{}`", entry.id))?;
                    let found: Vec<_> = found.findings().collect();
                    report.add(&entry.id, snippet, is_bad, &found);
                    continue;
                }
                if entry.compares_files() {
                    let found = self
                        .run_project(index, snippet)
                        .with_context(|| format!("in an example of `{}`", entry.id))?;
                    let found: Vec<_> = found.iter().collect();
                    report.add(&entry.id, snippet, is_bad, &found);
                    continue;
                }
                let path = base.join(format!("example_{}.py", jobs.len()));
                std::fs::write(&path, snippet)?;
                jobs.push(Job::alone(path, vec![index]));
                cases.push((&entry.id, snippet, is_bad));
            }
        }
        let found = self.run(&jobs, None)?;
        for (index, (rule, snippet, is_bad)) in cases.into_iter().enumerate() {
            let mine: Vec<_> = found.findings_of(index).collect();
            report.add(rule, snippet, is_bad, &mine);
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
            Ok(Job::alone(path, vec![rule]))
        };
        // What is known about a file is kept, so each has a name of its own.
        let now = job(&format!("after_{number}.py"), after)?;
        let older = self.read_older(job(&format!("before_{number}.py"), before)?, &now.path)?;
        self.run(&[now], Some(&older))
    }

    /// Runs a rule on an example that is a project of its own.
    fn run_project(&self, rule: usize, snippet: &str) -> Result<Vec<Finding>> {
        let folder = tempfile::tempdir()?;
        let base = folder.path().canonicalize()?;
        let mut paths = Vec::new();
        for (name, text) in files_in(snippet)? {
            let path = base.join(name);
            if path.exists() {
                bail!("`{name}` is there twice");
            }
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(&path, text)?;
            paths.push(path);
        }
        Ok(self.run_alone(rule, &base, paths)?.into_findings())
    }
}

impl ExampleReport {
    /// Compares what was found in an example with what its rule promised.
    fn add(&mut self, rule: &str, snippet: &str, is_bad: bool, found: &[&Finding]) {
        let broken = found.iter().find(|finding| finding.rule != rule);
        let problem = if let Some(finding) = broken {
            finding.message.clone()
        } else if is_bad && found.is_empty() {
            "this bad example was not flagged".to_string()
        } else if !is_bad && !found.is_empty() {
            let place = if snippet.lines().any(|line| line.starts_with(FILE)) {
                format!(" of {}", found[0].path)
            } else {
                String::new()
            };
            format!(
                "this good example was flagged on line {}{place}",
                found[0].span.line
            )
        } else {
            return;
        };
        self.failures.push(ExampleFailure {
            rule: rule.to_string(),
            snippet: snippet.to_string(),
            problem,
        });
    }
}

/// The name and text of each file in an example. Without a line that starts one, it is a single file.
fn files_in(snippet: &str) -> Result<Vec<(&str, String)>> {
    let mut files: Vec<(&str, String)> = Vec::new();
    for line in snippet.split_inclusive('\n') {
        if let Some(name) = line.strip_prefix(FILE) {
            let name = name.trim();
            let is_inside = |part| matches!(part, Component::Normal(_));
            if name.is_empty() || !Path::new(name).components().all(is_inside) {
                bail!("`{name}` is not the path of a file inside a project");
            }
            files.push((name, String::new()));
        } else if let Some((_, text)) = files.last_mut() {
            text.push_str(line);
        } else {
            files.push(("example.py", line.to_string()));
        }
    }
    Ok(files)
}
