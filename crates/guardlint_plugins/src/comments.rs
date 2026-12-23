//! Comments that announce unfinished or leftover work.

use anyhow::Result;
use guardlint_core::ast::token::TokenKind;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Expr, Stmt};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, TextRange,
};
use regex::Regex;

use crate::describe;

pub(crate) struct Comments;

impl Plugin for Comments {
    fn name(&self) -> &'static str {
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
                r"(?i)\b(?:todos?|fixme|xxx|hack|for now|temporar(?:y|ily)|placeholder|work-?around|stubbed|not (?:yet )?implemented(?: yet)?|in (?:a )?(?:real|production) (?:app\w*|implementation|system|code|environment)|simplified (?:version|implementation)|dummy (?:data|value|implementation))\b",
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
                r"(?i)(?:^#\s*(?:changed|updated|removed|renamed|moved|refactored|replaced|added)\b[:\s]|^#\s*now (?:uses|returns|calls|supports|handles|accepts|raises|takes)\b|\b(?:no longer|previously|used to be|was (?:changed|renamed|moved|replaced|removed)|instead of the old)\b)",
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
                        "# Now remove the edges\nx = 1",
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
        let mut places = Docstrings(Vec::new());
        places.visit_body(&file.module().body);
        let comments = file
            .tokens()
            .iter()
            .filter(|t| t.kind() == TokenKind::Comment);
        places.0.extend(comments.map(Ranged::range));
        for place in places.0 {
            for found in self.regex.find_iter(file.text(place)) {
                let shown = found.as_str().trim_start_matches('#').trim();
                report.report(
                    TextRange::new(
                        place.start() + crate::local::size(found.start()),
                        place.start() + crate::local::size(found.end()),
                    ),
                    format!("“{shown}” {}", self.problem),
                );
            }
        }
    }
}

/// Every string that is a statement of its own: a docstring, or as good as one.
struct Docstrings(Vec<TextRange>);

impl<'a> Visitor<'a> for Docstrings {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Expr(statement) = stmt
            && let Expr::StringLiteral(text) = &*statement.value
        {
            // Strings next to each other are one value, written in parts.
            self.0.extend(text.value.iter().map(Ranged::range));
        }
        walk_stmt(self, stmt);
    }

    // Statements hold every docstring, so there is nothing to find inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}
