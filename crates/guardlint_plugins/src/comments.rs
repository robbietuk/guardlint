//! Comments that announce unfinished or leftover work.

use anyhow::Result;
use guardlint_core::ast::token::TokenKind;
use guardlint_core::{FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo};
use regex::Regex;

use crate::describe;

pub struct Comments;

impl Plugin for Comments {
    fn name(&self) -> &str {
        "comments"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(Phrases::new(
                r"(?i)\b(?:backwards?[\s-]compat\w*|legacy|(?:kept|keep|retained|here) for compat\w*|for (?:old|older|existing) (?:callers|code|versions))\b",
                "says that old behaviour is being kept",
                describe(
                    "no-compat",
                    "Bans comments about backwards compatibility and legacy code.",
                    "Change every caller and delete the old path, instead of keeping both. If other \
                     people depend on it, say who and until when.",
                    &[
                        "# kept for backwards compatibility\nx = 1",
                        "x = 1  # legacy name",
                        "def f():\n    \"\"\"Old entry point, for existing callers.\"\"\"",
                    ],
                    &["# compares two versions\nx = 1", "x = 'legacy'"],
                ),
            )),
            Box::new(Phrases::new(
                r"(?i)\b(?:todo|fixme|xxx|hack|for now|temporar(?:y|ily)|placeholder|work-?around|stubbed|not (?:yet )?implemented(?: yet)?|in (?:a )?(?:real|production) (?:app\w*|implementation|system|code|environment)|simplified (?:version|implementation)|dummy (?:data|value|implementation))\b",
                "says that this is not finished",
                describe(
                    "no-unfinished",
                    "Bans comments that admit the work is not finished.",
                    "Finish it now, or open an issue and link to it from the exception.",
                    &[
                        "# TODO: handle errors\nx = 1",
                        "x = 1  # hard-coded for now",
                        "# In a real implementation this would call the API\nx = 1",
                        "def f():\n    \"\"\"Placeholder.\"\"\"",
                    ],
                    &[
                        "# holds the place of a missing row\nx = 1",
                        "todo = 1",
                        "x = 'TODO'",
                    ],
                ),
            )),
            Box::new(Phrases::new(
                r"(?i)(?:^#\s*(?:changed|updated|removed|renamed|moved|refactored|replaced|added|now)\b[:\s]|\b(?:no longer|previously|used to be|was (?:changed|renamed|moved|replaced|removed)|instead of the old)\b)",
                "describes a change, not the code",
                describe(
                    "no-change-notes",
                    "Bans comments that narrate an edit.",
                    "Describe the code as it is, or delete the comment. What changed belongs in the \
                     commit message.",
                    &[
                        "# Now uses the cache\nx = 1",
                        "# Changed: use a set\nx = 1",
                        "x = 1  # previously 2",
                        "# This is no longer needed\nx = 1",
                    ],
                    &[
                        "# The cache holds the last ten slices\nx = 1",
                        "# new rows go last\nx = 1",
                    ],
                ),
            )),
        ])
    }
}

/// Looks for wording in comments and docstrings.
struct Phrases {
    info: RuleInfo,
    regex: Regex,
    problem: &'static str,
}

impl Phrases {
    fn new(regex: &str, problem: &'static str, info: RuleInfo) -> Self {
        Self {
            info,
            regex: Regex::new(regex).expect("built-in patterns are valid"),
            problem,
        }
    }
}

impl Rule for Phrases {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let mut statement_start = true;
        for token in file.tokens() {
            let kind = token.kind();
            // A string at the start of a statement is a docstring, or as good as one.
            if kind == TokenKind::Comment || (kind == TokenKind::String && statement_start) {
                let text = file.text(token.range());
                if let Some(found) = self.regex.find(text) {
                    let shown = found.as_str().trim_start_matches('#').trim();
                    report.report(
                        guardlint_core::TextRange::new(
                            token.start() + crate::local::size(found.start()),
                            token.start() + crate::local::size(found.end()),
                        ),
                        format!("“{shown}” {}", self.problem),
                    );
                }
            }
            if !matches!(kind, TokenKind::Comment | TokenKind::NonLogicalNewline) {
                statement_start = matches!(
                    kind,
                    TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent
                );
            }
        }
    }
}
