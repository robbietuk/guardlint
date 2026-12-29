//! The record of old violations.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
#[cfg(unix)]
use std::process::Command;

use tempfile::TempDir;

use super::{BAN, PLUGIN, project, run};

/// A project whose violations in `a.py` are recorded, and a way to change that file.
fn recorded(config: &str, source: &str) -> (TempDir, impl Fn(&str) + use<>) {
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let outcome = run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let file = folder.path().join("a.py");
    (folder, move |text: &str| fs::write(&file, text).unwrap())
}

#[test]
fn recorded_violations_pass_until_there_are_more() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0);
    assert_eq!(
        outcome.out,
        "0 problems in 1 file, and 1 recorded earlier\n"
    );

    write("getattr(1, 'a')\ngetattr(1, 'b')\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.starts_with("a.py:2:1:"), "{}", outcome.out);
    assert!(
        outcome
            .out
            .ends_with("1 problem in 1 file, and 1 recorded earlier\n"),
        "{}",
        outcome.out
    );
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome
            .err
            .contains("\n  a.py: local/dynamic: getattr(1, 'b')\n"),
        "{}",
        outcome.err
    );
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);

    write("getattr(1, 'a')\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0);
    assert!(
        outcome.err.contains("Run `guardlint baseline`"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_new_violation_cannot_take_the_place_of_a_recorded_one() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    write("getattr(1, 'b')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    assert_eq!(run(folder.path(), &["baseline"]).code, 2);
}

#[test]
fn the_same_line_in_another_function_is_a_new_violation() {
    let config = "select = [\"exceptions\"]\n";
    let bad = "try: x()\n    except Exception: pass\n";
    let (folder, write) = recorded(
        config,
        &format!("def a():\n    {bad}def b():\n    return 1\n"),
    );
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    write(&format!("def a():\n    return 1\ndef b():\n    {bad}"));
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    assert_eq!(run(folder.path(), &["baseline"]).code, 2);
}

#[test]
fn a_recorded_violation_can_move_within_its_function() {
    let (folder, write) = recorded(BAN, "class A:\n    def f(x):\n        getattr(x, 'a')\n");
    write(
        "import os\n\nclass A:\n    y = 1\n    def f(x):\n        if x:\n            \
         getattr(x,  'a')\n",
    );
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert_eq!(outcome.err, "");
}

#[test]
fn a_violation_of_the_whole_file_stays_recorded_when_its_first_line_changes() {
    let config =
        "select = [\"structure/max-file-lines\"]\n[rules.\"structure/max-file-lines\"]\nmax = 2\n";
    let (folder, write) = recorded(config, "a = 1\nb = 1\nc = 1\n");
    write("import os\nb = 1\nc = 1\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(outcome.out.contains("1 recorded"), "{}", outcome.out);
}

/// Records what is wrong in `before`, and checks that it does or doesn't stand for `after`.
fn assert_recorded(config: &str, before: &str, after: &str, still: bool) {
    let (folder, write) = recorded(config, before);
    assert_eq!(run(folder.path(), &["check"]).code, 0, "{before}");
    write(after);
    let outcome = run(folder.path(), &["check"]);
    let shown = format!("{before}\nthen\n{after}\n{}{}", outcome.out, outcome.err);
    assert_eq!(outcome.code, i32::from(!still), "{shown}");
}

#[test]
fn every_line_of_a_violation_is_recorded() {
    let config = "select = [\"exceptions\"]\n";
    let code = |caught: &str, noise: &str| {
        format!("{noise}try: x()\nexcept (\n    {caught},\n    OSError,\n): pass\n")
    };
    let before = code("KeyError", "");
    assert_recorded(config, &before, &code("KeyError", "y = 1\n"), true);
    assert_recorded(config, &before, &code("Exception", ""), false);
}

#[test]
fn a_change_at_the_end_of_a_long_violation_is_seen() {
    let config = "[[pattern]]\nid = \"f\"\nmatch = \"f($$$_)\"\nmessage = \"No.\"\n";
    let code = |last: &str| format!("f({}\n  {last})\n", "'some text',\n  ".repeat(50));
    let (folder, write) = recorded(config, &code("1"));
    let record = fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();
    assert!(record.len() < 500, "{record}");
    write(&format!("x = 1\n{}", code("1")));
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    write(&code("2"));
    assert_eq!(run(folder.path(), &["check"]).code, 1);
}

#[test]
fn a_comment_at_the_end_of_a_function_belongs_to_it() {
    let config = "select = [\"comments\"]\n";
    let before = "class A:\n    def f():\n        x = 1\n\n        # TODO: finish\n    y = 1\n";
    let after = before.replace("finish\n", "finish\n        return x\n");
    assert_recorded(config, before, &after, true);
    let two = "def f():\n    x = 1\n    # TODO: finish\ndef g():\n    x = 1\n";
    let moved = "def f():\n    x = 1\ndef g():\n    x = 1\n    # TODO: finish\n";
    assert_recorded(config, two, moved, false);
    // This one is after the function, not in it.
    let below = "def f():\n    x = 1\n# TODO: finish\n";
    assert_recorded(config, below, &below.replace("f()", "g()"), true);
}

#[test]
fn a_byte_order_mark_does_not_make_a_violation_new() {
    assert_recorded(BAN, "getattr(1, 'a')\n", "\u{feff}getattr(1, 'a')\n", true);
}

#[test]
fn a_python_rule_that_names_the_first_line_records_its_code() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", &PLUGIN.replace("CODE", "yield 1, 'no'")),
        ("a.py", "import os\n"),
    ]);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(folder.path(), &["check", "a.py"]).code, 0);
    fs::write(folder.path().join("a.py"), "import pickle\n").unwrap();
    assert_eq!(run(folder.path(), &["check", "a.py"]).code, 1);
}

#[test]
fn a_second_copy_of_a_recorded_violation_is_explained() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    write("getattr(1, 'a')\ngetattr(1, 'a')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    let outcome = run(folder.path(), &["baseline"]);
    assert!(
        outcome
            .err
            .contains("getattr(1, 'a') (1 recorded, 2 now)\n"),
        "{}",
        outcome.err
    );
}

#[test]
fn the_whole_statement_around_a_violation_is_recorded() {
    let statements = [
        "getattr(\n    x,\n    OLD,\n)\n",
        "if getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "if x:\n    y = 1\nelif getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "while getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "for y in getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "with getattr(\n    x,\n    OLD,\n):\n    y = 1\n",
        "match getattr(\n    x,\n    OLD,\n):\n    case 1: y = 1\n",
        "match x:\n    case 1 if getattr(\n        x,\n        OLD,\n    ):\n        y = 1\n",
        "@getattr(\n    x,\n    OLD,\n)\ndef f():\n    y = 1\n",
        "def f(x=getattr(\n    x,\n    OLD,\n)):\n    y = 1\n",
        "class A(getattr(\n    x,\n    OLD,\n)):\n    y = 1\n",
    ];
    let before = statements.concat();
    let (folder, write) = recorded(BAN, &before);
    // What is inside a block is not part of what starts it.
    write(&format!("a = 1\n{}", before.replace("y = 1", "z = 2")));
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    write(&before.replace("OLD", "new"));
    let outcome = run(folder.path(), &["check"]);
    let expected = format!("{} problems in 1 file\n", statements.len());
    assert!(outcome.out.ends_with(&expected), "{}", outcome.out);
}

#[test]
fn the_whole_handler_is_recorded() {
    let config = "select = [\"exceptions\"]\n";
    for caught in ["OSError", "(\n    KeyError,\n    OSError,\n)"] {
        let before = format!("try:\n    x()\nexcept {caught}:\n    result = None\n");
        let other = before.replace("None", "'admin'");
        assert_recorded(config, &before, &format!("y = 1\n{before}"), true);
        assert_recorded(config, &before, &other, false);
    }
}

#[test]
fn text_in_a_long_string_or_comment_is_recorded_by_its_own_line() {
    let config = "select = []\n[[text]]\nid = \"t\"\nregex = 'bad\\n'\nmessage = \"No.\"\n";
    for before in [
        "def f():\n    \"\"\"One.\n\n    bad\n    two\n    \"\"\"\n",
        "x = [\n    # bad\n    1,\n    two,\n]\n",
    ] {
        assert_recorded(config, before, &before.replace("two", "three"), true);
    }
}

#[test]
fn new_violations_can_be_recorded_for_one_rule_only() {
    let config = "select = [\"comments\"]\n";
    let (folder, write) = recorded(config, "getattr(1, 'a')\n");
    let config = BAN.replace("select = []", config);
    fs::write(folder.path().join("guardlint.toml"), config).unwrap();
    let allow = |rules: &str| run(folder.path(), &["baseline", "--allow-more", rules]);

    write("getattr(1, 'a')\n# TODO: b\n");
    let outcome = allow("local/dynamic");
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("# TODO: b"), "{}", outcome.err);
    assert!(!outcome.err.contains("getattr"), "{}", outcome.err);
    let outcome = allow("local/dynamik");
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("`local/dynamik`"), "{}", outcome.err);

    let record = folder.path().join("guardlint-baseline.json");
    let saved = fs::read_to_string(&record).unwrap();
    fs::remove_file(&record).unwrap();
    let outcome = allow("local/dynamic");
    assert!(
        outcome.err.contains("--allow-more without rule names"),
        "{}",
        outcome.err
    );
    fs::write(&record, saved).unwrap();

    write("getattr(1, 'a')\n");
    assert_eq!(allow("local/dynamic").code, 0);
    write("getattr(1, 'a')\n# TODO: b\n");
    assert_eq!(allow("local,comments").code, 0);
    assert_eq!(run(folder.path(), &["check"]).code, 0);
}

#[test]
fn code_around_a_violation_in_a_handler_can_change() {
    let before = "try:\n    x()\nexcept OSError:\n    getattr(1, 'a')\n    old()\n";
    assert_recorded(BAN, before, &before.replace("old", "new"), true);
}

#[test]
fn a_reason_for_one_violation_leaves_its_neighbour_recorded() {
    let config = "select = [\"attributes\"]\n";
    let before = "def f(o):\n    return [\n        o.__dict__,\n        getattr(o, 'b'),\n    ]\n";
    let reason = "# guardlint: ignore[attributes/no-dict-access] needed here";
    for excepted in [
        before.replace("__,", &format!("__,  {reason}")),
        before.replace("o.__", &format!("{reason}\n        o.__")),
    ] {
        assert_recorded(config, before, &excepted, true);
    }
}

#[test]
fn a_comment_is_recorded_by_its_own_line() {
    let config = "select = [\"comments\"]\n";
    let before = "x = [\n    1,  # TODO: a\n    two,\n]\n";
    assert_recorded(config, before, &before.replace("two", "three"), true);
    assert_recorded(config, before, &before.replace("TODO: a", "TODO: b"), false);
    // The second line only looks like a comment.
    let text = "x = run('''\n# hi''', getattr(1, 'a'),\n    old)\n";
    assert_recorded(BAN, text, &text.replace("old", "new"), false);
    // A match that starts before the comment is still about the comment.
    let config = "select = []\n[[text]]\nid = \"t\"\nregex = ' # bad'\nmessage = \"No.\"\n";
    let before = "x = 1 # bad\nif x:\n    # bad a\n    x = 1\n";
    assert_recorded(config, before, &before.replace("bad\n", "bad c\n"), false);
    assert_recorded(config, before, &before.replace("bad a", "bad b"), false);
}

#[test]
fn deleting_the_record_does_not_allow_recording_again() {
    let (folder, _) = recorded(BAN, "getattr(1, 'a')\n");
    let record = folder.path().join("guardlint-baseline.json");
    fs::remove_file(&record).unwrap();
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("--allow-more"), "{}", outcome.err);
    assert!(!record.exists());
    assert_eq!(run(folder.path(), &["check"]).code, 1);
}

#[test]
fn an_exact_record_fails_when_recorded_violations_are_gone() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\ngetattr(1, 'b')\n");
    let exact = &["check", "--exact-baseline"];
    assert_eq!(run(folder.path(), exact).code, 0);
    write("getattr(1, 'a')\n");
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    let outcome = run(folder.path(), exact);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome
            .err
            .contains("error: 1 recorded violation is gone. Run `guardlint baseline`"),
        "{}",
        outcome.err
    );
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(run(folder.path(), exact).code, 0);
}

#[test]
fn a_record_with_nothing_left_in_a_file_says_so() {
    let folder = project(&[
        ("guardlint.toml", ""),
        ("a.py", "getattr(1, 'a')\n"),
        ("b.py", "getattr(1, 'a')\n"),
    ]);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(folder.path(), &["check"]).err, "");
    fs::write(folder.path().join("a.py"), "x = 1\n").unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("is gone"));
    // This run says nothing about `a.py`, or about the rule.
    assert_eq!(run(folder.path(), &["check", "b.py"]).err, "");
    assert_eq!(run(folder.path(), &["check", "--select", "typing"]).err, "");
    fs::remove_file(folder.path().join("a.py")).unwrap();
    assert!(run(folder.path(), &["check"]).err.contains("is gone"));

    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    fs::write(folder.path().join("c.py"), "x = 1\n").unwrap();
    for config in ["exclude = [\"b.py\"]", "include = [\"c.py\"]"] {
        fs::write(folder.path().join("guardlint.toml"), config).unwrap();
        let outcome = run(folder.path(), &["check"]);
        assert!(outcome.err.contains("is gone"), "{config}: {}", outcome.err);
    }
}

#[test]
fn a_record_of_a_removed_rule_says_what_to_use_instead() {
    let record = r#"{"violations": {"a.py": {"typing/no-cast": {"x = cast(int, y)": 1}}}}"#;
    let folder = project(&[
        ("guardlint.toml", ""),
        ("a.py", "x = 1\n"),
        ("guardlint-baseline.json", record),
    ]);
    let outcome = run(folder.path(), &["check", "--exact-baseline"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    for part in ["`typing/no-cast`", "was removed", "Ruff's `TID251`"] {
        assert!(outcome.err.contains(part), "{}", outcome.err);
    }
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(run(folder.path(), &["check"]).err, "");
}

#[test]
fn the_advice_about_a_removed_rule_works() {
    let removed = r#""typing/no-cast": {"x = cast(int, y)": 1}"#;
    let gone = r#""local/dynamic": {"getattr(1, 'old')": 1}"#;
    let (new, broken) = ("getattr(1, 'a')\n", "x = (\n");
    let ready = "guardlint. Run `guardlint baseline` and commit";
    for (a, b, advice) in [
        ("", "", ready),
        (
            new,
            "",
            "while there are new violations. After fixing those, run",
        ),
        ("", broken, "once every file can be checked"),
        (
            new,
            broken,
            "new violations, or files that can't be checked. After",
        ),
    ] {
        for rules in [removed.to_string(), format!("{gone}, {removed}")] {
            let record = format!(r#"{{"violations": {{"a.py": {{{rules}}}}}}}"#);
            let folder = project(&[
                ("guardlint.toml", BAN),
                ("a.py", a),
                ("b.py", b),
                ("guardlint-baseline.json", &record),
            ]);
            for options in [
                &["check"][..],
                &["check", "--exact-baseline"],
                &["check", "--format", "json"],
                &["check", "--format", "github"],
            ] {
                let err = run(folder.path(), options).err;
                assert!(err.contains("`typing/no-cast`"), "{options:?}: {err}");
                assert!(err.contains(advice), "{options:?}: {err}");
            }
            let refuses = if advice == ready { 0 } else { 2 };
            assert_eq!(run(folder.path(), &["baseline"]).code, refuses, "{advice}");
            for name in ["a.py", "b.py"] {
                fs::write(folder.path().join(name), "").unwrap();
            }
            assert_eq!(run(folder.path(), &["baseline"]).code, 0, "{advice}");
            assert_eq!(run(folder.path(), &["check", "--exact-baseline"]).err, "");
        }
    }
}

#[test]
fn a_bad_exception_is_not_recorded() {
    let source = "getattr(1, 'a')  # guardlint: ignore[local/dynamic]\n";
    let (folder, _) = recorded(BAN, source);
    let record = fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();
    assert!(!record.contains("guardlint/"), "{record}");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.out.contains("guardlint/bad-ignore"),
        "{}",
        outcome.out
    );
}

#[test]
fn a_file_that_cannot_be_parsed_keeps_its_record() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    let record = || fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();
    let before = record();
    write("getattr(1, 'a')\ndef (\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.out.contains("guardlint/syntax-error"),
        "{}",
        outcome.out
    );
    // Nobody knows whether the violation is gone.
    assert!(
        !outcome.err.contains("guardlint baseline"),
        "{}",
        outcome.err
    );
    let outcome = run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("a.py could not be checked"),
        "{}",
        outcome.err
    );
    assert_eq!(record(), before);
}

#[test]
fn a_record_of_cycles_is_kept_while_a_file_cannot_be_read() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = [\"structure/no-import-cycles\"]\n",
        ),
        ("a.py", "import b\n"),
        ("b.py", "import a\n"),
    ]);
    let record = || fs::read_to_string(folder.path().join("guardlint-baseline.json")).unwrap();
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    assert_eq!(run(folder.path(), &["check"]).code, 0);
    let before = record();
    fs::write(folder.path().join("b.py"), "import a\ndef (\n").unwrap();
    // The cycle in `a.py` can't be seen now, which does not mean that it is gone.
    let outcome = run(folder.path(), &["check", "a.py", "--exact-baseline"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    assert!(
        outcome.err.contains("could not read `b.py`"),
        "{}",
        outcome.err
    );
    for options in [&["baseline"][..], &["baseline", "--allow-more"]] {
        let outcome = run(folder.path(), options);
        assert_eq!(outcome.code, 2);
        assert!(
            outcome.err.contains("so nothing was recorded"),
            "{}",
            outcome.err
        );
        assert_eq!(record(), before);
    }
    fs::write(folder.path().join("b.py"), "").unwrap();
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert!(!record().contains("a.py"));
}

#[test]
fn a_change_of_the_layout_alone_keeps_a_violation_recorded() {
    let cases = [
        ("getattr(x, 'a')\n", "getattr(x, \"a\")\n"),
        ("getattr(x,'a')+1\n", "getattr(x, \"a\") + 1\n"),
        ("getattr(x, 'a')\n", "getattr(\n    x,\n    \"a\",\n)\n"),
        (
            "y = getattr(x, 'a').b\n",
            "y = (\n    getattr(x, \"a\")\n    .b\n)\n",
        ),
        ("getattr(x, 'it\\'s')\n", "getattr(x, \"it's\")\n"),
        (
            "if getattr(x, 'a') and y:\n    pass\n",
            "if (\n    getattr(x, \"a\")\n    and y\n):\n    pass\n",
        ),
        (
            "if y:\n    pass\nelif getattr(x, 'a') and y:\n    pass\n",
            "if y:\n    pass\nelif (\n    getattr(x, \"a\")\n    and y\n):\n    pass\n",
        ),
        (
            "with getattr(x, 'a') as a, b as c:\n    pass\n",
            "with (\n    getattr(x, \"a\") as a,\n    b as c,\n):\n    pass\n",
        ),
        (
            "def f(a, b=getattr(x, 'a')):\n    pass\n",
            "def f(\n    a,\n    b=getattr(x, \"a\"),\n):\n    pass\n",
        ),
    ];
    for (before, after) in cases {
        assert_recorded(BAN, before, after, true);
        assert_recorded(BAN, after, before, true);
    }
    assert_recorded(
        BAN,
        "getattr(x, 'a')\n",
        "getattr(\n    x,\n    'b',\n)\n",
        false,
    );
}

#[test]
fn a_change_of_the_layout_keeps_a_long_violation_recorded() {
    let texts = |quote: &str| format!("{quote}some text{quote}, ").repeat(30);
    let one_line = format!("getattr(x, {}'end')\n", texts("'"));
    let split = format!("getattr(\n    x,\n    {}\"end\",\n)\n", texts("\""));
    assert_recorded(BAN, &one_line, &split, true);
    assert_recorded(BAN, &one_line, &split.replace("end", "other"), false);
}

#[test]
fn formatting_does_not_make_room_for_another_violation() {
    let (folder, write) = recorded(BAN, "getattr(x, 'a')\n");
    write("getattr(x, 'a')\ngetattr(x, \"a\")\n");
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("(1 recorded, 2 now)"),
        "{}",
        outcome.err
    );
}

#[test]
fn other_code_is_new_even_if_it_looks_like_the_work_of_a_formatter() {
    for (before, after) in [
        // A formatter joins strings that stand side by side, but these are two calls.
        ("getattr(x('a')('b'), 'c')\n", "getattr(x('ab'), 'c')\n"),
        ("getattr(x('')('b'), 'c')\n", "getattr(x('b'), 'c')\n"),
        ("getattr(x, '')\n", "getattr(x)\n"),
        // It writes the `X` and `E` of numbers in lower case, but not of names or text.
        ("getattr(x, a0XFF)\n", "getattr(x, a0xFF)\n"),
        ("getattr(x, '1E5')\n", "getattr(x, '1e5')\n"),
        ("getattr(x, 'u\"a')\n", "getattr(x, '\"a')\n"),
    ] {
        assert_recorded(BAN, before, after, false);
    }
    // Nor does it change a docstring, whose lines are recorded one by one.
    let config = "select = []\n[[text]]\nid = \"t\"\nregex = 'old'\nmessage = \"No.\"\n";
    let before = "def f():\n    \"\"\"One.\n\n    old 'a' 'b' 1E5;\n    \"\"\"\n";
    for (from, to) in [("'a' 'b'", "'ab'"), ("1E5", "1e5"), (";", "")] {
        assert_recorded(config, before, &before.replace(from, to), false);
    }
}

#[test]
fn a_record_from_the_first_version_still_counts() {
    let record = r#"{"violations": {"a.py": {"local/dynamic": {"f: y = getattr( x, 'a', )": 1}}}}"#;
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("guardlint-baseline.json", record),
        (
            "a.py",
            "def f(x):\n    y = getattr(\n        x, 'a',\n    )\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(
        (outcome.code, outcome.err.as_str()),
        (0, ""),
        "{}",
        outcome.out
    );
}

#[test]
fn a_long_violation_outside_a_function_stays_recorded_after_formatting() {
    for start in ["", "y:dict=", "y : dict=", "y.z:dict="] {
        let one_line = format!(
            "{start}{{'k':getattr(x, 'a'), {}}}\n",
            "'some text':1, ".repeat(30)
        );
        let split = one_line
            .replace(" :", ":")
            .replace('\'', "\"")
            .replace(':', ": ")
            .replace(", ", ",\n    ");
        assert_recorded(BAN, &one_line, &split, true);
    }
}

#[test]
fn violations_of_a_file_that_is_now_excluded_are_gone_whatever_is_checked() {
    let folder = project(&[("a.py", "getattr(a, 'b')\n"), ("b.py", "x = 1\n")]);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    let config = folder.path().join("guardlint.toml");
    std::fs::write(config, "exclude = ['a.py']\n").unwrap();
    let outcome = run(
        folder.path(),
        &["check", "--exact-baseline", "--format", "github", "b.py"],
    );
    assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
    assert!(
        outcome
            .err
            .contains("::error title=guardlint::1 recorded violation is gone"),
        "{}",
        outcome.err
    );
}

#[cfg(unix)]
#[test]
fn a_record_that_cannot_be_written_completely_stays_as_it_was() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\n");
    let path = folder.path().join("guardlint-baseline.json");
    let before = fs::read_to_string(&path).unwrap();
    let many: Vec<String> = (0..2000).map(|i| format!("getattr(1, 'a{i}')\n")).collect();
    write(&format!("getattr(1, 'a')\n{}", many.concat()));
    // A limit on the size of files stands for a full disk. Passing it gives an error if the signal
    // (25) is ignored, and stops guardlint halfway if not.
    for (signal, stopped) in [("trap '' 25", false), (":", true)] {
        let script =
            format!("{signal}; ulimit -c 0; ulimit -f 64; exec \"$0\" baseline --allow-more");
        let output = Command::new("sh")
            .args(["-c", &script, env!("CARGO_BIN_EXE_guardlint")])
            .current_dir(folder.path())
            .output()
            .unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), (!stopped).then_some(2), "{err}");
        let same = fs::read_to_string(&path).unwrap() == before;
        assert!(same, "stopped: {stopped}, {err}");
        if !stopped {
            assert!(err.contains("guardlint-baseline.json"), "{err}");
            // The configuration, the code and the record.
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3);
        }
    }
}

#[cfg(unix)]
#[test]
fn recording_again_keeps_who_may_read_the_record() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\ngetattr(1, 'b')\n");
    let mode = |name: &str| {
        let data = fs::metadata(folder.path().join(name)).unwrap();
        data.permissions().mode() & 0o777
    };
    let record = "guardlint-baseline.json";
    // A new record is like any other new file.
    assert_eq!(mode(record), mode("a.py"));
    let permissions = fs::Permissions::from_mode(0o646);
    fs::set_permissions(folder.path().join(record), permissions).unwrap();
    write("getattr(1, 'a')\n");
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(mode(record), 0o646);
}

#[cfg(unix)]
#[test]
fn a_link_to_the_record_stays_a_link() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\ngetattr(1, 'b')\n");
    let link = folder.path().join("guardlint-baseline.json");
    let elsewhere = TempDir::new().unwrap();
    let record = elsewhere.path().join("record.json");
    fs::copy(&link, &record).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&record, &link).unwrap();
    write("getattr(1, 'a')\n");
    assert_eq!(run(folder.path(), &["baseline"]).code, 0);
    assert_eq!(fs::read_link(&link).unwrap(), record);
    let text = fs::read_to_string(&record).unwrap();
    assert!(!text.contains("'b'"), "{text}");
}

#[test]
fn a_record_that_is_read_only_is_not_replaced() {
    let (folder, write) = recorded(BAN, "getattr(1, 'a')\ngetattr(1, 'b')\n");
    let path = folder.path().join("guardlint-baseline.json");
    let before = fs::read_to_string(&path).unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    if fs::File::options().write(true).open(&path).is_ok() {
        // An administrator may write to it on Linux and macOS.
        return;
    }
    write("getattr(1, 'a')\n");
    let outcome = run(folder.path(), &["baseline"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome.err.contains("guardlint-baseline.json"),
        "{}",
        outcome.err
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}
