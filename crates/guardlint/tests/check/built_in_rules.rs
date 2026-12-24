//! The rules that ship with guardlint, and their options.

use super::{findings, project, run};

#[test]
fn every_built_in_rule_passes_its_own_examples() {
    let folder = project(&[("guardlint.toml", "")]);
    let outcome = run(folder.path(), &["test"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(!outcome.out.contains("warning"), "{}", outcome.out);
}

#[test]
fn a_rule_can_have_options() {
    let config = "select = [\"structure\"]\n[rules.\"structure/max-file-lines\"]\nmax = 2\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", "x = 1\n\nx = 1\n")]),
        ["1 structure/max-file-lines"]
    );
    let folder = project(&[("guardlint.toml", &config.replace("max =", "maximum ="))]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("no option called `maximum`"),
        "{}",
        outcome.err
    );
}

/// Findings from the built-in rules in one file, selected by plugin or rule.
fn built_in(select: &str, source: &str) -> Vec<String> {
    let config = format!("select = [\"{select}\"]\n");
    findings(&[("guardlint.toml", &config), ("a.py", source)])
}

#[test]
fn a_fallback_is_silent_even_when_it_is_built_by_a_call() {
    let source = r#"def f():
    try:
        return a()
    except KeyError:
        return dict()
def g():
    try:
        x = a()
    except KeyError:
        x = Result(ok=False)
def h():
    try:
        x = a()
    except KeyError:
        x = lambda: log()
def logged():
    try:
        return a()
    except KeyError:
        log.warning("no a")
        return dict()
def passed_on():
    try:
        return a()
    except KeyError as error:
        return Result(error)
"#;
    assert_eq!(
        built_in("exceptions", source),
        [
            "4 exceptions/no-silent-fallback",
            "9 exceptions/no-silent-fallback",
            "14 exceptions/no-silent-fallback"
        ]
    );
}

#[test]
fn a_second_directive_is_not_a_reason() {
    let source = r#"a = 1  # type: ignore  # noqa
b = 1  # type: ignore[x]  # noqa: F401
c = 1  # noqa: E501 # pragma: no cover
d = 1  # noqa: ALL
e = 1  # pyright: reportAny=false
f = 1  # mypy: disable-error-code="x"
g = 1  # type: ignore[x]  # noqa: F401  # the stub is out of date
h = 1  # pragma: no cover
"#;
    let rule = "typing/no-unexplained-ignore";
    let expected: Vec<String> = (1..=6).map(|line| format!("{line} {rule}")).collect();
    assert_eq!(built_in(rule, source), expected);

    let bare = "getattr(1, 'a')  # guardlint: ignore[attributes/no-dynamic-access]  # noqa\n";
    assert_eq!(built_in("attributes", bare), ["1 guardlint/bad-ignore"]);
}

#[test]
fn every_phrase_in_every_docstring_is_found() {
    let source = r#"def f(): """Placeholder."""
class A: "TODO"
def g():
    """TODO: one.

    TODO: two.
    """
def h():
    ("Fine. "
     "TODO")
x = f(
    "TODO")
"#;
    assert_eq!(
        built_in("comments/no-unfinished", source),
        ["1", "2", "4", "6", "10"].map(|line| format!("{line} comments/no-unfinished"))
    );
}

#[test]
fn classes_are_read_through_their_constructor() {
    let source = r"class A:
    def __new__(cls):
        this = super().__new__(cls)
        this.a = this.b = 1
        return this
    def __init_subclass__(cls):
        cls.x = cls.y = 1
    def load(self):
        self.a = 2
";
    assert_eq!(
        built_in("attributes/no-defined-outside-init", source),
        Vec::<String>::new()
    );
    let config =
        "select = [\"structure\"]\n[rules.\"structure/max-instance-attributes\"]\nmax = 1\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let out = run(folder.path(), &["check"]).out;
    assert!(out.contains("`A` has 2 attributes"), "{out}");
}

#[test]
fn rules_that_ruff_or_pyrefly_has_are_off_until_asked_for() {
    let source = "from typing import Any\nx: Any = 1\n";
    assert_eq!(
        findings(&[("guardlint.toml", ""), ("a.py", source)]),
        Vec::<String>::new()
    );
    assert_eq!(
        findings(&[
            ("guardlint.toml", "extend-select = [\"typing/no-any\"]"),
            ("a.py", source)
        ]),
        ["2 typing/no-any"]
    );
}
