//! Comments that announce unfinished or leftover work.

use std::ops::Range;

use anyhow::{Result, bail};
use guardlint_core::ast::token::TokenKind;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Expr, Stmt};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, TextRange, directives,
};
use regex::Regex;

use crate::{describe, range_in};

pub(crate) struct Comments;

impl Plugin for Comments {
    fn name(&self) -> &'static str {
        "comments"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let compat = Phrases::new(
            r"(?i)\b(?:backwards?[\s-]compat\w*|legacy|(?:kept|keep|retained|here) for compat\w*|for (?:old|older|existing) (?:callers|code|versions))\b",
            "legacy",
            ["says", "that old behaviour is being kept"],
            describe(
                "no-compat",
                "Bans comments about backwards compatibility and legacy code.",
                "Change every caller and delete the old path, instead of keeping both. If other \
                 people depend on it, say who and until when. If “legacy” is only part of a \
                 name, say that in an exception.",
                &[
                    "# kept for backwards compatibility\nx = 1",
                    "x = 1  # legacy name",
                    "def f():\n    \"\"\"Old entry point, for existing callers.\"\"\"",
                ],
                &["# compares two versions\nx = 1", "x = 'legacy'"],
            ),
        );
        let unfinished = Phrases::new(
            r"(?i)\b(?:todos?|fixme|xxx|hack|for now|temporar(?:y|ily)|placeholder|work-?around|stubbed|not (?:yet )?implemented(?: yet)?|in (?:a )?(?:real|production) (?:app\w*|implementation|system|code|environment)|simplified (?:version|implementation)|dummy (?:data|value|implementation))\b",
            "hack|not implemented|placeholder|temporary|temporarily",
            ["says", "that this is not finished"],
            describe(
                "no-unfinished",
                "Bans comments that admit the work is not finished.",
                "Finish it now, or open an issue and link to it from the exception. If the \
                 wording means something else, such as a temporary file, say that in \
                 an exception.",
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
        );
        let change_notes = Phrases::new(
            r"(?i)(?:^#\s*(?:changed|updated|removed|renamed|moved|refactored|replaced|added)\b[:\s]|^#\s*now (?:uses|returns|calls|supports|handles|accepts|raises|takes)\b|\b(?:no longer|previously|used to be|was (?:changed|renamed|moved|replaced|removed)|instead of the old)\b)",
            "no longer|previously",
            ["describes", "a change, not the code"],
            describe(
                "no-change-notes",
                "Bans comments that narrate an edit.",
                "Describe the code as it is, or delete the comment. What changed belongs in the \
                 commit message. If “no longer” or “previously” is about what happens while \
                 the program runs, say that in an exception.",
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
        );
        [compat, unfinished, change_notes]
            .into_iter()
            .map(|mut rule| {
                let allow: Option<Vec<String>> = config.option(&rule.info.name, "allow")?;
                rule.allow(&allow.unwrap_or_default())?;
                Ok(Box::new(rule) as Box<dyn Rule>)
            })
            .collect()
    }
}

/// Looks for wording in comments and docstrings.
struct Phrases {
    info: RuleInfo,
    regex: Regex,
    /// The wording that often means something else. It is reported as possible.
    doubtful: Regex,
    /// What the wording says about the code: a verb, and the rest.
    problem: [&'static str; 2],
    /// Wording that the project allows.
    allowed: Vec<Regex>,
}

impl Phrases {
    fn new(regex: &str, doubtful: &str, problem: [&'static str; 2], info: RuleInfo) -> Self {
        let compile = |regex: &str| Regex::new(regex).expect("built-in patterns are valid");
        Self {
            info,
            regex: compile(regex),
            doubtful: compile(&format!("(?i)^(?:{doubtful})$")),
            problem,
            allowed: Vec::new(),
        }
    }

    /// Leaves out what is found inside one of these phrases.
    fn allow(&mut self, phrases: &[String]) -> Result<()> {
        for phrase in phrases {
            let words: Vec<String> = phrase
                .trim_start_matches('#')
                .split_whitespace()
                .map(regex::escape)
                .collect();
            let allowed = Regex::new(&format!(
                r"(?i)\b{{start-half}}{}\b{{end-half}}",
                words.join(r"\s+")
            ))?;
            // A phrase that allows nothing would be a mistake that nobody notices.
            let comment = format!("# {} ", phrase.trim_start_matches('#').trim());
            let used = self
                .regex
                .find_iter(&comment)
                .any(|found| within(&allowed, &comment, &wording(&found)));
            if !used {
                bail!(
                    "`allow` in [rules.\"comments/{}\"] has no wording that this rule reports: \"{phrase}\"",
                    self.info.name
                );
            }
            self.allowed.push(allowed);
        }
        Ok(())
    }
}

impl Rule for Phrases {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let mut places = standalone_strings(file);
        let comments = file
            .tokens()
            .iter()
            .filter(|t| t.kind() == TokenKind::Comment);
        places.extend(comments.map(Ranged::range));
        for place in places {
            let mut text = file.text(place);
            if text.starts_with('#') {
                text = directives::before_exception(text);
            }
            for found in self.regex.find_iter(text) {
                let words = wording(&found);
                if self
                    .allowed
                    .iter()
                    .any(|allowed| within(allowed, text, &words))
                {
                    continue;
                }
                let shown = &text[words];
                let [verb, problem] = self.problem;
                let verb = if self.doubtful.is_match(shown) {
                    format!("may {}", verb.trim_end_matches('s'))
                } else {
                    verb.to_string()
                };
                report.report(
                    range_in(place, found),
                    format!("“{shown}” {verb} {problem}"),
                );
            }
        }
    }
}

/// Where the words are in what was found, without the `#`, colon and spaces around them.
fn wording(found: &regex::Match) -> Range<usize> {
    let words = found.as_str().trim_start_matches('#').trim_start();
    let start = found.end() - words.len();
    start..start + words.trim_end().trim_end_matches(':').len()
}

fn within(allowed: &Regex, text: &str, words: &Range<usize>) -> bool {
    allowed
        .find_iter(text)
        .any(|phrase| phrase.start() <= words.start && words.end <= phrase.end())
}

/// Every string that is a statement of its own: a docstring, or as good as one.
pub(crate) fn standalone_strings(file: &FileContext) -> Vec<TextRange> {
    let mut strings = Docstrings(Vec::new());
    strings.visit_body(&file.module().body);
    strings.0
}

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
