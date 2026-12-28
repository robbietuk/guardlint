//! Comments that switch off another tool's check.

use std::sync::LazyLock;

use regex::Regex;

/// Type checkers and linters. The codes belong to the comment, not to a reason. No code has a `[` in it, so
/// one that is never closed ends the search there, and many of them take no longer than their length.
const CHECKER: &str = r"(?x:
    (?:type|pyright|basedpyright|pyrefly|ty|mypy|pyre|zuban):\s*ignore(?:-errors(?:\s*=\s*(?i:true|yes|on|1)\b)?)?(?:\s*\[[^\[\]]*\])?
    | pyre-(?:ignore-all-errors|ignore|fixme)(?:\s*\[[^\[\]]*\])?
    | (?:based)?pyright:\s*(?:(?:strict|\w+\s*=\s*\w+)\s*,\s*)*
      (?:(?:basic|standard)\b|report\w+\s*=\s*(?:false|none))
      (?:\s*,\s*(?:(?:strict|basic|standard)\b|\w+\s*=\s*\w+))*
    | nosec\b(?:[:,\s]*(?:B\d+|[a-z]+(?:_[a-z]+)+)\b)*
    | ruff:\s*(?:disable|ignore|file-ignore)\s*\[[^\[\]]*\]
    | (?i:(?:ruff:\s*|flake8:\s*)?noqa)(?:(?:\s*:\s*|\s+)(?:ALL\b|[A-Z]+[0-9]+(?:[,\s]+[A-Z]+[0-9]+)*))?
    | (?:pylint|pytype):\s*(?:disable|skip-file)(?:-next)?(?:\s*=\s*[a-zA-Z0-9-]+
      (?:(?:\s*,\s*(?:(?:dis|en)able(?:-next)?\s*=\s*)?|[\s;]+(?:dis|en)able(?:-next)?\s*=\s*)[a-zA-Z0-9-]+)*)?
)";

/// Instructions that switch off no check of types or style, such as those for coverage.
const OTHER: &str = r"(?x:
    pragma:\s*(?:no[\s-]?(?:cover|branch|mutate)|(?:allow|white)list\s+secret)
    | (?:fmt|isort|yapf|autopep8|pyformat):\s*\w+
    | noinspection\s+\w+(?:\s*,\s*\w+)*
    | pylint:\s*enable(?:\s*=\s*[a-zA-Z0-9-]+(?:\s*,\s*[a-zA-Z0-9-]+)*)?
    | (?:cspell|codespell):\s*(?:(?:ignore|words?)\b[^\#]*|(?:disable|enable)(?:-\w+)*\b)
    | nosemgrep\b(?:\s*:\s*[\w.,-]+)?
    | NOSONAR\b(?:[\s(,]*(?:[a-z]+:)?S\d+\b\)?)*
    | nopep8\b
)";

static SWITCHES_OFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"#\s*(?<what>{CHECKER})")).expect("the pattern is valid")
});

/// Any instruction, also behind another without a `#` of its own, as in `# noqa isort:skip`.
static INSTRUCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?:#\s*|\b)(?:{CHECKER}|{OTHER})")).expect("the pattern is valid")
});

/// A type in a comment, as in `# type: (int, str) -> bool`. What follows the type can be a reason.
static TYPE_COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    let one = r#"["'\w.]+(?:\[[^#]*\]["']?)?"#;
    Regex::new(&format!(
        r"#\s*type:\s*(?:\([^#]*\)\s*->\s*)?{one}(?:\s*[|,]\s*{one})*"
    ))
    .expect("the pattern is valid")
});

/// What follows `# type: ignore`, or `# mypy: ignore`, which mypy reads the same way. A letter or digit there makes it another word.
static TYPE_IGNORE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*(?:type|mypy):\s*ignore(?<rest>[^a-zA-Z0-9-].*)?$")
        .expect("the pattern is valid")
});

/// What may follow it for mypy to read the comment.
static READ_BY_MYPY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:\[[^\]]*\]\s*)?(?:#|$)").expect("the pattern is valid"));

/// A comment with settings for mypy, which reads all of it as settings.
static MYPY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#\s*mypy:\s*(?<settings>.+)$").expect("the pattern is valid"));

/// `# mypy: ignore` is about a line, and no setting.
static MYPY_IGNORE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^#\s*mypy:\s*ignore(?:[^\w=-]|$)").expect("the pattern is valid")
});

/// One of those settings, and what is wrongly behind it.
static MYPY_SETTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:^|,)\s*(?<setting>(?<name>[\w-]+)(?:\s*=\s*(?<value>"[^"]*"|[^\s,\#]*))?)(?<rest>[^,]*)"#,
    )
    .expect("the pattern is valid")
});

/// The start of a file says things that are no reason for anything below.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^\#(?:
            !
            | \W*(?:-\*-|(?:file)?(?:en)?coding[:=]|copyright|\(c\)|licen[cs]ed?\ |spdx)
            # Any other line of a licence notice, such as the last one. A reason goes on after the word.
            | .*\b(?:under|see|governed\ by|MIT|BSD|Apache|GNU|public)\b.*\blicen[cs]e\b
                (?:\ (?:file|text|agreement))?(?:\ for\ (?:more\ |the\ |full\ )*(?:details|information|terms|text))?
                (?:,?\ version\ [\d.]+)?[^\w]*(?:https?://\S*)?\s*$
        )",
    )
    .expect("the pattern is valid")
});

/// Letters that show as nothing.
const BLANK_LETTERS: [char; 4] = ['\u{115f}', '\u{1160}', '\u{3164}', '\u{ffa0}'];

/// The first instruction in a comment that switches off a type checker or linter.
pub fn switched_off(comment: &str) -> Option<&str> {
    SWITCHES_OFF
        .captures(comment)
        .and_then(|found| found.name("what"))
        .map(|what| what.as_str())
}

/// Whether this, from [`switched_off`], is a setting of Pyright for the whole file. Pyright refuses
/// a reason behind one, also after another `#`.
pub fn is_pyright_setting(what: &str) -> bool {
    what.split_once(':').is_some_and(|(tool, setting)| {
        tool.ends_with("pyright") && !setting.trim_start().starts_with("ignore")
    })
}

/// Whether mypy takes the reason in a comment for a mistake, and so ignores the comment.
pub fn is_unread_by_mypy(comment: &str) -> bool {
    TYPE_IGNORE.captures(comment).is_some_and(|found| {
        found
            .name("rest")
            .is_some_and(|rest| !READ_BY_MYPY.is_match(rest.as_str()))
    })
}

/// Settings for mypy in a comment of their own.
pub struct MypySettings<'a> {
    /// The first one that switches off a check.
    pub loosened: Option<&'a str>,
    /// Whether something is behind a setting, such as a reason. mypy then drops that setting.
    pub has_more: bool,
}

/// What `# mypy: ...` sets, or nothing for another comment.
pub fn mypy_settings(comment: &str) -> Option<MypySettings<'_>> {
    if MYPY_IGNORE.is_match(comment) {
        return None;
    }
    let settings = MYPY.captures(comment)?.name("settings")?.as_str();
    let mut found = MypySettings {
        loosened: None,
        has_more: false,
    };
    for setting in MYPY_SETTING.captures_iter(settings) {
        let name = setting["name"].replace('_', "-").to_ascii_lowercase();
        let value = setting
            .name("value")
            .map(|value| value.as_str().trim_matches('"'));
        if loosens(&name, value) {
            found.loosened = found
                .loosened
                .or_else(|| setting.name("setting").map(|setting| setting.as_str()));
        }
        found.has_more |= !setting["rest"].trim().is_empty();
    }
    Some(found)
}

fn loosens(name: &str, value: Option<&str>) -> bool {
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| name.starts_with(prefix));
    let value = value.map(str::to_ascii_lowercase);
    match value.as_deref() {
        Some(value) if name == "disable-error-code" => !value.is_empty(),
        None | Some("true" | "yes" | "on" | "1") => {
            name == "ignore-errors"
                || starts(&[
                    "allow-untyped-",
                    "allow-incomplete-",
                    "allow-any-",
                    "allow-subclassing-",
                ])
                || starts(&["no-strict-", "no-check-", "no-warn-", "no-disallow-"])
        }
        Some("false" | "no" | "off" | "0") => starts(&["strict-", "check-", "warn-", "disallow-"]),
        Some(_) => false,
    }
}

/// Whether a comment is a reason for the one below it: words for a person, not the top of a file.
pub fn is_reason_for_below(comment: &str) -> bool {
    switched_off(comment).is_none() && !HEADER.is_match(comment) && gives_reason(comment)
}

/// Whether a comment gives a reason to a person, besides its instructions to tools. Four letters
/// is as little as a reason can have, or two where one can be a whole word, as in Chinese.
pub fn gives_reason(comment: &str) -> bool {
    let own = comment.find("guardlint:").unwrap_or(comment.len());
    let letters: usize = without_instructions(&comment[..own])
        .chars()
        .filter(|&letter| letter.is_alphabetic() && !BLANK_LETTERS.contains(&letter))
        .map(|letter| if letter.is_ascii() { 1 } else { 2 })
        .sum();
    letters >= 4
}

fn without_instructions(comment: &str) -> String {
    let rest = INSTRUCTION.replace_all(comment, " ");
    TYPE_COMMENT.replace_all(&rest, " ").into_owned()
}
