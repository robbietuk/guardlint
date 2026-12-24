//! Comments that switch off another tool's check.

use std::sync::LazyLock;

use regex::Regex;

/// Type checkers and linters. The codes belong to the comment, not to a reason.
static CHECKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?x)\#\s*(?<what>
            (?:type|pyright|basedpyright|pyrefly|ty|mypy|pyre|zuban):\s*ignore(?:-errors(?:\s*=\s*(?i:true|yes|on|1)\b)?)?(?:\s*\[[^\]]*\])?
            | pyre-(?:ignore-all-errors|ignore|fixme)(?:\s*\[[^\]]*\])?
            | (?:based)?pyright:\s*(?:basic|standard)\b
            | (?:based)?pyright:\s*report\w+\s*=\s*(?:false|none)
            | mypy:\s*disable-error-code\s*=\s*(?:"[^"]*"|\S+)
            | ruff:\s*(?:disable|ignore|file-ignore)\s*\[[^\]]*\]
            | (?i:(?:ruff:\s*|flake8:\s*)?noqa)(?:(?:\s*:\s*|\s+)(?:ALL\b|[A-Z]+[0-9]+(?:[,\s]+[A-Z]+[0-9]+)*))?
            | (?:pylint|pytype):\s*(?:disable|skip-file)(?:-next)?(?:\s*=\s*[a-zA-Z0-9-]+(?:\s*,\s*[a-zA-Z0-9-]+)*)?
        )"#,
    )
    .expect("the pattern is valid")
});

/// Instructions to tools that check no types and no style, such as coverage.
static OTHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"#\s*(?:pragma:\s*no\s?(?:cover|branch)|nosec\b(?:[:,\s]*B\d+)*|fmt:\s*\w+|isort:\s*\w+)",
    )
    .expect("the pattern is valid")
});

/// With its `#`, since that is what makes it an exception.
static EXCEPTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"#\s*guardlint:\s*ignore\b").expect("the pattern is valid"));

/// Letters that show as nothing.
const BLANK_LETTERS: [char; 4] = ['\u{115f}', '\u{1160}', '\u{3164}', '\u{ffa0}'];

/// The first instruction in a comment that switches off a type checker or linter.
pub fn switched_off(comment: &str) -> Option<&str> {
    CHECKER
        .captures(comment)
        .and_then(|found| found.name("what"))
        .map(|what| what.as_str())
}

/// The comment up to an exception for guardlint. The exception's own reason is checked and
/// listed with it, so it is not a comment about the code.
pub fn before_exception(comment: &str) -> &str {
    let end = EXCEPTION
        .find(comment)
        .map_or(comment.len(), |found| found.start());
    &comment[..end]
}

/// Whether a comment says anything to a person, besides its instructions to tools. Four letters
/// is as little as a reason can have, or two where one can be a whole word, as in Chinese.
pub fn gives_reason(comment: &str) -> bool {
    let own = comment.find("guardlint:").unwrap_or(comment.len());
    let rest = CHECKER.replace_all(&comment[..own], "");
    let letters: usize = OTHER
        .replace_all(&rest, "")
        .chars()
        .filter(|&letter| letter.is_alphabetic() && !BLANK_LETTERS.contains(&letter))
        .map(|letter| if letter.is_ascii() { 1 } else { 2 })
        .sum();
    letters >= 4
}
