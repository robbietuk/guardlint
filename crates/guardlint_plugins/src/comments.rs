//! Comments that announce unfinished or leftover work.

use std::ops::Range;
use std::sync::LazyLock;

use anyhow::{Result, bail};
use guardlint_core::ast::token::TokenKind;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Expr, Stmt};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, TextRange,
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
            r"(?i)\b(?:backwards?(?:-| )compat\w*|legacy|(?:kept|keep|retained|here) for compat\w*|for (?:old|older|existing) (?:callers|code|versions))\b",
            "may mean that old behaviour is being kept",
            describe(
                "no-compat",
                "Bans comments about backwards compatibility and legacy code.",
                "Change every caller and delete the old path, instead of keeping both. Rewording \
                 or deleting only the comment leaves the old path there. If other people depend \
                 on it, say who and until when. If “legacy” is only part of a name, say that in \
                 an exception.",
                &[
                    "# kept for backwards compatibility\nx = 1",
                    "x = 1  # legacy name",
                    "def f():\n    \"\"\"Old entry point, for existing callers.\"\"\"",
                ],
                &["# compares two versions\nx = 1", "x = 'legacy'"],
            ),
        );
        let mut unfinished = Phrases::new(
            // `docs/evaluation.md` has the numbers for each.
            concat!(
                r"(?m)\b(?:TODOs?|FIXMEs?|XXX|HACK[Ss]?)\b",
                // In lower case it is often a word of the program, so what stands around it counts.
                r"|(?:^|\s)#[#[:blank:]]*(?:([Tt]o[Dd]o)(?:[[:blank:]]*(?:[:(–—]|$)|[[:blank:]]+-)|(@todo|[Ff]ix[Mm]e)\b)",
                // A section of a docstring. In lower case it describes a parameter.
                r#"|^(?:[[:blank:]]*|[rR]?["']{1,3}[[:blank:]]*)(To[Dd]o)[[:blank:]]*:|(?i:\.\. (todo)::)"#,
                r"|(?i:\b(?:for now|for the time being|not (?:yet implemented|implemented yet)|in a real implementation|real implementation would|temporary (?:fix(?:es)?|hacks?|solutions?|implementations?|work-?arounds?))\b)",
            ),
            "may mean that this is not finished",
            describe(
                "no-unfinished",
                "Bans comments that admit the work is not finished.",
                "Finish it now, or open an issue and link to it from the exception. Rewording or \
                 deleting only the comment hides that the work is not done. If the wording means \
                 something else, such as `XXX` in a pattern for names, say that in an exception.",
                &[
                    "# TODO: handle errors\nx = 1",
                    "x = 1  # hard-coded for now",
                    "# In a real implementation this would call the API\nx = 1",
                    "def f():\n    \"\"\"Not implemented yet.\"\"\"",
                ],
                &[
                    "# holds the place of a missing row\nx = 1",
                    "# fills a placeholder in a temporary file\nx = 1",
                    "todo = 1",
                    "x = 'TODO'",
                ],
            ),
        );
        // The wording until 0.4.0, in any case.
        unfinished.formerly = Some(Regex::new(
            r"(?i)\b(?:todos?|fixme|xxx|hack|for now|temporar(?:y|ily)|placeholder|work-?around|stubbed|not (?:yet )?implemented(?: yet)?|in (?:a )?(?:real|production) (?:app\w*|implementation|system|code|environment)|simplified (?:version|implementation)|dummy (?:data|value|implementation))\b",
        )?);
        let mut change_notes = Phrases::new(
            // `docs/evaluation.md` has the numbers for the wording of the last four lines.
            concat!(
                r"(?i)(?:^#\s*(?:changed|updated|removed|renamed|moved|refactored|replaced|added)\b[:\s]|^#\s*now (?:uses|returns|calls|supports|handles|accepts|raises|takes)\b|\b(?:no longer|previously|used to be|was (?:changed|renamed|moved|replaced|removed)|instead of the old)\b)",
                // In lower case, "new:" and "fixed:" are labels, as in "# new: the node ran again".
                r"|^#\s*((?-i:Fixed|FIXED)):",
                // "New: /items" is the new one of two paths. (`anywhere` can't hold a `^` in brackets.)
                r"|^#\s*((?-i:New|NEW)):\s*(?:[\S--/]|$)",
                r"|^#\s*(formerly)[:,\s]",
                // "Originally contributed by" and the like say where the code is from.
                r"|^#\s*(originally)(?:,|\s(?:i|there|this|we)\b)",
                r"|\bthis now (?:uses|returns|calls|supports|handles|accepts|raises|takes)\b",
            ),
            "may describe a change, not the code",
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
                    "# .. versionchanged:: 2.0 no longer sorts\nx = 1",
                    "# Fixed: handle empty input\nx = 1",
                    "# NEW: validated\nx = 1",
                    "# Formerly 2\nx = 1",
                    "# Originally, this was a list\nx = 1",
                    "def f():\n    \"\"\"Sort. This now returns a tuple.\"\"\"",
                ],
                &[
                    "def f():\n    \"\"\"Sort.\n\n    .. versionchanged:: 2.0\n        No longer in place.\n    \"\"\"",
                    "# The cache holds the last ten slices\nx = 1",
                    "# new rows go last\nx = 1",
                    "# Now remove the edges\nx = 1",
                    "# Fixed width of a column\nx = 1",
                    "# Originally contributed by Ann\nx = 1",
                    "# We now use the sum from above\nx = 1",
                ],
            ),
        );
        change_notes.skips_versions = true;
        // Allowing "now returns" is enough for "This now returns", and the words that count only in
        // some forms can be allowed by themselves.
        change_notes.formerly = Some(Regex::new(
            r"(?i)\bnow\s+\w+$|^(?:# )?(?:(?:fixed|new)(?::|\s*$)|originally(?:,|\s*$))",
        )?);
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
    /// If it has groups, the wording is the one that matched, and the rest only stands around it.
    regex: Regex,
    /// Finds all that `regex` does and more, but in a whole file at once. Most files have none of
    /// the wording, so this saves looking for their comments.
    anywhere: Regex,
    problem: &'static str,
    /// What an earlier version reported, and shorter names for what is reported now. Settings may
    /// allow these too, and what consists of them is then allowed.
    formerly: Option<Regex>,
    /// Wording that the project allows.
    allowed: Vec<Regex>,
    /// Whether to pass over the parts of a docstring that say in which version something changed.
    skips_versions: bool,
}

impl Phrases {
    /// A space in `regex` also stands for the end of a line and how far the next one is indented. So one
    /// inside brackets has to be written as `[:blank:]`.
    fn new(regex: &str, problem: &'static str, info: RuleInfo) -> Self {
        let regex = regex.replace(' ', r"(?:[ \t]+|[ \t\r]*\n[ \t]*)");
        Self {
            info,
            regex: Regex::new(&regex).expect("built-in patterns are valid"),
            anywhere: Regex::new(
                &[r"\b", "^", "$"]
                    .iter()
                    .fold(regex.clone(), |r, edge| r.replace(edge, "")),
            )
            .expect("built-in patterns are valid without what they start and end at"),
            problem,
            formerly: None,
            allowed: Vec::new(),
            skips_versions: false,
        }
    }

    /// Leaves out what is found inside one of these phrases.
    fn allow(&mut self, phrases: &[String]) -> Result<()> {
        for phrase in phrases {
            let phrase = phrase.trim_start_matches('#').trim();
            let allowed = whole_phrase(phrase)?;
            // A phrase that allows nothing would be a mistake that nobody notices.
            let comment = format!("# {phrase} ");
            let ranges = ranges(&allowed, &comment);
            if !std::iter::once(&self.regex)
                .chain(&self.formerly)
                .flat_map(|regex| matches(regex, &comment))
                .any(|found| is_inside(&wording(&found), &ranges))
            {
                bail!(
                    "`allow` in [rules.\"comments/{}\"] has no wording that this rule reports: \"{phrase}\"",
                    self.info.name
                );
            }
            self.allowed.push(allowed);
        }
        let mut bad = std::mem::take(&mut self.info.bad);
        // One that the rule misses anyway stays, so that `guardlint test` fails.
        bad.retain(|snippet| !self.regex.is_match(snippet) || !self.find(snippet).is_empty());
        self.info.bad = bad;
        Ok(())
    }

    /// What the project does not allow, and where its wording is.
    fn find<'t>(&self, text: &'t str) -> Vec<(regex::Match<'t>, Range<usize>)> {
        let mut found: Vec<_> = matches(&self.regex, text)
            .map(|found| (found, wording(&found)))
            .collect();
        if found.is_empty() || self.allowed.is_empty() {
            return found;
        }
        let allowed: Vec<_> = self.allowed.iter().map(|one| ranges(one, text)).collect();
        let is_allowed = |words: &Range<usize>| allowed.iter().any(|one| is_inside(words, one));
        found.retain(|(_, words)| {
            // A phrase such as "temporary fix" stays allowed where each word of it that was reported is.
            let mut before = self
                .formerly
                .iter()
                .flat_map(|regex| matches(regex, &text[words.clone()]))
                .map(|word| words.start + word.start()..words.start + word.end())
                .peekable();
            !is_allowed(words) && (before.peek().is_none() || !before.all(|word| is_allowed(&word)))
        });
        found
    }
}

impl Rule for Phrases {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if !self.anywhere.is_match(file.source()) {
            return;
        }
        let mut places = standalone_strings(file);
        let comments = file
            .tokens()
            .iter()
            .filter(|t| t.kind() == TokenKind::Comment);
        places.extend(comments.map(Ranged::range));
        for place in places {
            let mut text = file.text(place);
            let mut versions = Vec::new();
            if text.starts_with('#') {
                text = file.without_exception(text);
            } else if self.skips_versions {
                versions = version_notes(text);
            }
            for (found, words) in self.find(text) {
                if is_inside(&words, &versions) {
                    continue;
                }
                let words: Vec<_> = text[words].split_whitespace().collect();
                report.report(
                    range_in(place, found),
                    format!("“{}” {}", words.join(" "), self.problem),
                );
            }
        }
    }
}

/// The parts of a docstring that document a change for its readers: Sphinx's `.. versionchanged::`
/// and its relatives, with what is indented below, and `/// version-changed` of `MkDocs`, up to `///`.
fn version_notes(docstring: &str) -> Vec<Range<usize>> {
    static START: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^(?:[rRuU]?(?:"{3}|'{3}))?\s*(?:\.\. (?:version(?:changed|added|removed)|deprecated)::|(?<block>/{3,}) *version-(?:changed|added|removed|deprecated)\b)"#,
        )
        .expect("the pattern is valid")
    });
    let indent = |line: &str| line.len() - line.trim_start().len();
    // The first line starts after the quotes, so the others say how far the docstring is indented.
    let rest = docstring
        .lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty());
    let whole = rest.map(indent).min().unwrap_or(0);
    let mut found = Vec::new();
    let mut lines = docstring.split_inclusive('\n').peekable();
    let mut at = 0;
    while let Some(line) = lines.next() {
        let start = at;
        at += line.len();
        let Some(opening) = START.captures(line) else {
            continue;
        };
        let closing = opening.name("block").map(|slashes| slashes.as_str());
        if closing.is_some_and(|end| !docstring[at..].lines().any(|line| line.trim() == end)) {
            continue;
        }
        let own = if start == 0 { whole } else { indent(line) };
        while let Some(next) = lines.peek() {
            if closing.is_none() && !next.trim().is_empty() && indent(next) <= own {
                break;
            }
            let is_end = closing == Some(next.trim());
            at += next.len();
            lines.next();
            if is_end {
                break;
            }
        }
        found.push(start..at);
    }
    found
}

/// What a pattern finds: the group that matched, if it has groups. What stood around the group can be
/// the start of the next one, as in "New: no longer sorts".
fn matches<'t>(regex: &Regex, text: &'t str) -> impl Iterator<Item = regex::Match<'t>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let found = regex.captures_at(text, at)?;
        let group = found.iter().skip(1).flatten().next();
        let wording = group.or_else(|| found.get(0))?;
        at = wording.end();
        Some(wording)
    })
}

/// Where the words are in what was found, without the `#`, colon and spaces around them.
fn wording(found: &regex::Match) -> Range<usize> {
    let words = found.as_str().trim_start_matches('#').trim_start();
    let start = found.end() - words.len();
    start..start + words.trim_end().trim_end_matches(':').len()
}

/// Finds a phrase in any case and with any spacing, but not as part of a longer word.
fn whole_phrase(phrase: &str) -> Result<Regex> {
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let words: Vec<String> = phrase.split_whitespace().map(regex::escape).collect();
    let start = if is_word(phrase.chars().next()) {
        r"\b"
    } else {
        ""
    };
    let end = if is_word(phrase.chars().next_back()) {
        r"\b"
    } else {
        ""
    };
    Ok(Regex::new(&format!(
        "(?i){start}{}{end}",
        words.join(r"\s+")
    ))?)
}

fn ranges(regex: &Regex, text: &str) -> Vec<Range<usize>> {
    regex.find_iter(text).map(|found| found.range()).collect()
}

/// Whether one of `ranges`, which are in order and do not overlap, holds all of `words`.
fn is_inside(words: &Range<usize>, ranges: &[Range<usize>]) -> bool {
    let after = ranges.partition_point(|range| range.start <= words.start);
    after > 0 && words.end <= ranges[after - 1].end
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_allowed_phrase_removes_a_bad_example() {
        let bad = |allow: &str| {
            let info = describe("no-hack", "", "", &["# a hack", "# not matched"], &[]);
            let mut rule = Phrases::new(r"hack", "", info);
            rule.allow(&[allow.to_string()])
                .expect("the phrase is reported");
            rule.info.bad
        };
        // A rule that misses its own example must keep it, so that `guardlint test` fails.
        assert_eq!(bad("nice hack"), ["# a hack", "# not matched"]);
        assert_eq!(bad("a hack"), ["# not matched"]);
    }
}
