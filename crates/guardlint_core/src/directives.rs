//! Comments that switch off another tool's check.

use std::sync::LazyLock;

use regex::Regex;

/// Type checkers and linters. The codes belong to the comment, not to a reason.
static CHECKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?x)\#\s*(?<what>
            (?:type|pyright|basedpyright|pyrefly|ty|mypy|pyre|zuban):\s*ignore(?:-errors)?(?:\[[^\]]*\])?
            | pyre-(?:ignore|fixme)(?:\[[^\]]*\])?
            | (?:based)?pyright:\s*report\w+\s*=\s*(?:false|none)
            | mypy:\s*disable-error-code\s*=\s*(?:"[^"]*"|\S+)
            | ruff:\s*(?:disable|ignore|file-ignore)\s*\[[^\]]*\]
            | (?i:(?:ruff:\s*|flake8:\s*)?noqa)(?:\s*:\s*(?:ALL\b|[A-Z]+[0-9]+(?:[,\s]+[A-Z]+[0-9]+)*))?
            | (?:pylint|pytype):\s*(?:disable|skip-file)(?:-next)?(?:=[a-zA-Z0-9-]+(?:,\s*[a-zA-Z0-9-]+)*)?
        )"#,
    )
    .expect("the pattern is valid")
});

/// Instructions to tools that check no types and no style, such as coverage.
static OTHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"#\s*(?:pragma:\s*no\s?(?:cover|branch)|nosec\b(?:[:,\s]*B\d+)*|(?:fmt|isort|yapf|autopep8|pyformat):\s*\w+|noinspection\s+\w+)",
    )
    .expect("the pattern is valid")
});

/// The first instruction in a comment that switches off a type checker or linter.
pub fn switched_off(comment: &str) -> Option<&str> {
    CHECKER
        .captures(comment)
        .and_then(|found| found.name("what"))
        .map(|what| what.as_str())
}

/// Whether a comment says anything to a person, besides its instructions to tools.
pub fn gives_reason(comment: &str) -> bool {
    let own = comment.find("guardlint:").unwrap_or(comment.len());
    let rest = CHECKER.replace_all(&comment[..own], "");
    OTHER
        .replace_all(&rest, "")
        .chars()
        .any(char::is_alphabetic)
}
