//! Recorded violations, so that a project with old problems can start using a rule today.
//!
//! The file holds a count for each file and rule. Positions would change with every edit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::finding::Finding;

const FILE: &str = "guardlint-baseline.json";

type Counts = BTreeMap<String, BTreeMap<String, usize>>;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    /// By file, then by rule.
    counts: Counts,
}

/// What is left after recorded violations are taken out.
#[derive(Debug, Default)]
pub struct Compared {
    pub new: Vec<Finding>,
    /// How many findings were recorded before.
    pub recorded: usize,
    /// Whether some recorded violations are gone, so the record can shrink.
    pub can_shrink: bool,
}

impl Baseline {
    pub fn path(root: &Path) -> PathBuf {
        root.join(FILE)
    }

    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = Self::path(root);
        if !path.is_file() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)?;
        serde_json::from_str(&text)
            .map(Some)
            .with_context(|| format!("could not read {}", path.display()))
    }

    /// Counts findings. Problems with guardlint's own comments and unreadable files are left
    /// out, because recording those would hide whatever else is in the file.
    pub fn of<'a>(findings: impl IntoIterator<Item = &'a Finding>) -> Self {
        let mut counts = Counts::new();
        for finding in findings {
            if !finding.rule.starts_with("guardlint/") {
                *counts
                    .entry(finding.path.clone())
                    .or_default()
                    .entry(finding.rule.clone())
                    .or_default() += 1;
            }
        }
        Self { counts }
    }

    pub fn total(&self) -> usize {
        self.counts.values().flat_map(BTreeMap::values).sum()
    }

    /// Writes the record. Unless `allow_more`, no count may be higher than in `old`, so that
    /// new violations can't be hidden by recording them.
    pub fn save(&self, root: &Path, old: Option<&Self>, allow_more: bool) -> Result<()> {
        if let Some(old) = old
            && !allow_more
        {
            let mut grown = Vec::new();
            for (path, rules) in &self.counts {
                for (rule, &count) in rules {
                    let before = old.count(path, rule);
                    if count > before {
                        grown.push(format!("  {path}: {rule}: {before} recorded, {count} now"));
                    }
                }
            }
            if !grown.is_empty() {
                bail!(
                    "there are new violations, and the record may only shrink:\n{}\n\
                     Fix them, or use --allow-more if they really should be recorded.",
                    grown.join("\n")
                );
            }
        }
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        std::fs::write(Self::path(root), text)?;
        Ok(())
    }

    fn count(&self, path: &str, rule: &str) -> usize {
        self.counts
            .get(path)
            .and_then(|rules| rules.get(rule))
            .copied()
            .unwrap_or(0)
    }

    /// Takes out recorded violations. When a file has more than were recorded, all of that
    /// rule's findings in the file are kept, since nothing says which one is new.
    pub fn compare(&self, findings: Vec<Finding>) -> Compared {
        let now = Self::of(&findings);
        let mut result = Compared::default();
        for finding in findings {
            let recorded = self.count(&finding.path, &finding.rule);
            if recorded > 0 && now.count(&finding.path, &finding.rule) <= recorded {
                result.recorded += 1;
            } else {
                result.new.push(finding);
            }
        }
        result.can_shrink = now.counts.iter().any(|(path, rules)| {
            rules
                .iter()
                .any(|(rule, &count)| count < self.count(path, rule))
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::Span;

    fn findings(count: usize) -> Vec<Finding> {
        (1..=count)
            .map(|line| Finding {
                path: "a.py".into(),
                span: Span {
                    line,
                    column: 1,
                    end_line: line,
                    end_column: 2,
                },
                rule: "x/y".into(),
                message: String::new(),
                help: String::new(),
            })
            .collect()
    }

    #[test]
    fn hides_recorded_violations_until_there_are_more() {
        let baseline = Baseline::of(&findings(2));
        assert_eq!(baseline.total(), 2);
        for (count, new, recorded, can_shrink) in [
            (0, 0, 0, false),
            (1, 0, 1, true),
            (2, 0, 2, false),
            (3, 3, 0, false),
        ] {
            let compared = baseline.compare(findings(count));
            assert_eq!(
                (compared.new.len(), compared.recorded, compared.can_shrink),
                (new, recorded, can_shrink),
                "{count} findings"
            );
        }
    }
}
