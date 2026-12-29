//! Which files are checked, and how they are read.

use std::fs;

use super::{BAN, findings, git, project, run, run_plugin_on};

#[test]
fn a_file_that_cannot_be_parsed_is_reported() {
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", "x = 1\ndef (\n")]),
        ["2 guardlint/syntax-error"]
    );
}

#[test]
fn hidden_and_git_ignored_files_are_skipped() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        (".gitignore", "build/\n"),
        ("build/a.py", "getattr(1, 'a')"),
        (".tox/a.py", "getattr(1, 'a')"),
        ("b.py", ""),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.out, "0 problems in 1 file\n");
}

#[test]
fn checking_nothing_is_an_error_unless_the_paths_were_given() {
    let folder = project(&[("guardlint.toml", "exclude = [\"*\"]"), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("no Python files"), "{}", outcome.err);
    // pre-commit names the changed files, and they may all be excluded.
    assert_eq!(run(folder.path(), &["check", "a.py"]).code, 0);
}

#[test]
fn ignore_files_outside_the_repository_do_not_hide_it() {
    let folder = project(&[
        (".git/HEAD", ""),
        (".gitignore", ".worktrees/**\n"),
        (".worktrees/new/.git", "gitdir: elsewhere"),
        (".worktrees/new/.gitignore", "skipped.py\n"),
        (".worktrees/new/skipped.py", "getattr(1, 'a')\n"),
        (".worktrees/new/a.py", "getattr(1, 'a')\n"),
    ]);
    let outcome = run(&folder.path().join(".worktrees/new"), &["check"]);
    assert!(
        outcome.out.ends_with("1 problem in 1 file\n"),
        "{}",
        outcome.out
    );
}

#[test]
fn paths_with_parent_parts_are_the_same_file() {
    let folder = project(&[
        ("guardlint.toml", "exclude = [\"old\"]"),
        ("old/a.py", "getattr(1, 'a')\n"),
        ("b.py", "x = 1\n"),
    ]);
    let outcome = run(
        folder.path(),
        &["check", "old/../b.py", "b.py", "old/../old/a.py"],
    );
    assert_eq!(outcome.out, "0 problems in 1 file\n");
}

#[test]
fn a_byte_order_mark_is_not_part_of_the_code() {
    let config = "select = []\n[[text]]\nid = \"start\"\nregex = \"^x\"\nmessage = \"No.\"\n";
    let ignored = "\u{feff}# guardlint: ignore[local/start] fine\nx = 1\n";
    for (source, lines) in [
        (
            "\u{feff}x = 1\nx = 2\n",
            vec!["1 local/start", "2 local/start"],
        ),
        (ignored, vec![]),
    ] {
        assert_eq!(
            findings(&[("guardlint.toml", config), ("a.py", source)]),
            lines
        );
    }
    let outcome = run_plugin_on(
        "\u{feff}x = lambda: 1\n",
        "yield file.tree.body[0].value, file.source[0]",
    );
    assert!(
        outcome.out.starts_with("a.py:1:5: python/noisy: x"),
        "{}{}",
        outcome.out,
        outcome.err
    );
}

#[test]
fn files_in_a_declared_encoding_are_read_as_python_reads_them() {
    let folder = project(&[("guardlint.toml", BAN)]);
    let write = |name: &str, bytes: &[u8]| fs::write(folder.path().join(name), bytes).unwrap();
    let latin = b"# -*- coding: latin-1 -*-\nx = '\xe9\xe8'; getattr(1, 'a')\n";
    write("a.py", latin);
    write(
        "b.py",
        b"#!/usr/bin/python\n# vim: set fileencoding=shift_jis :\nx = '\x83\x5c'; getattr(1, 'a')\n",
    );
    // Not a declaration: it is on the second line, but the first one holds code.
    write("c.py", b"x = 1\n# coding: latin-1\ny = '\xe9'\n");
    write("d.py", b"# coding: klingon\ny = '\xe9'\n");
    write("e.py", b"# coding: klingon\ngetattr(1, 'a')\n");
    write("f.py", b"# coding: ascii\ny = '\xe9'\n");
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome.out.lines().take(6).collect();
    assert!(
        lines[0].starts_with("a.py:2:11: local/dynamic"),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with("b.py:3:10: local/dynamic"),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with("c.py:1:1: guardlint/syntax-error") && lines[2].contains("UTF-8"),
        "{lines:?}"
    );
    assert!(lines[3].contains("klingon"), "{lines:?}");
    assert!(lines[4].starts_with("e.py:2:1: local/dynamic"), "{lines:?}");
    assert!(lines[5].contains("ascii"), "{lines:?}");
}

/// Python runs `getattr` in each of these. Read as UTF-8, it is in a comment or a string.
#[test]
fn an_encoding_hides_no_code() {
    let folder = project(&[("guardlint.toml", BAN)]);
    let write = |name: &str, bytes: &[u8]| fs::write(folder.path().join(name), bytes).unwrap();
    write("a.py", b"# coding: utf-7\n# hi +AAo-getattr(1, 'a')\n");
    write(
        "b.py",
        b"# coding: unicode_escape\n# hi \\ngetattr(1, 'a')\n",
    );
    write(
        "c.py",
        b"# coding: shift_jis_2004\nx = '\\'; getattr(1, \"a\") #'\n",
    );
    write(
        "d.py",
        b"# coding: mac_arabic\nx = '\xc3\xa7; getattr(1, \"a\") #'\n",
    );
    // These two insert a character, here between the backslash and the quote.
    write(
        "g.py",
        b"# coding: idna\nx='.xn--\\';print(getattr(1,\"real\"))#'-buc.real\n",
    );
    write(
        "h.py",
        b"# coding: punycode\nx = '\\'; print(getattr(1,\"real\")) #'\n# -hsd",
    );
    // These can be read.
    write(
        "e.py",
        b"# coding: big5_tw\nx = '\xe0\xa1\xa1\\'; getattr(1, \"a\") #'\n",
    );
    write(
        "f.py",
        b"# coding: iso2022_jp_2\nx = '\x1b$B!'%\"\x1b(B'; getattr(1, 'a') #\"\n",
    );
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome.out.lines().take(8).collect();
    let unread = [lines[0], lines[1], lines[2], lines[3], lines[6], lines[7]];
    for (line, (file, encoding)) in unread.iter().zip([
        ("a.py", "utf-7"),
        ("b.py", "unicode_escape"),
        ("c.py", "shift_jis_2004"),
        ("d.py", "mac_arabic"),
        ("g.py", "idna"),
        ("h.py", "punycode"),
    ]) {
        assert!(
            line.starts_with(&format!("{file}:1:1: guardlint/syntax-error"))
                && line.contains(encoding),
            "{lines:?}"
        );
    }
    assert!(
        lines[4].starts_with("e.py:2:11: local/dynamic"),
        "{lines:?}"
    );
    assert!(
        lines[5].starts_with("f.py:2:11: local/dynamic"),
        "{lines:?}"
    );
}

#[test]
fn code_that_is_nested_too_deeply_is_reported_and_the_rest_is_checked() {
    let deep = 100_000;
    let sum = format!("x = 1\ny = {}1\n", "1 + ".repeat(deep));
    let brackets = format!("x = {}1{}\n", "(".repeat(deep), ")".repeat(deep));
    let calls = format!("x = f{}\n", "()".repeat(deep));
    let lambdas = format!("x = {}1\n", "lambda a, b: ".repeat(deep));
    // Long, but not deep.
    let list = format!("x = [{}]\n", "-1, f(2), ".repeat(deep));
    let notebook = |cell: &str| {
        format!(
            r#"{{"cells": [{{"cell_type": "code", "execution_count": null, "metadata": {{}},
                "outputs": [], "source": {cell:?}}}],
                "metadata": {{}}, "nbformat": 4, "nbformat_minor": 4}}"#
        )
    };
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", &sum),
        ("b.py", &brackets),
        ("c.py", &calls),
        ("d.py", &lambdas),
        ("e.py", &list),
        ("f.py", "from a import x\ngetattr(1, 'a')\n"),
        // Within the limits, this must not run out of stack.
        (
            "g.py",
            &format!(
                "x = {}{}{}\n",
                "max(1, ".repeat(990),
                "-".repeat(9000) + "1",
                ")".repeat(990)
            ),
        ),
        (
            "h.py",
            &format!("x = {}\n", "print + ".repeat(9000) + "print"),
        ),
        ("i.ipynb", &notebook(&sum)),
        ("j.ipynb", &notebook("!ls\ngetattr(1, 'a')\n")),
    ]);
    // A notebook is only checked when it is named.
    let outcome = run(folder.path(), &["check", ".", "i.ipynb", "j.ipynb"]);
    let lines: Vec<&str> = outcome.out.lines().take(7).collect();
    for (line, path) in lines.iter().zip(["a.py", "b.py", "c.py", "d.py"]) {
        assert!(
            line.starts_with(path) && line.contains("nested too deeply"),
            "{lines:?} {}",
            outcome.err
        );
    }
    assert!(lines[4].starts_with("f.py:2:1: local/dynamic"), "{lines:?}");
    assert!(
        lines[5].starts_with("i.ipynb:1:1:")
            && lines[5].contains("the code on line 2 is nested too deeply"),
        "{lines:?}"
    );
    assert!(
        lines[6].starts_with("j.ipynb:2:1: local/dynamic"),
        "{lines:?}"
    );
}

/// A notebook whose code cells hold these texts.
fn notebook_of(cells: &[&str]) -> String {
    let cells: Vec<String> = cells
        .iter()
        .map(|cell| {
            format!(
                r#"{{"cell_type": "code", "execution_count": null, "metadata": {{}},
                    "outputs": [], "source": {cell:?}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"cells": [{}], "metadata": {{}}, "nbformat": 4, "nbformat_minor": 4}}"#,
        cells.join(", ")
    )
}

#[test]
fn an_error_does_not_hide_code_that_is_nested_too_deeply() {
    let deep = format!("y = {}1\n", "-".repeat(100_000));
    let mut files = vec![
        ("guardlint.toml".to_owned(), BAN.to_owned()),
        ("z.py".to_owned(), "getattr(1, 'a')\n".to_owned()),
    ];
    // Each of these can make the parser read on in another way than the tokens alone say.
    let broken = [
        "f'{a;a '''\n",
        "t\"{a;a \"\"\"\n",
        "f'{f\"{a;a \"\"\" '\n",
        "f'{a:{b;b '''\n",
        "f'{{1: a;a '''\n",
        "f'{a b \"\"\"\n",
        "x = (\n",
        "x = [\n",
        "x = {\n",
    ];
    for (number, broken) in broken.iter().enumerate() {
        files.push((format!("a{number}.py"), format!("{broken}{deep}")));
    }
    // For the parser, the third line is a command.
    let command = format!("f(a\ndef g(): pass\n!echo '''\n{deep}");
    files.push(("b0.ipynb".to_owned(), notebook_of(&[&command])));
    files.push((
        "b1.ipynb".to_owned(),
        notebook_of(&["x = '''\n", "x = 1\n", &deep]),
    ));
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let folder = project(&files);
    let outcome = run(folder.path(), &["check", ".", "b0.ipynb", "b1.ipynb"]);
    let has = |path: &str, text: &str| {
        outcome
            .out
            .lines()
            .any(|line| line.starts_with(path) && line.contains(text))
    };
    for (path, text) in &files[2..] {
        assert!(
            has(path, "nested too deeply"),
            "{path} {:?} {}",
            &text[..20],
            outcome.err
        );
    }
    assert!(has("b1.ipynb", "on line 5 is"));
    assert!(has("z.py:1:1", "local/dynamic"));
}

#[cfg(unix)]
#[test]
fn hidden_and_linked_files_are_checked_only_when_named() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", ""),
        (".hidden/b.py", "getattr(1, 'a')\n"),
    ]);
    for (from, to) in [(".hidden", "linked"), (".hidden/b.py", "c.py")] {
        std::os::unix::fs::symlink(from, folder.path().join(to)).unwrap();
    }
    assert_eq!(run(folder.path(), &["check"]).out, "0 problems in 1 file\n");
    for path in [".hidden", "linked", "c.py"] {
        let out = run(folder.path(), &["check", path]).out;
        assert!(out.ends_with("1 problem in 1 file\n"), "{path}: {out}");
    }
}

#[test]
fn naming_each_file_finds_the_same_as_checking_the_project() {
    let config = format!("include = [\"src\", \"tool\"]\nexclude = [\"src/gen\"]\n{BAN}");
    let bad = "getattr(1, 'a')\n";
    let script = format!("#!/usr/bin/env python3\n{bad}");
    let uv_script = format!("#!/usr/bin/env -S uv run --script\n{bad}");
    let names = [
        "src/a.py",
        "src/b.pyi",
        "src/window.pyw",
        "src/kept/c.py",
        "src/gen/d.py",
        "tests/t.py",
    ];
    let mut files = vec![("guardlint.toml", config.as_str())];
    files.extend(names.map(|name| (name, bad)));
    files.extend([
        ("tool", script.as_str()),
        ("src/run", script.as_str()),
        ("src/script", uv_script.as_str()),
        ("src/shell", "#!/bin/sh\necho python\n"),
        ("src/bash", "#!/opt/python-tools/bin/bash\necho python\n"),
        ("src/LICENSE", "getattr(1, 'a')\n"),
        ("src/.gitignore", "kept\nbuilt.py\n"),
    ]);
    let folder = project(&files);
    git(folder.path(), &["init", "-q"]);
    git(folder.path(), &["add", "-f", "."]);
    // Ignored and not tracked.
    fs::write(folder.path().join("src/built.py"), bad).unwrap();

    let whole = run(folder.path(), &["check"]);
    let found: Vec<&str> = whole
        .out
        .lines()
        .filter(|line| line.contains(": local/dynamic: `"))
        .filter_map(|line| line.split(':').next())
        .collect();
    let expected = [
        "src/a.py",
        "src/b.pyi",
        "src/kept/c.py",
        "src/run",
        "src/script",
        "src/window.pyw",
        "tool",
    ];
    assert_eq!(found, expected, "{}{}", whole.out, whole.err);

    let mut arguments = vec!["check"];
    arguments.extend(names);
    arguments.extend(["tool", "src/run", "src/script"]);
    let each = run(folder.path(), &arguments);
    assert_eq!(each.out, whole.out);
    assert!(each.err.contains("1 file was named but"), "{}", each.err);

    let only_outside = run(folder.path(), &["check", "tests/t.py"]);
    assert_eq!(only_outside.code, 0, "{}", only_outside.out);
    assert_eq!(run(folder.path(), &["check", "tests"]).code, 1);
}

#[test]
fn stubs_and_windows_scripts_are_checked() {
    let code = "getattr(1, 'a')\n";
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.pyi", code),
        ("b.pyw", code),
        ("c.txt", code),
        ("d.wsgi", code),
        ("e.tac", code),
        ("f.cgi", &format!("#!/usr/bin/env python3\n{code}")),
        ("g.cgi", "#!/usr/bin/perl\nuse strict;\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    for file in ["a.pyi:1:", "b.pyw:1:", "d.wsgi:1:", "e.tac:1:", "f.cgi:2:"] {
        assert!(outcome.out.contains(file), "{}", outcome.out);
    }
    assert!(outcome.out.ends_with("5 problems in 5 files\n"));
}

#[test]
fn a_file_that_was_checked_with_its_folder_is_not_said_to_be_left_out() {
    let folder = project(&[
        ("guardlint.toml", "include = ['src']\n"),
        ("src/a.py", ""),
        ("tests/a.py", ""),
        ("other/a.py", ""),
    ]);
    let both = run(folder.path(), &["check", "tests/a.py", "tests"]);
    assert_eq!((both.code, both.err.as_str()), (0, ""));
    let other = run(folder.path(), &["check", "tests", "other/a.py"]);
    assert!(
        other.err.contains("1 file was named but not checked"),
        "{}",
        other.err
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_that_may_be_python_is_not_passed_over_in_silence() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let folder = project(&[("guardlint.toml", BAN), ("a.py", ""), ("run", "x")]);
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.py");
    fs::write(folder.path().join(name), "getattr(1, 'a')\n").unwrap();
    // Neither of these can be Python.
    for name in [&b"caf\xe9.png"[..], b".hid\xe9.txt"] {
        fs::write(folder.path().join(std::ffi::OsStr::from_bytes(name)), "").unwrap();
    }
    git(folder.path(), &["init", "-q"]);
    git(folder.path(), &["add", "."]);
    fs::write(folder.path().join(".gitignore"), "caf*\n").unwrap();
    let secret = folder.path().join("run");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    let err = run(folder.path(), &["check"]).err;
    assert!(err.contains("`caf\u{fffd}.py` or its name"), "{err}");
    assert!(!err.contains(".png") && !err.contains(".txt"), "{err}");
    let twice = run(folder.path(), &["check", ".", "."]).err;
    assert_eq!(twice.matches(".py` or its name").count(), 1, "{twice}");
    // An administrator can read everything.
    if fs::read(&secret).is_err() {
        assert!(err.contains("`run` or its name"), "{err}");
    }
}

#[test]
fn a_folder_without_python_files_is_not_passed_over_in_silence() {
    let folder = project(&[
        ("guardlint.toml", "include = ['src', 'tests']\n"),
        ("src/readme.txt", ""),
        ("tests/a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(
        outcome.err.contains("no Python files to check in `src`"),
        "{}",
        outcome.err
    );
}

#[cfg(unix)]
#[test]
fn what_is_neither_a_file_nor_a_folder_is_an_error() {
    let folder = project(&[("a.py", "")]);
    let outcome = run(folder.path(), &["check", "/dev/null"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome.err.contains("neither a file nor a folder"),
        "{}",
        outcome.err
    );
}

#[test]
fn hidden_files_that_git_tracks_are_part_of_the_project() {
    let bad = "getattr(1, 'a')\n";
    let script = format!("#!/usr/bin/env python3\n{bad}");
    let settings = format!("exclude = ['src/.gen']\n{BAN}");
    let folder = project(&[
        ("guardlint.toml", settings.as_str()),
        (".gitignore", ".listed\n"),
        (".github/scripts/release.py", bad),
        (".github/run", &script),
        (".listed/a.py", bad),
        ("src/.gen/b.py", bad),
        ("src/.hidden.py", bad),
        ("src/c.py", bad),
    ]);
    git(folder.path(), &["init", "-q"]);
    git(folder.path(), &["add", "-f", "."]);
    // Not tracked, like most of what tools keep in hidden folders.
    fs::create_dir(folder.path().join(".tox")).unwrap();
    fs::write(folder.path().join(".tox/d.py"), bad).unwrap();

    let whole = run(folder.path(), &["check"]);
    let tracked = [
        ".github/run",
        ".github/scripts/release.py",
        ".listed/a.py",
        "src/.hidden.py",
        "src/c.py",
    ];
    let found: Vec<&str> = whole
        .out
        .lines()
        .filter(|line| line.contains(": local/dynamic: `"))
        .filter_map(|line| line.split(':').next())
        .collect();
    assert_eq!(found, tracked, "{}{}", whole.out, whole.err);

    // As pre-commit does.
    let mut arguments = vec!["check", "src/.gen/b.py"];
    arguments.extend(tracked);
    assert_eq!(run(folder.path(), &arguments).out, whole.out);
    // From another folder, and below a hidden one.
    let src = run(folder.path(), &["check", "src"]).out;
    assert!(src.ends_with("2 problems in 2 files\n"), "{src}");
    let hidden = run(folder.path(), &["check", ".github"]).out;
    assert!(hidden.ends_with("2 problems in 2 files\n"), "{hidden}");
}

#[test]
fn hidden_files_that_git_cannot_list_are_a_note() {
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    git(folder.path(), &["init", "-q"]);
    fs::write(folder.path().join(".git/index"), "damaged").unwrap();
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.out.contains("a.py:1:1"), "{}", outcome.out);
    let note = "because git could not list them";
    assert!(outcome.err.contains(note), "{}", outcome.err);
}

#[test]
fn old_violations_in_hidden_files_can_be_recorded() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        (".github/a.py", "getattr(1, 'a')\n"),
    ]);
    git(folder.path(), &["init", "-q"]);
    git(folder.path(), &["add", "."]);
    let outcome = run(folder.path(), &["baseline", "--allow-more"]);
    assert!(outcome.out.contains("recorded 1"), "{}", outcome.err);
    assert_eq!(run(folder.path(), &["check", ".github/a.py"]).code, 0);
    let exact = run(folder.path(), &["check", "--exact-baseline"]);
    assert_eq!(exact.code, 0, "{}", exact.out);
}
