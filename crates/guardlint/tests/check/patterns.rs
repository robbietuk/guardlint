//! Rules made of a code pattern or a regular expression.

use super::{findings, project, run};

#[test]
fn patterns_and_text_rules_find_shapes_and_comments() {
    let config = r#"
select = []
[[pattern]]
id = "swallow"
match = """
try:
    $$$BODY
except $ERROR:
    pass
"""
message = "Handle it."
[[text]]
id = "compat"
regex = "(?i)backwards? compat"
in = "comments"
message = "Delete it."
"#;
    let source = "try:\n    a()\n    b()\nexcept ValueError:\n    pass\n\
                  x = 'backwards compat'  # Backward compat\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/swallow", "6 local/compat"]
    );
}

#[test]
fn a_text_rule_finds_the_end_of_a_windows_line() {
    let config = "select = []\n[[text]]\nid = \"end\"\nregex = \"foo$\"\nmessage = \"No.\"\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            ("a.py", "x = 1  # foo\r\ny = 1\r\n")
        ]),
        ["1 local/end"]
    );
}

#[test]
fn the_guide_says_how_to_match_the_end_of_a_windows_line_inside_a_regex() {
    let config =
        "select = []\n[[text]]\nid = \"long\"\nregex = '^#.*(\\r?\\n#.*){2,}'\nmessage = \"No.\"\n";
    for source in ["# a\n# b\n# c\n", "# a\r\n# b\r\n# c\r\n"] {
        assert_eq!(
            findings(&[("guardlint.toml", config), ("a.py", source)]),
            ["1 local/long"]
        );
    }
}

#[test]
fn a_shape_that_takes_too_long_to_compare_is_possible() {
    let config = "select = []\n[[pattern]]\nid = 'p'\n\
                  match = 'f($$$A, $$$B, $$$C) + f($$$A, $$$B, $$$C)'\nmessage = 'm'\n";
    let many = "1, ".repeat(3000);
    let source = format!("f({many}) + f({many} 2)\n");
    let folder = project(&[("guardlint.toml", config), ("a.py", &source)]);
    let outcome = run(folder.path(), &["check"]);
    let shown: String = source.chars().take(60).collect();
    let expected = format!("a.py:1:1: local/p: `{shown} …` may have a banned shape");
    assert!(outcome.out.starts_with(&expected), "{}", outcome.out);
}

/// The lines where a pattern matches.
fn lines_like(pattern: &str, source: &str) -> Vec<String> {
    let config = format!(
        "select = []\n[[pattern]]\nid = 'p'\nmatch = \"\"\"\n{pattern}\n\"\"\"\nmessage = 'm'\n"
    );
    findings(&[("guardlint.toml", &config), ("a.py", source)])
        .iter()
        .map(|found| found.split(' ').next().unwrap().to_string())
        .collect()
}

#[test]
fn a_pattern_about_try_accepts_what_it_does_not_mention() {
    let source = "try: a()
except E: pass
try: a()
except E as error: pass
try: a()
except E: pass
except F: b()
try: a()
except F: b()
except E: pass
finally: b()
try: a()
except E: pass
else: b()
try: a()
except: pass
try: a()
except E: b()
";
    let swallowed = "try:\n    $$$_\nexcept $E:\n    pass";
    assert_eq!(lines_like(swallowed, source), ["1", "3", "5", "8", "12"]);
    let last = "try:\n    $$$_\nexcept $E:\n    $$$_\nfinally:\n    $X";
    assert_eq!(lines_like(last, source), ["8"]);
    // `$$$_` may stand for nothing, but the `else` or `finally` itself has to be there.
    let any_last = "try:\n    $$$_\nexcept $E:\n    $$$_\nfinally:\n    $$$_";
    assert_eq!(lines_like(any_last, source), ["8"]);
    let any_other = "try:\n    $$$_\nexcept $E:\n    $$$_\nelse:\n    $$$_";
    assert_eq!(lines_like(any_other, source), ["12"]);
    let loops =
        "for x in y: a()\nfor x in y: a()\nelse: b()\nwhile x: a()\nwhile x: a()\nelse: b()\n";
    let any = "for $X in $Y:\n    $$$_\nelse:\n    $$$_";
    assert_eq!(lines_like(any, loops), ["2"]);
    let any = "while $X:\n    $$$_\nelse:\n    $$$_";
    assert_eq!(lines_like(any, loops), ["5"]);
    let named = "try:\n    $$$_\nexcept $E as $N:\n    pass";
    assert_eq!(lines_like(named, source), ["3"]);
    let bare = "try:\n    $$$_\nexcept:\n    pass";
    assert_eq!(lines_like(bare, source), ["15"]);
    let other = "try:\n    $$$_\nexcept $E:\n    pass\nelse:\n    b()";
    assert_eq!(lines_like(other, source), ["12"]);
}

#[test]
fn the_pattern_that_the_error_advises_finds_every_mutable_default() {
    let config = |parameters: &str| {
        format!(
            "select = []\n[[pattern]]\nid = 'x'\nmatch = 'def $F({parameters}): $$$_'\nmessage = 'm'\n"
        )
    };
    let source = "def a(x=[]): ...
def b(q, x=[]): ...
def c(q, x=[], y=1): ...
def d(q=1, x=[]): ...
def e(q, *, x=[], y): ...
def g(q, x=[], *a, y=2, **k): ...
def h(x=[], z=[]): ...
def j(q, x: list = []): ...
def k(q, x=[], y=1, z=2): ...
def none(q, x=1, *a, y=2, **k): ...
";
    let advised = "$$$_, $X=[], **$$$_";
    let found = findings(&[("guardlint.toml", &config(advised)), ("a.py", source)]);
    assert_eq!(found.len(), 9, "{found:?}");

    let refused = config("$$$_, $X=[], $$$_");
    let folder = project(&[("guardlint.toml", refused.as_str()), ("a.py", "")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(outcome.err.contains(advised), "{}", outcome.err);
}
