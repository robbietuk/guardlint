//! Where settings come from, and mistakes in them.

use std::fs;

use super::{BAN, PLUGIN, project, run};

#[test]
fn a_rule_can_be_allowed_in_some_paths_and_have_its_own_message() {
    let config = format!(
        "{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"plugins\", \"*_loader.py\"]\nmessage = \"Ask first.\"\n"
    );
    let folder = project(&[
        ("guardlint.toml", &config),
        ("plugins/a.py", "getattr(1, 'a')"),
        ("the_loader.py", "getattr(1, 'a')"),
        ("b.py", "getattr(1, 'a')"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.contains("1 problem in 3 files"),
        "{}",
        outcome.out
    );
    assert!(
        outcome.out.contains("local/dynamic: Ask first."),
        "{}",
        outcome.out
    );
}

#[test]
fn mistakes_in_the_configuration_are_errors() {
    for (config, expected) in [
        (
            "[[ban]]\nid='x'\nnames=['builtins.getatr']\nmessage='No.'",
            "does not exist",
        ),
        (
            "[[ban]]\nid='x'\nnames=['get attr']\nmessage='No.'",
            "not a dotted Python name",
        ),
        ("[[ban]]\nid='x'\nnames=['json.loads']\nmesage=''", "mesage"),
        (
            "[[pattern]]\nid='x'\nmatch='def ('\nmessage='No.'",
            "not valid Python",
        ),
        (
            "[[ban]]\nid='x'\nnames=['builtins.getattr']\nmessage=' '",
            "say what to do instead",
        ),
        (
            "[[pattern]]\nid='x'\nmatch='print()'\nmessage=''",
            "say what to do instead",
        ),
        (
            "[[text]]\nid='x'\nregex='a'\nmessage=''",
            "say what to do instead",
        ),
        (
            "[rules.\"typing/no-any\"]\nmessage=''",
            "say what to do instead",
        ),
        (
            "[[text]]\nid='x'\nregex='('\nmessage='No.'",
            "text rule `x`",
        ),
        ("[rules.\"local/none\"]\n", "does not exist"),
        ("ignore = ['typo']", "not a rule or a plugin"),
        ("selct = []", "selct"),
    ] {
        let folder = project(&[("guardlint.toml", config), ("a.py", "")]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 2, "{config}: {}", outcome.out);
        assert!(outcome.err.contains(expected), "{config}: {}", outcome.err);
    }
}

#[test]
fn a_removed_rule_says_what_to_use_instead() {
    let cast = "typing/no-cast";
    let ruff = "Ruff's `TID251`";
    let init = "attributes/no-defined-outside-init";
    let pyrefly = "`implicitly-defined-attribute = true`";
    let project = |config: &str| project(&[("guardlint.toml", config), ("a.py", "x = 1\n")]);
    for (config, rule, place, instead) in [
        (format!("select = ['{cast}']"), cast, "`select`", ruff),
        (
            format!("extend-select = ['{init}']"),
            init,
            "`extend-select`",
            pyrefly,
        ),
        (format!("ignore = ['{cast}']"), cast, "`ignore`", ruff),
        (
            format!("[rules.\"{init}\"]\nallow-in = ['a.py']"),
            init,
            "`[rules]`",
            pyrefly,
        ),
    ] {
        let outcome = run(project(&config).path(), &["check"]);
        assert_eq!(outcome.code, 2, "{config}: {}", outcome.out);
        for part in [place, rule, "was removed", instead] {
            assert!(outcome.err.contains(part), "{config}: {}", outcome.err);
        }
    }
    let outcome = run(project("").path(), &["check", "--select", cast]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("`--select` names `typing/no-cast`"),
        "{}",
        outcome.err
    );

    let source = format!("x = 1  # guardlint: ignore[{cast}] the stub is wrong\n");
    let folder = super::project(&[("guardlint.toml", ""), ("a.py", &source)]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1);
    for part in ["guardlint/bad-ignore", cast, "was removed", ruff] {
        assert!(outcome.out.contains(part), "{}", outcome.out);
    }
}

#[test]
fn examples_are_tests() {
    let config = |bad: &str, good: &str| format!("{BAN}bad = [{bad}]\ngood = [{good}]\n");
    let folder = project(&[("guardlint.toml", &config("'getattr(1, \"a\")'", "'x.a'"))]);
    let outcome = run(folder.path(), &["test", "--select", "local"]);
    assert_eq!(
        (outcome.code, outcome.out.as_str()),
        (0, "2 examples checked, 0 failed\n")
    );

    let folder = project(&[(
        "guardlint.toml",
        &config("'x.a'", "'getattr(1, \"a\")', 'def ('"),
    )]);
    let outcome = run(folder.path(), &["test", "--select", "local"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.contains("was not flagged"), "{}", outcome.out);
    assert!(
        outcome.out.contains("was flagged on line 1"),
        "{}",
        outcome.out
    );
    assert!(
        outcome.out.contains("could not be parsed"),
        "{}",
        outcome.out
    );
}

#[test]
fn settings_can_live_in_pyproject_and_are_found_from_a_subfolder() {
    let config = BAN
        .replace("select", "[tool.guardlint]\nselect")
        .replace("[[ban]]", "[[tool.guardlint.ban]]");
    let folder = project(&[("pyproject.toml", &config), ("src/a.py", "getattr(1, 'a')")]);
    let outcome = run(&folder.path().join("src"), &["check", "a.py"]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.out.starts_with("src/a.py:1:1: local/dynamic"),
        "{}",
        outcome.out
    );
}

#[test]
fn a_ban_on_a_bare_builtin_says_what_to_write() {
    let config = BAN.replace("builtins.getattr", "getattr");
    let folder = project(&[("guardlint.toml", &config), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("`builtins.getattr`"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_broken_pyproject_above_the_project_is_an_error_only_when_it_is_about_guardlint() {
    for (above, code) in [("[project\n", 1), ("[tool.guardlint\n", 2)] {
        let folder = project(&[
            ("pyproject.toml", above),
            ("a/pyproject.toml", "[project]\nname = \"a\"\n"),
            ("a/a.py", "getattr(1, 'x')\n"),
        ]);
        let outcome = run(&folder.path().join("a"), &["check"]);
        assert_eq!(outcome.code, code, "{}{}", outcome.out, outcome.err);
    }
}

#[test]
fn a_configuration_given_through_a_parent_folder_works_the_same() {
    let config = format!("{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"pkg/old.py\"]\n");
    let folder = project(&[
        ("guardlint.toml", &config),
        ("pkg/old.py", "getattr(1, 'x')\n"),
        ("pkg/deep/recorded.py", "getattr(1, 'x')\n"),
    ]);
    assert_eq!(run(folder.path(), &["baseline", "--allow-more"]).code, 0);
    let inside = folder.path().join("pkg/deep");
    let outcome = run(
        &inside,
        &["check", "--config", "../../guardlint.toml", ".."],
    );
    assert_eq!(
        outcome.out, "0 problems in 2 files, and 1 recorded earlier\n",
        "{}",
        outcome.err
    );
}

#[test]
fn a_star_in_a_path_stays_in_one_folder() {
    let files = [
        ("pkg/a.py", "getattr(1, 'x')\n"),
        ("pkg/deep/b.py", "getattr(1, 'x')\n"),
    ];
    for (exclude, count) in [
        ("pkg/*.py", 1),
        ("pkg/**/*.py", 0),
        ("*/*.py", 1),
        ("**/b.py", 1),
        ("p*", 0),
    ] {
        let folder = project(&files);
        fs::write(
            folder.path().join("guardlint.toml"),
            format!("exclude = [\"{exclude}\"]"),
        )
        .unwrap();
        let outcome = run(folder.path(), &["check", "pkg/a.py", "pkg/deep/b.py"]);
        assert_eq!(
            outcome.out.matches("no-dynamic-access: `").count(),
            count,
            "{exclude}"
        );
    }
}

#[test]
fn a_path_with_braces_or_brackets_matches_itself() {
    for (name, pattern) in [
        ("{{cookiecutter.slug}}", "{{cookiecutter.slug}}"),
        ("{{cookiecutter.slug}}", "./{{cookiecutter.slug}}/"),
        ("{{cookiecutter.slug}}", "{{cookiecutter.slug}}/deep/*.py"),
        ("{{cookiecutter.slug}}", "**/{{cookiecutter.slug}}/**/a.py"),
        ("[slug]", "[slug]"),
        // They still have their meaning as a pattern.
        ("one", "{one,two}"),
        ("one", "[no]ne"),
        // This is not a valid pattern, so it has to be written in another way.
        ("[my-app]", "[[]my-app[]]"),
        // On Windows, a backslash separates folders.
        #[cfg(not(windows))]
        ("[my-app]", r"\\[my-app\\]"),
    ] {
        let file = format!("{name}/deep/a.py");
        for (settings, allowed) in [
            (format!("exclude = [\"{pattern}\"]\n{BAN}"), true),
            (
                format!("{BAN}\n[rules.\"local/dynamic\"]\nallow-in = [\"{pattern}\"]\n"),
                true,
            ),
            (
                format!("{BAN}\n[rules.\"local/dynamic\"]\nonly-in = [\"{pattern}\"]\n"),
                false,
            ),
        ] {
            let folder = project(&[
                ("guardlint.toml", &settings),
                (&file, "getattr(1, 'x')\n"),
                ("other/a.py", "getattr(1, 'x')\n"),
            ]);
            let outcome = run(folder.path(), &["check"]);
            assert_eq!(outcome.err, "", "{settings}");
            let is_reported = outcome.out.contains(&format!("{file}:1:1: local/dynamic"));
            assert_eq!(is_reported, !allowed, "{settings}{}", outcome.out);
            // Where the pattern does not match, it is the other way round.
            let is_reported = outcome.out.contains("other/a.py:1:1: local/dynamic");
            assert_eq!(is_reported, allowed, "{settings}{}", outcome.out);
        }
    }
    let folder = project(&[("guardlint.toml", "exclude = [\"[my-app]\"]"), ("a.py", "")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2);
    assert!(outcome.err.contains("`[[]`"), "{}", outcome.err);
}

#[test]
fn a_subproject_without_settings_uses_the_ones_above_it() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("packages/a/pyproject.toml", "[project]\nname = \"a\"\n"),
        ("packages/a/a.py", "getattr(1, 'x')\n"),
        (
            "packages/b/pyproject.toml",
            "[tool.guardlint]\nselect = [\"comments\"]\n",
        ),
        ("packages/b/b.py", "getattr(1, 'x')\n"),
    ]);
    let inside = run(&folder.path().join("packages/a"), &["check"]);
    assert_eq!(inside.code, 1, "{}{}", inside.out, inside.err);
    assert!(
        inside.out.contains("packages/a/a.py:1:1:"),
        "{}",
        inside.out
    );
    let own = run(&folder.path().join("packages/b"), &["check"]);
    assert_eq!(own.code, 0, "{}{}", own.out, own.err);
}

#[test]
fn a_project_is_checked_with_its_own_settings_from_outside() {
    let folder = project(&[
        ("one/guardlint.toml", BAN),
        ("one/src/a.py", "getattr(1, 'a')\nhasattr(1, 'a')\n"),
        ("two/guardlint.toml", BAN),
        ("two/a.py", "x = 1\n"),
        ("loose.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "one/src"]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.out.starts_with("src/a.py:1:1: local/dynamic")
            && outcome.out.ends_with("1 problem in 1 file\n"),
        "{}",
        outcome.out
    );
    assert!(outcome.err.contains("guardlint.toml"), "{}", outcome.err);
    // Another project's settings do not hide it either.
    let outcome = run(&folder.path().join("two"), &["check", "../one"]);
    assert!(outcome.out.contains("local/dynamic"), "{}", outcome.out);
    // One run has one set of rules, and a file must not be judged by what it is checked with.
    for other in ["two", "loose.py"] {
        let outcome = run(folder.path(), &["check", "one", other]);
        assert_eq!(outcome.code, 2);
        assert!(
            outcome.err.contains("--config") && outcome.err.contains(other),
            "{}",
            outcome.err
        );
    }
}

#[test]
fn settings_that_a_run_passes_over_are_named() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("inner/pyproject.toml", "[tool.guardlint]\nselect = []\n"),
        ("inner/a.py", "getattr(1, 'a')\n"),
        ("b.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check", "inner/a.py"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.err.contains("not used"), "{}", outcome.err);
    // A path that does not exist is not one without settings.
    let outcome = run(folder.path(), &["check", "inner/a.py", "typo.py"]);
    assert!(outcome.err.contains("no such file"), "{}", outcome.err);
    // The settings of the current folder are the ones passed over here.
    let outcome = run(&folder.path().join("inner"), &["check", ".."]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.err.contains("not used"), "{}", outcome.err);
    assert_eq!(run(folder.path(), &["check", "b.py"]).err, "");
}

#[test]
fn path_patterns_that_match_nothing_are_named() {
    let config = format!(
        r#"exclude = ["odl", "old/*.py", "present"]
{BAN}
[rules."local/dynamic"]
allow-in = ["a.py", "**/laoder.py"]
[rules."attributes/no-dynamic-access"]
allow-in = ["off/**"]
"#
    );
    let folder = project(&[
        ("guardlint.toml", &config),
        ("a.py", "getattr(1, 'a')\n"),
        ("old/a.py", "x = 1\n"),
        ("present/notes.txt", ""),
    ]);
    for arguments in [&["check"][..], &["check", "."], &["baseline"]] {
        let err = run(folder.path(), arguments).err;
        assert!(
            err.contains("`odl`") && err.contains("`**/laoder.py`"),
            "{err}"
        );
        assert_eq!(err.lines().count(), 2, "{err}");
    }
    // Part of the project says nothing about the rest.
    assert_eq!(run(folder.path(), &["check", "a.py"]).err, "");
    // `include` leaves files out, but pre-commit can still name them.
    let config = r#"
include = ["src"]
exclude = ["tests/gen_*.py", "**/node_modules", "**/.venv", "web/.venv/**", "*/*.log", ".github/scripts/*.py", "build/gen_*.py", "build/sub/**", "**/build/*.py"]
[rules."attributes/no-dynamic-access"]
allow-in = ["tests/*_loader.py"]
"#;
    let folder = project(&[
        ("guardlint.toml", config),
        ("src/a.py", ""),
        ("tests/gen_a.py", ""),
        ("tests/a_loader.py", ""),
        (".gitignore", "node_modules\n*.log\nbuild\n"),
        (".github/scripts/a.py", ""),
        ("build/a.py", ""),
        ("web/node_modules/a.py", ""),
        ("web/.venv/a.py", ""),
        ("web/a.log", ""),
    ]);
    assert_eq!(run(folder.path(), &["check"]).err, "");
    // A folder that only starts the same is another one.
    fs::write(
        folder.path().join("guardlint.toml"),
        "exclude = ['builds/*.py']\n",
    )
    .unwrap();
    let err = run(folder.path(), &["check"]).err;
    assert!(err.contains("`builds/*.py`"), "{err}");
}

#[test]
fn settings_that_switch_every_rule_off_are_an_error() {
    let ban = BAN.replace("select = []", "ignore = [\"all\"]");
    for config in [
        "select = ['python']\nignore = ['python']\n[python-plugins]\npaths = ['rules.py']",
        "select = []\n",
        "ignore = [\"all\"]\n",
        &ban,
    ] {
        let folder = project(&[("guardlint.toml", config), ("a.py", "getattr(1, 'a')\n")]);
        for command in ["check", "baseline", "exceptions"] {
            let outcome = run(folder.path(), &[command]);
            assert_eq!(outcome.code, 2, "{command} {config}");
            assert!(
                outcome.err.contains("no rule is running"),
                "{}",
                outcome.err
            );
        }
        assert_eq!(run(folder.path(), &["rules"]).code, 0);
        let chosen = run(folder.path(), &["check", "--select", "attributes"]);
        assert_eq!(chosen.code, 1, "{}", chosen.err);
    }
}

#[test]
fn the_projects_own_rules_without_findings_are_listed() {
    let ban = |id: &str, name: &str| {
        format!("[[ban]]\nid = '{id}'\nnames = ['builtins.{name}']\nmessage = 'No.'\n")
    };
    let settings = [
        // A built-in rule that finds nothing is not listed.
        "select = ['exceptions']\nignore = ['local/off']\n".to_string(),
        ban("found", "print"),
        ban("excepted", "input"),
        ban("allowed", "open"),
        ban("recorded", "exec"),
        ban("off", "id"),
        ban("silent", "eval"),
        ban("elsewhere", "compile"),
        "[[pattern]]\nid = 'shape'\nmatch = 'assert $X, $X'\nmessage = 'No.'\n".to_string(),
        "[[text]]\nid = 'words'\nregex = 'qqq'\nmessage = 'No.'\n".to_string(),
        "[[layer]]\nid = 'model'\npaths = ['model']\nmay-import = []\n".to_string(),
        "[[layer]]\nid = 'view'\npaths = ['view']\nmay-import = []\n".to_string(),
        "[python-plugins]\npaths = ['rules.py']\n".to_string(),
        "[rules.'local/allowed']\nallow-in = ['view']\n".to_string(),
        "[rules.'local/elsewhere']\nonly-in = ['model']\n".to_string(),
    ]
    .concat();
    let folder = project(&[
        ("guardlint.toml", &settings),
        ("rules.py", &PLUGIN.replace("CODE", "return []")),
        ("model/a.py", "import view.b\nexec('')\n"),
        ("view/__init__.py", ""),
        (
            "view/b.py",
            "print(1)\ninput()  # guardlint: ignore[local/excepted] asks a person\nopen('x')\ncompile('')\n",
        ),
    ]);
    let recorded = run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(recorded.code, 0, "{}", recorded.err);
    // What was recorded and is gone shows that the rule was of use.
    std::fs::write(folder.path().join("model/a.py"), "import view.b\n").unwrap();

    let listed = |more: &[&str]| {
        let outcome = run(
            folder.path(),
            &[&["rules", "--without-findings"], more].concat(),
        );
        assert_eq!(outcome.code, 0, "{}", outcome.err);
        assert_eq!(outcome.err, "");
        outcome.out
    };
    let ids = |out: &str| -> Vec<String> {
        out.lines()
            .filter_map(|line| Some(line.strip_prefix("  ")?.split(' ').next()?.to_string()))
            .collect()
    };
    let all = listed(&[]);
    assert_eq!(
        ids(&all),
        [
            "local/silent",
            "local/elsewhere",
            "local/shape",
            "local/words",
            "local/view",
            "python/noisy",
        ],
        "{all}"
    );
    assert!(
        all.contains("it may be the reason that nothing is there"),
        "{all}"
    );
    assert_eq!(ids(&listed(&["--select", "python"])), ["python/noisy"]);
    let none = listed(&["--select", "local/found"]);
    assert!(none.contains("finds something"), "{none}");
    let none = listed(&["--select", "exceptions"]);
    assert!(none.contains("No rule of the project's own"), "{none}");
}

#[test]
fn two_places_with_settings_in_one_folder_are_an_error() {
    let pyproject = "[tool.guardlint]\nselect = [\"attributes\"]\n";
    let folder = project(&[
        ("pyproject.toml", pyproject),
        ("guardlint.toml", ""),
        ("a.py", "getattr(1, 'a')\n"),
        ("sub/b.py", "getattr(1, 'a')\n"),
    ]);
    for arguments in [
        &["check"][..],
        &["check", "sub"],
        &["check", "sub/b.py"],
        &["rules"],
    ] {
        let outcome = run(folder.path(), arguments);
        assert_eq!(outcome.code, 2, "{arguments:?}");
        assert!(
            outcome.err.contains("both have settings"),
            "{}",
            outcome.err
        );
    }
    // Naming one is a choice.
    let named = run(folder.path(), &["check", "--config", "guardlint.toml"]);
    assert_eq!(named.code, 1, "{}", named.err);
    // Other tools' settings are fine, and so are those of a folder further up.
    fs::write(folder.path().join("pyproject.toml"), "[tool.ruff]\n").unwrap();
    assert_eq!(run(folder.path(), &["check"]).code, 1);
    fs::write(folder.path().join("pyproject.toml"), pyproject).unwrap();
    fs::remove_file(folder.path().join("guardlint.toml")).unwrap();
    fs::write(folder.path().join("sub/guardlint.toml"), "").unwrap();
    assert_eq!(run(&folder.path().join("sub"), &["check"]).code, 1);
    // From above, a folder's own settings are not used, whether there is one file or two.
    fs::write(folder.path().join("guardlint.toml"), "").unwrap();
    fs::write(folder.path().join("pyproject.toml"), "").unwrap();
    fs::write(folder.path().join("sub/pyproject.toml"), pyproject).unwrap();
    let outcome = run(folder.path(), &["check", "sub"]);
    assert!(outcome.err.contains("are not used"), "{}", outcome.err);
}

#[test]
fn a_broken_pyproject_beside_the_settings_is_mentioned() {
    let folder = project(&[
        ("guardlint.toml", ""),
        ("pyproject.toml", "[project\n"),
        ("a.py", "x = 1\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(
        outcome.err.contains("pyproject.toml can't be read")
            && outcome.err.contains("`requires-python`"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_pattern_without_anything_to_match_is_mentioned() {
    let pattern = "[[pattern]]\nid = 'a'\nmatch = []\nmessage = 'No.'\n";
    let folder = project(&[("guardlint.toml", pattern), ("a.py", "x = 1\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let note = "`match` of the pattern `a` is empty, so it never finds anything";
    assert!(outcome.err.contains(note), "{}", outcome.err);
}

#[cfg(unix)]
#[test]
fn settings_that_cannot_be_read_are_an_error_and_not_the_defaults() {
    for name in ["guardlint.toml", "guardlint-baseline.json"] {
        let folder = project(&[("a.py", "x = 1\n")]);
        std::os::unix::fs::symlink("missing", folder.path().join(name)).unwrap();
        let outcome = run(folder.path(), &["check", "a.py"]);
        assert_eq!(outcome.code, 2, "{name}: {}", outcome.out);
        assert!(outcome.err.contains(name), "{name}: {}", outcome.err);
    }
    let folder = project(&[("a.py", "x = 1\n"), ("guardlint.toml/x", "")]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
}

#[cfg(unix)]
#[test]
fn a_pyproject_that_is_a_broken_link_is_passed_over_with_a_note() {
    let link = |folder: &std::path::Path| {
        std::os::unix::fs::symlink("missing", folder.join("pyproject.toml")).unwrap();
    };
    let says = |outcome: &super::Outcome, folder: &str| {
        let note = format!("{folder}/pyproject.toml is a broken link or can't be read as a file");
        assert_eq!(outcome.err.matches(&note).count(), 1, "{}", outcome.err);
        assert_eq!(outcome.err.lines().count(), 1, "{}", outcome.err);
    };
    // The defaults are used.
    let folder = project(&[("sub/a.py", "x = 1\n"), ("sub/b.py", "")]);
    let sub = folder.path().join("sub");
    link(&sub);
    for (here, arguments) in [
        (sub.as_path(), &["check"][..]),
        (&sub, &["check", "a.py", "b.py"]),
        (&sub, &["rules"]),
        (folder.path(), &["check", "sub"]),
    ] {
        let outcome = run(here, arguments);
        assert_eq!(outcome.code, 0, "{arguments:?}: {}", outcome.err);
        says(&outcome, "sub");
    }
    // The settings further up are used.
    fs::write(folder.path().join("guardlint.toml"), BAN).unwrap();
    fs::write(sub.join("a.py"), "getattr(x, 'a')\n").unwrap();
    let outcome = run(&sub, &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    says(&outcome, "sub");
    // Nothing is missed when the settings are nearer than the link, or were chosen.
    let chosen = run(&sub, &["check", "--config", "../guardlint.toml"]);
    assert_eq!((chosen.code, chosen.err.as_str()), (1, ""));
    fs::remove_file(sub.join("pyproject.toml")).unwrap();
    fs::rename(
        folder.path().join("guardlint.toml"),
        sub.join("guardlint.toml"),
    )
    .unwrap();
    link(folder.path());
    let nearer = run(&sub, &["check"]);
    assert_eq!((nearer.code, nearer.err.as_str()), (1, ""));
    // A folder of that name holds no settings either.
    let folder = project(&[("a.py", ""), ("pyproject.toml/x", "")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    says(&outcome, "");
}

#[test]
fn a_rule_can_be_limited_to_some_folders() {
    let settings = |rule: &str| {
        format!(
            "select = []\n{}[rules.\"local/dynamic\"]\n{rule}\n",
            BAN.trim_start().replace("select = []", "")
        )
    };
    let code = "getattr(x, 'a')\n";
    let files = |config: &str| {
        project(&[
            ("guardlint.toml", config),
            ("domain/a.py", code),
            ("domain/old/b.py", code),
            ("app/a.py", code),
        ])
    };
    let folder = files(&settings("only-in = ['domain']\nallow-in = ['domain/old']"));
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.contains("domain/a.py:1:1"),
        "{}{}",
        outcome.out,
        outcome.err
    );
    assert!(
        outcome.out.contains("1 problem in 3 files"),
        "{}",
        outcome.out
    );
    for (path, code) in [("app/a.py", 0), ("domain/a.py", 1)] {
        let outcome = run(folder.path(), &["check", path]);
        assert_eq!(outcome.code, code, "{path}: {}", outcome.err);
    }
    let listed = run(folder.path(), &["exceptions"]).out;
    assert!(
        listed.contains("local/dynamic is only running in: domain"),
        "{listed}"
    );

    let folder = files(&settings("only-in = ['domian']"));
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(outcome.err.contains("would never run"), "{}", outcome.err);

    let folder = files(&settings("only-in = ['domain', 'domian']"));
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(
        outcome.err.contains("`domian`, which matches none"),
        "{}",
        outcome.err
    );
}

const LAYERS: &str = r#"
select = []

[[layer]]
id = "model"
paths = ["src/app/model", "src/app/units.py"]
may-import = []

[[layer]]
id = "viewmodel"
paths = ["src/app/viewmodel"]
may-import = ["model"]

[[layer]]
id = "view"
paths = ["src/app/view"]
may-import = ["viewmodel"]
"#;

/// A project with a folder for each layer, `window` in the view, and `page` in the model.
fn layered(config: &str, window: &str, page: &str) -> tempfile::TempDir {
    project(&[
        ("guardlint.toml", config),
        ("src/app/__init__.py", ""),
        ("src/app/units.py", "MM = 1\n"),
        (
            "src/app/main.py",
            "import app.model.page\nimport app.view.window\n",
        ),
        ("src/app/model/__init__.py", ""),
        ("src/app/model/page.py", page),
        ("src/app/viewmodel/__init__.py", ""),
        (
            "src/app/viewmodel/book.py",
            "from app.model.page import Page\nfrom app.units import MM\n",
        ),
        ("src/app/view/__init__.py", ""),
        ("src/app/view/window.py", window),
    ])
}

#[test]
fn a_layer_imports_only_the_layers_it_names() {
    let good = "import app.viewmodel.book\nfrom ..viewmodel import book\nfrom . import window\n\
                import app.models\n";
    let folder = layered(LAYERS, good, "class Page: ...\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    let tested = run(folder.path(), &["test"]);
    assert_eq!(tested.code, 0, "{}{}", tested.out, tested.err);
    assert!(!tested.out.contains("warning"), "{}", tested.out);

    for line in [
        "import app.model",
        "import app.model.page as p",
        "from app.model.page import Page",
        "from app import model",
        "from ..model import page",
        "from .. import model as m",
        "from ..model.page import *",
        "from app.units import MM",
        "from app import units",
        "import src.app.model.page",
        "import importlib; importlib.import_module('app.model.page')",
        "import app; app.model",
    ] {
        let folder = layered(LAYERS, &format!("{line}\n"), "class Page: ...\n");
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 1, "{line}: {}{}", outcome.out, outcome.err);
        assert!(
            outcome.out.contains("view/window.py:1:")
                && outcome
                    .out
                    .contains("is in the layer `model`, which `view` may not import")
                && outcome.out.contains("1 problem in"),
            "{line}: {}",
            outcome.out
        );
    }

    let folder = layered(LAYERS, "", "from app.view.window import x\n");
    let outcome = run(folder.path(), &["check", "src/app/model/page.py"]);
    assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
    assert!(
        outcome.out.contains("may import none of the others"),
        "{}",
        outcome.out
    );
}

/// A model and a view that may not import each other.
fn two_layers(first: &str, model: &str, view: &str) -> String {
    format!(
        "{first}\nselect = []\n[[layer]]\nid = 'model'\npaths = {model}\nmay-import = []\n\
         [[layer]]\nid = 'view'\npaths = {view}\nmay-import = []\n"
    )
}

/// How many problems there are for each line in the view, which is in the file `window`.
fn in_view(files: &[(&str, &str)], window: &str, lines: &[(&str, usize)]) {
    let folder = project(files);
    for (line, expected) in lines {
        fs::write(folder.path().join(window), format!("{line}\n")).unwrap();
        // The project is in a folder with a name of its own where it is itself the package.
        let shop = folder.path().join("shop");
        let root = if shop.is_dir() { &shop } else { folder.path() };
        let outcome = run(root, &["check"]);
        let found = match expected {
            1 => outcome.out.contains("1 problem in"),
            many => outcome.out.contains(&format!("{many} problems in")),
        };
        assert!(
            found && !outcome.err.contains("warning"),
            "{line}: {}{}",
            outcome.out,
            outcome.err
        );
    }
}

#[test]
fn a_layer_is_found_by_every_name_that_its_folder_can_have() {
    // The project is the package itself.
    let config = two_layers("src = ['..']", "['model', 'types']", "['view']");
    in_view(
        &[
            ("shop/guardlint.toml", &config),
            ("shop/__init__.py", ""),
            ("shop/model/page.py", "class Page: ...\n"),
            ("shop/types/__init__.py", ""),
            ("shop/view/window.py", ""),
        ],
        "shop/view/window.py",
        &[
            ("from ..model import page", 1),
            ("from .. import model, types", 2),
            ("from ..model.page import Page", 1),
            ("import shop.model.page", 1),
            ("from shop import model", 1),
            ("import shop; shop.model.page", 1),
            ("import importlib; importlib.import_module('shop.model')", 1),
            ("from types import MappingProxyType", 0),
            ("import model", 0),
        ],
    );

    let config = two_layers("", "['model']", "['view']");
    in_view(
        &[
            ("guardlint.toml", &config),
            ("model/page.py", "class Page: ...\n"),
            ("view/window.py", ""),
        ],
        "view/window.py",
        &[
            ("from ..model import page", 1),
            ("from .. import model", 1),
            ("import model.page", 1),
        ],
    );

    // `src` is a package, or imports start in both.
    let config = two_layers("src = ['.']", "['src/model', 'src/http']", "['src/view']");
    in_view(
        &[
            ("guardlint.toml", &config),
            ("src/__init__.py", ""),
            ("src/model/page.py", ""),
            ("src/http/__init__.py", ""),
            ("src/view/window.py", ""),
        ],
        "src/view/window.py",
        &[
            ("from ..model import page", 1),
            ("import src.model.page", 1),
            ("import src; src.model.page", 1),
            ("from src import http", 1),
            ("import http.client", 0),
        ],
    );
    let config = two_layers(
        "src = ['src/app', 'src']",
        "['src/app/model']",
        "['src/app/view']",
    );
    in_view(
        &[
            ("guardlint.toml", &config),
            ("src/app/model/page.py", ""),
            ("src/app/view/window.py", ""),
        ],
        "src/app/view/window.py",
        &[
            ("from ..model import page", 1),
            ("import app.model.page", 1),
            ("import app; app.model.page", 1),
            ("from app import model", 1),
            ("import model.page", 1),
        ],
    );
}

#[test]
fn a_layer_with_no_certain_name_is_an_error_that_says_what_to_set() {
    for (src, model, packages, expected) in [
        (
            "",
            "libs/model",
            &["libs/model/__init__.py"][..],
            "Set `src = [\"libs\"]` if it is imported as `model`, or `src = [\".\"]`, the default, if it is \
             imported as `libs.model`",
        ),
        (
            "",
            "libs/core/src/core/model",
            &["libs/core/src/core/__init__.py"],
            "Set `src = [\"libs/core/src\"]` if it is imported as `core.model`, or `src = [\"libs/core/src\", \
             \".\"]` if it is also imported as `libs.core.src.core.model`",
        ),
        (
            "src = ['view']",
            "libs/core/src/core/model",
            &["libs/core/src/core/__init__.py"],
            "is outside `src`. Add the folder where its imports start to `src`, such as \"libs/core/src\" if it \
             is imported as `core.model`.",
        ),
        (
            "src = ['view']",
            "app/model",
            &[],
            "such as \"app\" if it is imported as `model`, or \".\" if it is imported as `app.model`.",
        ),
        (
            "",
            "src/my-ui/model",
            &[],
            "Set `src = [\"src/my-ui\"]` if it is imported as `model`.",
        ),
        (
            "",
            "apps/my-ui/model",
            &[],
            "Set `src = [\"apps/my-ui\"]` if it is imported as `model`.",
        ),
        (
            "src = ['.']",
            "apps/my-ui/model",
            &[],
            "Add \"apps/my-ui\" to `src` if it is imported as `model`",
        ),
        (
            "",
            "types",
            &[],
            "imported as `types`, which is also a module in the standard library",
        ),
        (
            "",
            "src/http",
            &["src/http/__init__.py"],
            "leave it out of the layers. If it is only imported as `src.http`, set `src = [\".\"]`",
        ),
    ] {
        let config = two_layers(src, &format!("['{model}']"), "['view']");
        let page = format!("{model}/page.py");
        let mut files = vec![
            ("guardlint.toml", config.as_str()),
            (&page, ""),
            ("view/window.py", ""),
        ];
        files.extend(packages.iter().map(|package| (*package, "")));
        let outcome = run(project(&files).path(), &["check"]);
        assert_eq!(outcome.code, 2, "{model}: {}", outcome.out);
        assert!(
            outcome.err.contains(expected),
            "{src} {model}: {}",
            outcome.err
        );
    }

    // The project is itself the package, unless its folder can't be one.
    let config = two_layers("", "['model']", "['view']");
    let files = ["__init__.py", "model/page.py", "view/window.py"];
    for (root, expected) in [("shop", 2), ("my-shop", 0)] {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join(root);
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        fs::write(root.join("guardlint.toml"), &config).unwrap();
        let outcome = run(&root, &["check"]);
        assert_eq!(outcome.code, expected, "{}{}", outcome.out, outcome.err);
        let advice =
            "Set `src = [\"..\"]` if it is imported as `shop.model`, or `src = [\"..\", \".\"]`";
        assert_eq!(
            outcome.err.contains(advice),
            expected == 2,
            "{}",
            outcome.err
        );
    }

    // What the advice for each layer in turn leads to.
    let config = two_layers("src = ['libs', 'apps']", "['libs/model']", "['apps/view']");
    in_view(
        &[
            ("guardlint.toml", &config),
            ("libs/model/__init__.py", ""),
            ("apps/view/__init__.py", ""),
            ("apps/view/window.py", ""),
        ],
        "apps/view/window.py",
        &[("import model", 1), ("from model import x", 1)],
    );
}

#[test]
fn imports_of_a_layer_in_src_start_there_whatever_lacks_an_init() {
    for (packages, model, view, name) in [
        (&[][..], "src/app/model", "src/app/view", "app.model"),
        (
            &["src/app/__init__.py"],
            "src/app/core/model",
            "src/app/gui/view",
            "app.core.model",
        ),
        (
            &["src/org/app/__init__.py", "src/org/app/model/__init__.py"],
            "src/org/app/model",
            "src/org/app/view",
            "org.app.model",
        ),
        (
            &["src/__init__.py"],
            "src/app/model",
            "src/app/view",
            "app.model",
        ),
    ] {
        let config = two_layers("", &format!("['{model}']"), &format!("['{view}']"));
        let (page, window) = (format!("{model}/page.py"), format!("{view}/window.py"));
        let mut files = vec![("guardlint.toml", config.as_str()), (&page, "")];
        files.push((&window, ""));
        files.extend(packages.iter().map(|package| (*package, "")));
        in_view(
            &files,
            &window,
            &[
                (&format!("import {name}.page"), 1),
                (&format!("import src.{name}.page"), 1),
            ],
        );
    }
}

#[test]
fn a_folder_that_src_lacks_for_a_layer_is_a_warning() {
    let core = &[
        "libs/core/src/core/__init__.py",
        "libs/core/src/core/model/__init__.py",
    ][..];
    let app = &["src/app/__init__.py"][..];
    for (src, model, view, packages, line, missing) in [
        // What the first error about `app/view` offers.
        (
            "'.'",
            "libs/core/src/core/model",
            "app/view",
            core,
            "import core.model",
            Some("libs/core/src"),
        ),
        (
            "'.', 'libs/core/src'",
            "libs/core/src/core/model",
            "app/view",
            core,
            "import core.model",
            None,
        ),
        // Both layers start there, which is said once.
        (
            "'.'",
            "src/app/model",
            "src/app/view",
            app,
            "import app.model.page",
            Some("src"),
        ),
        (
            "'src'",
            "src/app/model",
            "src/app/view",
            app,
            "import app.model.page",
            None,
        ),
        // Adding `src` would make this an error, and `.` is what that error offers.
        ("'.'", "src/http", "app/view", &[], "import src.http", None),
        // Nothing says that `app` is where imports start.
        (
            "'.'",
            "app/model",
            "app/view",
            &[],
            "import app.model",
            None,
        ),
    ] {
        let first = format!("src = [{src}]");
        let config = two_layers(&first, &format!("['{model}']"), &format!("['{view}']"));
        let (page, window) = (format!("{model}/page.py"), format!("{view}/window.py"));
        let mut files = vec![("guardlint.toml", config.as_str()), (&page, "")];
        files.push((&window, line));
        files.extend(packages.iter().map(|package| (*package, "")));
        let outcome = run(project(&files).path(), &["check"]);
        let expected = i32::from(missing.is_none());
        assert_eq!(
            outcome.code, expected,
            "{first}: {}{}",
            outcome.out, outcome.err
        );
        let warnings = outcome.err.matches("seem to start in").count();
        assert_eq!(warnings, usize::from(missing.is_some()), "{}", outcome.err);
        if let Some(folder) = missing {
            let advice = format!("Add \"{folder}\" to `src`.");
            assert!(outcome.err.contains(&advice), "{}", outcome.err);
        }
    }
}

#[test]
fn the_paths_of_a_layer_can_be_written_in_several_ways() {
    let folder = layered("", "import app.model.page\n", "");
    let absolute = folder.path().join("src/app/view");
    for view in [
        "'src/app/../app/view'".to_string(),
        "'./src/app/view/'".to_string(),
        format!("'{}'", absolute.display()),
        // One import is one finding.
        "'src/app/view', 'src/app/view/window.py'".to_string(),
    ] {
        let model = "['src/app/model', 'src/app/model/page.py']";
        let config = two_layers("", model, &format!("[{view}]"));
        fs::write(folder.path().join("guardlint.toml"), config).unwrap();
        let outcome = run(folder.path(), &["check"]);
        assert!(
            outcome.out.contains("1 problem in"),
            "{view}: {}{}",
            outcome.out,
            outcome.err
        );
    }
}

#[test]
fn a_layer_that_is_not_checked_is_an_error_about_its_paths() {
    let config = LAYERS.replace("select = []", "select = []\nexclude = ['src/app/view']");
    let outcome = run(layered(&config, "", "").path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome
            .err
            .contains("`local/view` would never run: `paths` of the layer and `allow-in`")
            && !outcome.err.contains("only-in"),
        "{}",
        outcome.err
    );
}

#[test]
fn the_layers_in_the_guide_work() {
    let guide = include_str!("../../../../docs/configuration.md").replace("\r\n", "\n");
    let (_, section) = guide.split_once("### Layers").unwrap();
    let blocks: Vec<&str> = section
        .split("```toml\n")
        .skip(1)
        .take(2)
        .map(|block| block.split("```").next().unwrap())
        .collect();
    let config = format!("select = []\n{}", blocks.concat());
    let window = "import PySide6\nimport app.viewmodel\nimport app.model\n";
    let folder = layered(&config, window, "from PySide6 import QtCore\n");
    let tested = run(folder.path(), &["test"]);
    assert_eq!(tested.code, 0, "{}{}", tested.out, tested.err);
    let outcome = run(folder.path(), &["check"]);
    assert!(outcome.out.contains("2 problems in"), "{}", outcome.out);
    for expected in [
        "view/window.py:3:8: local/view",
        "model/page.py:1:1: local/toolkit-only-in-view",
    ] {
        assert!(outcome.out.contains(expected), "{}", outcome.out);
    }
}

#[test]
fn a_layer_is_a_rule_like_any_other() {
    let window = "import app.model  # guardlint: ignore[local/view] only for the version\n";
    let folder = layered(LAYERS, window, "");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);

    let window = "import app.model\n";
    let allowed =
        format!("{LAYERS}\n[rules.\"local/view\"]\nallow-in = ['src/app/view/window.py']\n");
    for (config, expected) in [
        (LAYERS.replace("select = []", "ignore = ['local/view']"), 0),
        (allowed, 0),
        (LAYERS.to_string(), 1),
    ] {
        let folder = layered(&config, window, "");
        let outcome = run(folder.path(), &["check", "src/app/view/window.py"]);
        assert_eq!(outcome.code, expected, "{}{}", outcome.out, outcome.err);
    }
}

#[test]
fn a_layer_that_may_import_everything_keeps_others_from_importing_it() {
    let config = LAYERS.replace("[\"viewmodel\"]", "[\"viewmodel\", \"model\"]");
    let folder = layered(&config, "import app.model\n", "import app.view\n");
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}{}", outcome.out, outcome.err);
    assert!(outcome.out.contains("model/page.py:1:"), "{}", outcome.out);
    assert!(outcome.out.contains("1 problem in"), "{}", outcome.out);
    let tested = run(folder.path(), &["test"]);
    assert!(!tested.out.contains("warning"), "{}", tested.out);
}

#[test]
fn a_mistake_in_a_layer_is_an_error() {
    for (from, to, expected) in [
        (
            "app/view\"",
            "app/vieww\"",
            "`src/app/vieww` does not exist",
        ),
        ("app/view\"", "app/v*\"", "not patterns"),
        ("app/view\"", "app\"", "overlap at `app`"),
        ("[\"src/app/view\"]", "[]", "`view` has no paths"),
        ("src/app/view\"", "src\"", "no name of its own"),
        (
            "app/view\"",
            "app/view/__init__.py\"",
            "not a module of its own",
        ),
        ("app/view\"", "app/view/a-b\"", "is not a name in Python"),
        (
            "[\"viewmodel\"]",
            "[\"viewmodle\"]",
            "`viewmodle`, which is not a layer",
        ),
        (
            "id = \"view\"",
            "id = \"model\"",
            "two layers are called `model`",
        ),
        ("id = \"view\"", "id = \"the view\"", "is not a rule id"),
        (
            "id = \"view\"",
            "id = \"view\"\nmay-improt = []",
            "may-improt",
        ),
        ("may-import = [\"viewmodel\"]", "", "may-import"),
        ("select = []", "src = ['src/app/view']", "is outside `src`"),
        (
            "select = []",
            "rules.\"local/view\".only-in = ['src']",
            "has `only-in`, but `paths` of the layer",
        ),
    ] {
        let config = LAYERS.replacen(from, to, 1);
        assert_ne!(config, LAYERS, "{from}");
        let folder = layered(&config, "", "");
        fs::create_dir(folder.path().join("src/app/view/a-b")).unwrap();
        // Also when only one file is checked, as pre-commit does.
        let outcome = run(folder.path(), &["check", "src/app/main.py"]);
        assert_eq!(outcome.code, 2, "{to}: {}{}", outcome.out, outcome.err);
        assert!(outcome.err.contains(expected), "{to}: {}", outcome.err);
    }

    let config = "[[layer]]\nid = 'app'\npaths = ['src/app']\nmay-import = []\n";
    let outcome = run(layered(config, "", "").path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome.err.contains("would never find anything"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_rule_limited_to_folders_that_are_not_checked_is_an_error() {
    for (only_in, more, expected) in [
        ("'docs'", "", "would never run"),
        ("'docs', 'domian'", "", "would never run"),
        ("'domain']\nallow-in = ['domain'", "", "would never run"),
        ("'domain'", "exclude = ['domain']", "would never run"),
        ("'domain'", "include = ['app']", "would never run"),
        ("'.'", "", "can never match"),
        ("''", "", "can never match"),
        ("'app/../domain'", "", "can never match"),
        ("'app//old'", "", "can never match"),
        ("'/domain'", "", "can never match"),
    ] {
        let config = format!(
            "{more}\n{}\n[rules.\"local/dynamic\"]\nonly-in = [{only_in}]\n",
            BAN.trim_start()
        );
        let folder = project(&[
            ("guardlint.toml", &config),
            ("domain/a.py", "getattr(x, 'a')\n"),
            ("app/old/a.py", "x = 1\n"),
            ("docs/a.txt", ""),
        ]);
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(
            outcome.code, 2,
            "{only_in} {more}: {}{}",
            outcome.out, outcome.err
        );
        assert!(
            outcome.err.contains(expected),
            "{only_in} {more}: {}",
            outcome.err
        );
    }
}

#[test]
fn every_kind_of_rule_can_be_limited_to_a_folder() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = ['attributes/no-dynamic-access']\n[python-plugins]\npaths = ['rules.py']\n\
             [rules.\"attributes/no-dynamic-access\"]\nonly-in = ['a']\n\
             [rules.\"python/first-line\"]\nonly-in = ['b']\n",
        ),
        (
            "rules.py",
            "from guardlint import file_rule\n@file_rule(help='h')\ndef first_line(file):\n    \
             'Finds line 1.'\n    yield 1, 'found'\n",
        ),
        ("a/x.py", "getattr(x, 'a')\n"),
        ("b/x.py", "getattr(x, 'a')\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome
        .out
        .lines()
        .filter(|line| line.contains(".py:"))
        .collect();
    assert_eq!(lines.len(), 2, "{}{}", outcome.out, outcome.err);
    assert!(
        lines[0].starts_with("a/x.py:1:1: attributes/no-dynamic-access"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with("b/x.py:1:1: python/first-line"),
        "{}",
        lines[1]
    );
}

#[test]
fn two_rules_with_the_same_name_are_an_error() {
    let ban = BAN.trim_start().replace("select = []", "");
    let folder = project(&[
        ("guardlint.toml", &format!("select = []\n{ban}\n{ban}")),
        ("a.py", ""),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome.err.contains("two rules are called"),
        "{}",
        outcome.err
    );
}

#[test]
fn an_error_in_the_settings_is_an_annotation_on_github() {
    let folder = project(&[("guardlint.toml", "selekt = []\n"), ("a.py", "")]);
    let outcome = run(folder.path(), &["check", "--format", "github"]);
    assert_eq!(outcome.code, 2, "{}", outcome.out);
    assert!(
        outcome.err.starts_with("::error title=guardlint::"),
        "{}",
        outcome.err
    );
}

/// The code blocks in one language of a page in `docs`.
fn blocks(page: &str, language: &str) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(page);
    let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    text.split(&format!("```{language}\n"))
        .skip(1)
        .map(|rest| rest.split("\n```").next().unwrap().to_string())
        .collect()
}

#[test]
fn the_examples_in_the_guides_work() {
    const LOGGING: &str = "import logging\nlogging.getLogger().setLevel(logging.DEBUG)\n";
    const ROOTS: &str = "import logging\nroot: logging.Logger = logging.getLogger()\nlogging.root.setLevel(10)\nlogging.getLogger().removeHandler(root.handlers[0])\nlogging.getLogger('shop').setLevel(10)\n";
    const WALK: &str = "def walk(node, seen):\n    if id(node) in seen:\n        return\n";
    let settings = blocks("adding-lints.md", "toml").join("\n\n");
    let rules = blocks("adding-lints.md", "python").join("\n\n");
    let folder = project(&[
        ("guardlint.toml", &settings),
        ("lint/rules.py", &rules),
        ("infra/__init__.py", ""),
        ("src/domain/a.py", "import infra\n"),
        ("src/shop/__main__.py", LOGGING),
        ("walk.py", WALK),
        ("setup_logs.py", LOGGING),
        ("roots.py", ROOTS),
        (
            "fetch.py",
            "import subprocess as s\ns.run(['git', 'fetch'])\n",
        ),
        (
            "tls.py",
            "from ssl import CERT_NONE as none\ndef f(session):\n    session.get('x', verify=False)\n    return none\n",
        ),
        ("refund.py", "LIMIT = 3  # Needed for test_refund\n"),
        ("tests/helpers.py", "LIMIT = 3  # needed for test_refund\n"),
        (
            "noqa.py",
            "import os  # NOQA: F401  # guardlint: ignore[local/no-new-suppression] fine\n",
        ),
    ]);
    let outcome = run(folder.path(), &["test", "--select", "local,python"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    let outcome = run(folder.path(), &["check"]);
    for expected in [
        "src/domain/a.py:1:8: local/domain-no-infra",
        "walk.py:2:8: local/no-id",
        "setup_logs.py:2:1: local/no-root-logger-change",
        "roots.py:2:1: local/no-root-logger-change",
        "roots.py:3:1: local/no-root-logger-change",
        "roots.py:4:1: local/no-root-logger-change",
        "fetch.py:2:1: python/no-missing-timeout",
        "tls.py:3:5: local/no-certificate-check-off",
        "tls.py:4:12: local/no-unchecked-certificate",
        "refund.py:1:21: local/no-code-for-a-test",
        "noqa.py:1:12: local/no-new-suppression",
    ] {
        assert!(
            outcome.out.contains(expected),
            "{expected}: {}{}",
            outcome.out,
            outcome.err
        );
    }
    for unexpected in ["__main__.py", "roots.py:5", "tests/helpers.py"] {
        assert!(!outcome.out.contains(unexpected), "{}", outcome.out);
    }

    let settings = blocks("python-plugins.md", "toml").join("\n\n");
    let rules = blocks("python-plugins.md", "python").join("\n\n");
    let folder = project(&[
        ("guardlint.toml", &settings),
        ("lint/rules.py", &rules),
        ("clinic/__init__.py", ""),
        ("clinic/models.py", "class Patient: ...\n"),
    ]);
    let outcome = run(folder.path(), &["test", "--select", "python"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
}
