//! `guardlint: ignore` comments, and the list of them.

use super::{BAN, built_in, findings, project, run};

#[test]
fn exceptions_need_a_reason_a_known_rule_and_a_match() {
    let source = r#"getattr(1, "a")  # guardlint: ignore[local/dynamic] plugin loading
# guardlint: ignore[local/dynamic] next line of code

getattr(1, "a")
getattr(1, "a")  # guardlint: ignore[local/dynamic]
getattr(1, "a")  # guardlint: ignore
x = 1  # guardlint: ignore[local/dynamic] nothing here
x = 1  # guardlint: ignore[local/typo] no such rule
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "5 guardlint/bad-ignore",
            "6 local/dynamic",
            "6 guardlint/bad-ignore",
            "7 guardlint/unused-ignore",
            "8 guardlint/bad-ignore"
        ]
    );
}

#[test]
fn exceptions_can_be_listed_with_their_reasons() {
    let folder = project(&[
        ("guardlint.toml", &BAN.replace("select = []", "")),
        (
            "a.py",
            "getattr(1, 'a')  # guardlint: ignore[local/dynamic] - plugin loading\n",
        ),
    ]);
    let outcome = run(folder.path(), &["exceptions"]);
    assert_eq!(
        (outcome.code, outcome.out.as_str()),
        (
            0,
            "a.py:1: local/dynamic: plugin loading\n1 exception in 1 file\n"
        )
    );
}

#[test]
fn any_finding_can_be_excepted() {
    let config = r#"
select = ["comments/no-unfinished", "structure/max-file-lines"]
[rules."structure/max-file-lines"]
max = 3
"#;
    let source = r#"#!/usr/bin/env python
"""A module."""
# guardlint: ignore[structure/max-file-lines] generated
# guardlint: ignore[comments/no-unfinished] tracked in #1
# TODO: a
x = 1
# TODO: b  # guardlint: ignore[comments/no-unfinished] tracked in #2
x = 1
def f():
    # guardlint: ignore[comments/no-unfinished] tracked in #3
    """Does f.

    TODO: c
    """
def g():
    """Does g.

    TODO: d
    """  # guardlint: ignore[comments/no-unfinished] tracked in #4
"#;
    let files = [("guardlint.toml", config), ("a.py", source)];
    assert_eq!(findings(&files), Vec::<String>::new());
}

#[test]
fn only_a_real_exception_hides_the_wording_after_it() {
    let config = "select = [\"comments/no-unfinished\"]";
    let source = r"x = 1  # see guardlint: ignore[comments/no-unfinished] TODO: handle errors
# The next rule exists and is off, so nothing would say that its exception is useless.
x = 1  # guardlint: ignore[typing/no-any] TODO: handle errors
x = 1  # guardlint: ignore TODO: handle errors
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        [
            "1 comments/no-unfinished",
            "3 comments/no-unfinished",
            "4 guardlint/bad-ignore",
            "4 comments/no-unfinished",
        ]
    );
}

#[test]
fn an_exception_covers_no_more_than_it_has_to() {
    let config = "select = []\n[[text]]\nid = \"bad\"\nregex = \"BAD\"\nmessage = \"No.\"\n";
    let ignore = "# guardlint: ignore[local/bad] fine";
    for (source, left) in [
        // At the end of a file.
        ("x = 1\nIGNORE\n# BAD\n", vec![]),
        ("x = 1\nIGNORE\n\n# BAD", vec![]),
        // Only the first comment, and the code.
        ("IGNORE\n# BAD\n# BAD\nBAD = 1\nBAD = 2\n", vec![3, 5]),
        ("IGNORE\n# BAD\n\n# BAD\n", vec![4]),
        (
            "IGNORE\n# guardlint: ignore[local/other] x\n# BAD\n",
            vec![],
        ),
        ("IGNORE\nBAD = 1  IGNORE\nx = 1\nBAD = 1\n", vec![4]),
        // Code next to a long string has its own place for an exception.
        ("f(BAD, '''\n''')  IGNORE\n", vec![1]),
        ("IGNORE\nf('''\n''', BAD)\n", vec![]),
        ("IGNORE\nf(f'''\n''', BAD)\n", vec![]),
        ("IGNORE\nf('''\n''', BAD, '''\n''')\n", vec![]),
        ("f('''BAD\nBAD\nBAD''')  IGNORE\n", vec![]),
        // A line that ends with a backslash has none.
        ("x = 'a' \\\n  'BAD' \\\n  'c'  IGNORE\n", vec![]),
        ("IGNORE\nx = 'a' \\\n  'BAD' \\\n  'c'\n", vec![]),
        ("x = BAD + \\\n  BAD + \\\n  1  IGNORE\n", vec![1]),
        (
            "x = '''\n''' \\\n  '''BAD\n''' \\\n  '''\n'''  IGNORE\n",
            vec![],
        ),
        ("IGNORE\nx = 1 + \\\n  BAD \\\n\n", vec![]),
        ("x = BAD + \\\n  1  IGNORE\n", vec![1]),
        ("x = 1\rIGNORE\rBAD = 1\r", vec![]),
        ("IGNORE\nx = (1 +\n  BAD +\n  1)\n", vec![]),
    ] {
        let found: Vec<String> = findings(&[
            ("guardlint.toml", config),
            ("a.py", &source.replace("IGNORE", ignore)),
        ])
        .into_iter()
        .filter(|found| found.ends_with("local/bad"))
        .collect();
        let left: Vec<String> = left
            .iter()
            .map(|line| format!("{line} local/bad"))
            .collect();
        assert_eq!(found, left, "{source}");
    }
}

#[test]
fn a_finding_inside_a_long_f_string_can_be_excepted() {
    let config = "select = []\n[[text]]\nid = \"secret\"\nregex = \"SECRET\"\nmessage = \"No.\"\n";
    let source = r#"x = 1
# guardlint: ignore[local/secret] an example
a = f"""
    SECRET {x}
"""
b = f"""
    {f'''
    SECRET {x}
    '''}
"""  # guardlint: ignore[local/secret] an example
c = f"""
    SECRET
"""
"#;
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["12 local/secret"]
    );
}

#[test]
fn an_exception_needs_a_reason_that_can_be_read() {
    let start = "getattr(1, 'a')  # guardlint: ignore[attributes/no-dynamic-access]";
    for reason in ["x", "ok", "a b", "\u{3164}\u{3164}\u{3164}\u{3164}"] {
        let source = format!("{start} {reason}\n");
        assert_eq!(
            built_in("attributes", &source),
            ["1 guardlint/bad-ignore"],
            "{reason}"
        );
    }
    for reason in ["C API", "run-time name", "動的"] {
        let source = format!("{start} {reason}\n");
        assert!(built_in("attributes", &source).is_empty(), "{reason}");
    }
}

#[test]
fn a_python_rule_that_gives_a_line_in_a_docstring_can_be_excepted_after_it() {
    let config =
        "select = [\"python\"]\nexclude = [\"lint.py\"]\n[python-plugins]\npaths = [\"lint.py\"]\n";
    let plugin = r#"
from guardlint import file_rule
@file_rule(help="Do not.")
def lines(file):
    "Doc."
    for number, line in enumerate(file.source.splitlines(), 1):
        if "BAD" in line:
            yield number, "bad"
"#;
    let source = "def f():\n    \"\"\"Load BAD\n    BAD\n    \"\"\"  \
                  # guardlint: ignore[python/lines] quoted from the manual\nBAD = 1\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            ("lint.py", plugin),
            ("a.py", source)
        ]),
        ["5 python/lines"]
    );
}

#[test]
fn an_exception_above_a_statement_covers_all_of_it_but_not_its_body() {
    let source = r#"# guardlint: ignore[local/dynamic] one statement
call(
    getattr(1, "a"),

    getattr(1, "b"),
)
getattr(1, "c")
# guardlint: ignore[local/dynamic] the function and its decorators
@first(getattr)
# a comment
@second(
    getattr,
)
def outer(
    a=getattr,
):
    getattr(1, "d")
    return [
        1,
        # guardlint: ignore[local/dynamic] inside a statement, only the next line
        getattr(1, "e"),
        getattr(1, "f"),
    ]
@first
# guardlint: ignore[local/dynamic] after a decorator
def other(a=getattr):
    # guardlint: ignore[local/dynamic] the header
    if getattr(
        1, "g"
    ) and getattr(1, "h"):
        getattr(1, "i")
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "7 local/dynamic",
            "17 local/dynamic",
            "22 local/dynamic",
            "31 local/dynamic"
        ]
    );
}

#[test]
fn an_exception_above_a_decorator_covers_the_class() {
    let config = r#"
select = ["structure"]
[rules."structure/max-instance-attributes"]
max = 1
"#;
    let source = r"# guardlint: ignore[structure/max-instance-attributes] mirrors the table
@register
class Row:
    def __init__(self):
        self.a = 1
        self.b = 2
";
    let files = [("guardlint.toml", config), ("a.py", source)];
    assert_eq!(findings(&files), Vec::<String>::new());
}

#[test]
fn an_exception_above_the_last_statement_says_nothing_about_what_ends_there() {
    let config = r#"
select = []
[[pattern]]
id = "no-if"
match = """
if $A:
    $$$B
"""
message = "Do not."
"#;
    let source = r"if a:
    x = 1
    # guardlint: ignore[local/no-if] the inner one
    if b(
        1,
    ): pass
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/no-if"]
    );
}

#[test]
fn the_list_of_exceptions_says_which_files_are_missing_from_it() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        (
            "a.py",
            "x = 1  # guardlint: ignore[local/dynamic] name is checked\n",
        ),
        ("b.py", "def (  # guardlint: ignore[local/dynamic] lost\n"),
    ]);
    let outcome = run(folder.path(), &["exceptions"]);
    assert_eq!(outcome.code, 0);
    assert!(
        outcome
            .out
            .contains("1 exception in 2 files, and 1 file could not be checked\n"),
        "{}",
        outcome.out
    );
    assert!(outcome.err.contains("b.py"), "{}", outcome.err);
}

#[test]
fn an_exception_works_on_the_first_line_of_a_file_with_a_byte_order_mark() {
    let source = "\u{feff}# guardlint: ignore[local/dynamic] name is checked\ngetattr(1, 'a')\n";
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        Vec::<String>::new()
    );
}

#[test]
fn what_the_settings_switch_off_is_listed_with_the_exceptions() {
    let config = r#"
exclude = ["gen", "old.py"]
ignore = ["comments", "attributes/no-dict-access"]
[rules."attributes/no-dynamic-access"]
allow-in = ["plugins"]
"#;
    let folder = project(&[("guardlint.toml", config), ("a.py", "")]);
    let outcome = run(folder.path(), &["exceptions"]);
    assert_eq!(
        outcome.out,
        "0 exceptions in 1 file\n\nIn the settings:\n  not checked: gen, old.py\n  \
         not running: attributes/no-dict-access, comments/no-compat, comments/no-unfinished, \
         comments/no-change-notes\n  attributes/no-dynamic-access is not running in: plugins\n"
    );
    // One that `--select` turns on does run, and `include` leaves out everything else.
    let config = "include = ['a.py']\nignore = ['attributes/no-dynamic-access']\n";
    std::fs::write(folder.path().join("guardlint.toml"), config).unwrap();
    let rule = "attributes/no-dynamic-access";
    assert_eq!(
        run(folder.path(), &["exceptions", "--select", rule]).out,
        "0 exceptions in 1 file\n\nIn the settings:\n  only checked: a.py\n"
    );
    let config = "exclude = [\"a\\u001b\\r\\nb\"]\n";
    std::fs::write(folder.path().join("guardlint.toml"), config).unwrap();
    for format in ["text", "github"] {
        let out = run(folder.path(), &["exceptions", "--format", format]).out;
        assert!(out.contains(r"not checked: a\u{1b}\r\nb"), "{out:?}");
    }
}

#[test]
fn an_exception_for_a_rule_that_does_not_run_is_not_called_unused() {
    let folder = project(&[
        ("guardlint.toml", &BAN.replace("select = []", "")),
        (
            "a.py",
            "x = 1  # guardlint: ignore[local/dynamic] nothing here\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check", "--select", "comments"]);
    assert_eq!(outcome.out, "0 problems in 1 file\n", "{}", outcome.err);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.contains("guardlint/unused-ignore"),
        "{}",
        outcome.out
    );
}

#[test]
fn an_exception_still_works_after_a_formatter_split_its_line() {
    // Each of these is what `ruff format` makes of a single line that ends in the comment.
    let statements = [
        "value = getattr(\n    module, name\n)IGNORE\n",
        "if getattr(\n    module, name\n):IGNORE\n    pass\n",
        "value = {\n    'key': getattr(\n        module, name\n    ),IGNORE\n}\n",
        "value = call(\n    [\n        getattr(module, name),\n    ]\n)IGNORE\n",
        "assert first(\n    getattr(module, name)\n) == second(\n    other\n)IGNORE\n",
        "getattr(module, name)[key] = (\n    valueIGNORE\n)\n",
        "first[getattr(module, name)] += (\n    valueIGNORE\n)\n",
        "first[\n    getattr(module, name)\n] = (\n    valueIGNORE\n)\n",
    ];
    for statement in statements {
        let reason = "  # guardlint: ignore[local/dynamic] the name comes from the settings";
        let source = statement.replace("IGNORE", reason);
        assert_eq!(
            findings(&[("guardlint.toml", BAN), ("a.py", &source)]),
            [""; 0],
            "{source}"
        );
    }
}

#[test]
fn an_exception_after_a_closing_bracket_covers_nothing_outside_the_brackets() {
    let source = r"getattr(1, 'a')
if (
    first
    and second
):  # guardlint: ignore[local/dynamic] nothing here needs it
    getattr(1, 'b')
call(
    getattr(1, 'c'),
    other(
        1
    ),  # guardlint: ignore[local/dynamic] nothing here needs it
)
getattr(1, 'd')(
    1  # guardlint: ignore[local/dynamic] nothing here needs it
)
";
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "1 local/dynamic",
            "5 guardlint/unused-ignore",
            "6 local/dynamic",
            "8 local/dynamic",
            "11 guardlint/unused-ignore",
            "13 local/dynamic",
            "14 guardlint/unused-ignore"
        ]
    );
}

#[test]
fn a_rule_can_refuse_exceptions_in_comments() {
    let config = "[rules.\"attributes/no-dynamic-access\"]\ninline-exceptions = false\nallow-in = ['free.py']\n";
    let refused = "# guardlint: ignore[attributes/no-dynamic-access] the whole file needs it\n\
                   getattr(a, 'b')\n\
                   getattr(a, 'b')  # guardlint: ignore[attributes/no-dynamic-access] needed\n";
    let both = "getattr(a, 'b')  # type: ignore # guardlint: ignore[attributes/no-dynamic-access, typing/no-unexplained-ignore] stubs\n";
    let folder = project(&[
        ("guardlint.toml", config),
        ("a.py", refused),
        ("b.py", both),
        ("free.py", "getattr(a, 'b')\n"),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    let lines: Vec<&str> = outcome
        .out
        .lines()
        .filter_map(|line| line.strip_prefix("a.py:"))
        .collect();
    assert_eq!(lines.len(), 4, "{}", outcome.out);
    for (line, start) in lines.iter().zip([
        "1:1: guardlint/bad-ignore: `attributes/no-dynamic-access` takes no exceptions in comments",
        "2:1: attributes/no-dynamic-access",
        "3:1: attributes/no-dynamic-access",
        "3:18: guardlint/bad-ignore",
    ]) {
        assert!(line.starts_with(start), "{line}");
    }
    assert!(outcome.out.contains("ask a person"), "{}", outcome.out);
    assert!(!outcome.out.contains("say why on that"), "{}", outcome.out);
    assert_eq!(run(folder.path(), &["check", "free.py"]).code, 0);

    // Another rule in the same comment is not affected.
    let outcome = run(folder.path(), &["check", "b.py"]);
    assert_eq!(outcome.out.matches("b.py:1:").count(), 2, "{}", outcome.out);
    let listed = run(folder.path(), &["exceptions"]).out;
    assert!(listed.contains("1 exception in 3 files"), "{listed}");
    let listed = run(folder.path(), &["exceptions", "--select", "typing"]).out;
    assert!(listed.contains("1 exception in 3 files"), "{listed}");
}

#[test]
fn a_second_exception_in_one_comment_is_an_error() {
    let source = "getattr(a, 'b')  # guardlint: ignore[attributes/no-dynamic-access] needed # guardlint: ignore[local/x] other\n";
    let folder = project(&[("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome
            .out
            .contains("only the first exception in a comment counts"),
        "{}",
        outcome.out
    );
    let listed = run(folder.path(), &["exceptions"]).out;
    assert!(listed.contains("no-dynamic-access: needed\n"), "{listed}");
}

#[test]
fn only_an_exception_before_the_code_covers_the_whole_file() {
    let config =
        "select = ['structure/max-file-lines']\n[rules.\"structure/max-file-lines\"]\nmax = 2\n";
    let exception = "# guardlint: ignore[structure/max-file-lines] made by a tool\n";
    for (source, expected) in [
        (format!("{exception}x = 1\ny = 2\n"), 0),
        (format!("x = 1\n{exception}y = 2\n"), 2),
    ] {
        let found = findings(&[("guardlint.toml", config), ("a.py", &source)]);
        assert_eq!(found.len(), expected, "{found:?}");
    }
}

#[test]
fn a_reason_can_not_hide_itself_in_the_list() {
    let source = "getattr(a, 'b')  # guardlint: ignore[attributes/no-dynamic-access, \u{1b}[1G] lazy\u{1b}[2Kall fine\n";
    let folder = project(&[("a.py", source)]);
    let listed = run(folder.path(), &["exceptions"]).out;
    assert!(listed.contains("lazy\\u{1b}[2Kall fine"), "{listed}");
    assert!(!listed.contains('\u{1b}'), "{listed}");
}
