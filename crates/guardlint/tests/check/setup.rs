//! `guardlint setup`, which adds the hook to the settings of a coding agent and shows whether it runs.

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use super::hook::{commit, edit, hook};
use super::{BAN, Outcome, git, project};

const SETTINGS: &str = ".claude/settings.json";

/// `guardlint setup claude` for someone who has no settings of their own, and with only guardlint on the `PATH`.
fn setup(folder: &Path, options: &[&str]) -> Outcome {
    let program = Path::new(env!("CARGO_BIN_EXE_guardlint"));
    let git = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(program.parent().unwrap().to_path_buf()).chain(std::env::split_paths(&git)),
    )
    .unwrap();
    let output = Command::new(program)
        .args(["setup", "claude"])
        .args(options)
        .current_dir(folder)
        .env("CLAUDE_CONFIG_DIR", folder.join("own"))
        .env("PATH", path)
        .output()
        .unwrap();
    Outcome {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

fn settings(folder: &TempDir) -> String {
    fs::read_to_string(folder.path().join(SETTINGS)).unwrap()
}

/// The settings after `setup`, which must be what `--dry-run` said, and must not change when it runs again.
fn after(before: &str) -> String {
    let folder = project(&[(SETTINGS, before)]);
    let planned = setup(folder.path(), &["--dry-run"]);
    assert_eq!(planned.code, 0, "{}", planned.err);
    assert_eq!(settings(&folder), before);
    let outcome = setup(folder.path(), &[]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let new = settings(&folder);
    assert_eq!(planned.out, new);
    let again = setup(folder.path(), &[]);
    assert!(
        again.out.starts_with("nothing to change in "),
        "{}",
        again.out
    );
    assert_eq!(settings(&folder), new);
    assert_eq!(setup(folder.path(), &["--check"]).code, 0, "{new}");
    new
}

const NEW: &str = r#"{
  "hooks": {
    "PostToolUse": [
      {
        "matcher": "Edit|Write|NotebookEdit|Bash|PowerShell",
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ],
    "PostToolUseFailure": [
      {
        "matcher": "Bash|PowerShell",
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ]
  }
}
"#;

#[test]
fn setup_writes_the_settings_of_the_guide() {
    let guide = include_str!("../../../../docs/configuration.md").replace("\r\n", "\n");
    assert!(guide.contains(NEW));
    let folder = project(&[]);
    assert_eq!(setup(folder.path(), &["--dry-run"]).out, NEW);
    assert!(!folder.path().join(".claude").exists());
    let outcome = setup(folder.path(), &[]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(
        outcome.out.contains(
            "  added `guardlint hook` at PostToolUse for Edit, Write, NotebookEdit, Bash, PowerShell\n"
        ),
        "{}",
        outcome.out
    );
    assert_eq!(settings(&folder), NEW);
    assert_eq!(after("{}\n"), NEW);
}

#[test]
fn setup_leaves_the_rest_of_the_settings_as_it_is() {
    // Order, odd layout, unknown keys, numbers and escapes, four spaces, and Windows line ends.
    let before = r#"{
    "zebra": [1,2,   3.0e0],
    "hooks": {
        "Stop": [{"hooks": [{"type": "command", "command": "say \u0068i"}]}],
        "PostToolUse": [
            {
                "matcher": "Edit",
                "hooks": [{ "type": "command", "command": "ruff format" }]
            }
        ]
    },
    "alpha": {"b": 1, "a": 2}
}"#;
    for before in [before.to_string(), before.replace('\n', "\r\n")] {
        let new = after(&before);
        assert_eq!(new.contains('\r'), before.contains('\r'));
        assert_eq!(new.matches('\n').count(), new.lines().count() - 1);
        // Every old line is still there, in order. A comma may follow it now.
        let mut lines = new.lines();
        for old in before.lines() {
            assert!(
                lines.any(|line| line == old || line.strip_suffix(',') == Some(old)),
                "{old} in {new}"
            );
        }
        assert!(
            new.contains("            {\n                \"matcher\": \"Edit|")
                || new.contains("            {\r\n                \"matcher\": \"Edit|"),
            "{new}"
        );
    }
    for before in [
        "{\"a\": 1}",
        "{ }",
        "{\n}\n",
        "\u{feff}{\"hooks\": {}}",
        "{\"hooks\":{\"PostToolUse\":[]}}",
        "\n  {\"hooks\":{\"PostToolUse\":[{\"hooks\":[]}]}}  \n",
        "{\"hooks\": {\"Stop\": []}, \"hooks\": {\"x\": []}}",
    ] {
        let new = after(before);
        let text = new.strip_prefix('\u{feff}').unwrap_or(&new);
        assert_eq!(text.len() < new.len(), before.starts_with('\u{feff}'));
        serde_json::from_str::<serde_json::Value>(text).unwrap();
    }
}

#[test]
fn setup_adds_only_what_an_older_hook_lacks() {
    let before = r#"{
  "hooks": {
    "PostToolUse": [
      {
        "matcher": "Edit|Write|NotebookEdit",
        "hooks": [
          {
            "type": "command",
            "command": "guardlint hook --config tools/guardlint.toml",
            "timeout": 30
          },
          { "type": "command", "command": "ruff format" }
        ]
      }
    ]
  }
}
"#;
    let folder = project(&[("tools/guardlint.toml", BAN), (SETTINGS, before)]);
    let check = setup(folder.path(), &["--check"]);
    assert_eq!(check.code, 1);
    assert!(
        check
            .out
            .contains("problem: no hook at PostToolUse for Bash, PowerShell."),
        "{}",
        check.out
    );
    let outcome = setup(folder.path(), &[]);
    let line = "  added `guardlint hook --config tools/guardlint.toml` at PostToolUse for Bash, PowerShell\n";
    assert!(outcome.out.contains(line), "{}", outcome.out);
    let new = settings(&folder);
    let group = r#"      },
      {
        "matcher": "Bash|PowerShell",
        "hooks": [{
          "type": "command",
          "command": "guardlint hook --config tools/guardlint.toml",
          "timeout": 30
        }]
      }
    ],
    "PostToolUseFailure": ["#;
    assert!(new.contains(group), "{new}");
    assert_eq!(new.matches("\"timeout\": 30").count(), 3);
    assert_eq!(new.matches("ruff format").count(), 1);
    let check = setup(folder.path(), &["--check"]);
    assert_eq!(check.code, 0, "{}", check.out);
    let used = Path::new("tools").join("guardlint.toml");
    let used = used.to_string_lossy();
    assert!(
        check.out.lines().any(|line| line.starts_with("settings: ")
            && line.replace('/', "\\").ends_with(&used.replace('/', "\\"))),
        "{}",
        check.out
    );
}

#[test]
fn setup_does_not_count_a_hook_for_only_some_calls() {
    let limited = |rule: &str| {
        let hook =
            format!(r#"{{ "type": "command", "if": "{rule}", "command": "guardlint hook" }}"#);
        NEW.replace(
            r#"{ "type": "command", "command": "guardlint hook" }"#,
            &hook,
        )
    };
    let before = limited("Bash(git *)");
    let folder = project(&[(SETTINGS, &before)]);
    let check = setup(folder.path(), &["--check"]);
    assert_eq!(check.code, 1);
    for line in [
        "hook: `guardlint hook` at PostToolUse for only some calls, by its `if`: `Bash(git *)` in ",
        "problem: no hook at PostToolUse for Edit, Write, NotebookEdit, Bash, PowerShell.",
        "problem: no hook at PostToolUseFailure for Bash, PowerShell.",
    ] {
        assert!(check.out.contains(line), "{}", check.out);
    }
    let new = after(&before);
    assert_eq!(new.matches("\"if\"").count(), 2, "{new}");
    // All calls of one tool.
    for rule in ["Bash", "Bash(*)"] {
        let folder = project(&[(SETTINGS, &limited(rule))]);
        let check = setup(folder.path(), &["--check"]).out;
        assert!(
            check.contains("no hook at PostToolUse for Edit, Write, NotebookEdit, PowerShell."),
            "{check}"
        );
    }
}

#[test]
fn setup_knows_the_hook_in_other_forms() {
    let commands = [
        r#""command": "uv run --project \"$CLAUDE_PROJECT_DIR\" guardlint hook""#,
        r#""command": "uv run --project $env:CLAUDE_PROJECT_DIR guardlint hook", "shell": "powershell""#,
        r#""command": "\"$HOME/My Tools\\guardlint.exe\" hook --no-python-plugins""#,
        r#""command": "guardlint", "args": ["hook"]"#,
    ];
    let matchers = [
        (r#""matcher": "*","#, r#""matcher": "","#),
        ("", r#""matcher": "^(Bash|PowerShell)$","#),
        (
            r#""matcher": "Edit, Write,NotebookEdit | Bash|PowerShell","#,
            r#""matcher": ".*","#,
        ),
    ];
    for command in commands {
        for (edits, failures) in matchers {
            let text = format!(
                r#"{{"hooks": {{"PostToolUse": [{{{edits} "hooks": [{{"type": "command", {command}}}]}}],
                "PostToolUseFailure": [{{{failures} "hooks": [{{"type": "command", {command}}}]}}]}}}}"#
            );
            let folder = project(&[(SETTINGS, &text)]);
            let outcome = setup(folder.path(), &[]);
            assert!(
                outcome.out.starts_with("nothing to change"),
                "{text}: {}{}",
                outcome.out,
                outcome.err
            );
            assert_eq!(settings(&folder), text);
        }
    }
    for name in ["Guardlint.EXE", r"C:\\tools\\GUARDLINT.exe"] {
        let text = NEW.replace("guardlint", name);
        let folder = project(&[(SETTINGS, &text)]);
        assert!(
            setup(folder.path(), &[])
                .out
                .starts_with("nothing to change")
        );
    }
    // Not the hook.
    let other = after(
        r#"{"hooks": {"PostToolUse": [{"hooks": [{"type": "command", "command": "guardlint check"}]}]}}"#,
    );
    assert!(other.contains("NotebookEdit|Bash"), "{other}");
}

#[test]
fn setup_with_uv_needs_a_project_for_it() {
    let folder = project(&[]);
    let outcome = setup(folder.path(), &["--uv"]);
    assert_eq!(outcome.code, 2);
    assert!(
        outcome.err.contains("needs a `pyproject.toml`"),
        "{}",
        outcome.err
    );
    assert!(!folder.path().join(".claude").exists());

    // uv would find nothing to run.
    for without in [
        "",
        "[project]\nname = 'x'\ndependencies = ['guardlint-extra', 'ruff']\n",
        "[project.optional-dependencies]\nlint = ['guardlint']\n",
        "[dependency-groups]\nlint = ['guardlint']\n",
        "[dependency-groups]\ndev = ['guardlint']\n[tool.uv]\ndefault-groups = []\n",
    ] {
        fs::write(folder.path().join("pyproject.toml"), without).unwrap();
        let outcome = setup(folder.path(), &["--uv"]);
        assert_eq!(outcome.code, 2, "{without}");
        assert!(
            outcome.err.contains("`uv add --dev guardlint`"),
            "{}",
            outcome.err
        );
        assert!(!folder.path().join(".claude").exists());
    }
    let group =
        "[dependency-groups]\ndev = [{ include-group = 'Lint_All' }]\nlint-all = ['guardlint']\n";
    for with in [
        "[project]\ndependencies = ['Guardlint[x] >=0.4; python_version > \"3\"']\n",
        "[tool.uv]\ndev-dependencies = ['guardlint>=0.4']\n",
        "[dependency-groups]\nlint = ['guardlint']\n[tool.uv]\ndefault-groups = 'all'\n",
        group,
    ] {
        fs::write(folder.path().join("pyproject.toml"), with).unwrap();
        let outcome = setup(folder.path(), &["--uv", "--dry-run"]);
        assert_eq!(outcome.code, 0, "{with}: {}", outcome.err);
    }
    // It can also come with another package.
    fs::write(folder.path().join("pyproject.toml"), "").unwrap();
    let lock = "[[package]]\nname = 'guardlint'\n";
    fs::write(folder.path().join("uv.lock"), lock).unwrap();
    assert_eq!(setup(folder.path(), &["--uv"]).code, 0);
    let new = settings(&folder);
    let command = r#""command": "uv", "args": ["run", "--project", "${CLAUDE_PROJECT_DIR}", "guardlint", "hook"]"#;
    assert_eq!(new.matches(command).count(), 2, "{new}");
    assert!(
        setup(folder.path(), &["--uv"])
            .out
            .starts_with("nothing to change")
    );
}

#[cfg(unix)]
#[test]
fn check_says_when_uv_would_find_no_guardlint() {
    use std::os::unix::fs::symlink;

    let folder = project(&[
        ("pyproject.toml", "[project]\nname = 'x'\n"),
        (
            ".claude/settings.json",
            &NEW.replace(
                "guardlint hook",
                "uv run --project \\\"$CLAUDE_PROJECT_DIR\\\" guardlint hook",
            ),
        ),
        ("bin/uv", ""),
    ]);
    let check = || {
        let output = Command::new(env!("CARGO_BIN_EXE_guardlint"))
            .args(["setup", "claude", "--check"])
            .current_dir(folder.path())
            .env("CLAUDE_CONFIG_DIR", folder.path().join("own"))
            .env("PATH", folder.path().join("bin"))
            .output()
            .unwrap();
        let out = String::from_utf8(output.stdout).unwrap();
        (output.status.code().unwrap(), out)
    };
    let (code, out) = check();
    assert!(
        code == 1 && out.contains("problem: `uv run` finds no guardlint for "),
        "{out}"
    );
    // uv goes on to the PATH when the project has none.
    let program = folder.path().join("bin/guardlint");
    symlink(env!("CARGO_BIN_EXE_guardlint"), &program).unwrap();
    assert_eq!(check().0, 0);
    fs::remove_file(program).unwrap();
    let with = "[dependency-groups]\ndev = ['guardlint']\n";
    fs::write(folder.path().join("pyproject.toml"), with).unwrap();
    assert_eq!(check().0, 0);
}

#[test]
fn setup_refuses_settings_that_it_cannot_read() {
    for text in [
        "",
        "{",
        "[]",
        "{} // mine",
        "{\"a\": 1,}",
        "{\"hooks\": []}",
        "{\"hooks\": {\"PostToolUse\": {}}}",
        "{\"hooks\": {\"PostToolUse\": [{\"matcher\": \"(?=E)\", \"hooks\": [{\"command\": \"guardlint hook\"}]}]}}",
    ] {
        let folder = project(&[(SETTINGS, text)]);
        for options in [&[][..], &["--dry-run"], &["--remove"]] {
            let outcome = setup(folder.path(), options);
            assert_eq!(outcome.code, 2, "{text}: {}", outcome.out);
            assert!(outcome.err.contains("was left as it is"), "{}", outcome.err);
            assert_eq!(outcome.out, "");
            assert_eq!(settings(&folder), text);
        }
        assert_eq!(setup(folder.path(), &["--check"]).code, 1);
    }
}

#[test]
fn setup_can_take_the_hook_out_again() {
    let others = r#"{
  "hooks": {
    "PostToolUse": [
      {
        "matcher": "Edit",
        "hooks": [{ "type": "command", "command": "ruff format" }]
      }
    ],
    "PostToolUseFailure": []
  }
}
"#;
    let folder = project(&[(SETTINGS, others)]);
    setup(folder.path(), &[]);
    assert_ne!(settings(&folder), others);
    let outcome = setup(folder.path(), &["--remove"]);
    assert_eq!(outcome.out.matches("  removed `").count(), 2);
    assert_eq!(settings(&folder), others);

    // Beside other hooks in one group, only its own goes.
    let ours = r#"{ "command": "guardlint hook" }"#;
    let other = r#"{ "command": "x" }"#;
    for (hooks, left) in [
        (format!("{ours}, {other}"), other.to_string()),
        (format!("{other}, {ours}"), other.to_string()),
        (
            format!("{other}, {ours}, {other}, {ours}"),
            format!("{other}, {other}"),
        ),
    ] {
        let text = |hooks| format!(r#"{{"hooks": {{"PostToolUse": [{{"hooks": [{hooks}]}}]}}}}"#);
        fs::write(folder.path().join(SETTINGS), text(hooks)).unwrap();
        setup(folder.path(), &["--remove"]);
        assert_eq!(settings(&folder), text(left));
    }
}

#[test]
fn check_says_when_the_hook_last_ran() {
    let folder = project(&[("guardlint.toml", BAN), ("notes.txt", "")]);
    let folder = folder.path();
    let last = || {
        let out = setup(folder, &["--check"]).out;
        out.lines().last().unwrap().to_string()
    };
    assert!(last().contains("only in a git repository"), "{}", last());
    git(folder, &["init", "-q"]);
    assert!(last().starts_with("last run: never"), "{}", last());
    // Looking is not running.
    assert!(last().starts_with("last run: never"), "{}", last());
    // Also when there was nothing to check.
    let (code, _) = hook(folder, Some(folder), &edit(&folder.join("notes.txt")));
    assert_eq!(code, 0);
    assert!(last().ends_with(" ago"), "{}", last());
}

#[test]
fn check_names_what_keeps_the_hook_from_running() {
    let folder = project(&[("guardlint.toml", BAN)]);
    let check = || setup(folder.path(), &["--check"]);
    let has = |text: &str| {
        let Outcome { code, out, .. } = check();
        assert!(code == 1 && out.contains(text), "{code} {out}");
    };
    has("problem: no hook at PostToolUseFailure for Bash, PowerShell.");

    // The settings of one person count too, and decide before those of the project.
    let own = folder.path().join("own/settings.json");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    let on = NEW.replacen('{', "{ \"disableAllHooks\": true,", 1);
    fs::write(&own, &on).unwrap();
    has("problem: `disableAllHooks` in ");
    let local = folder.path().join(".claude/settings.local.json");
    fs::create_dir_all(local.parent().unwrap()).unwrap();
    fs::write(&local, r#"{"disableAllHooks": false}"#).unwrap();
    let outcome = check();
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(outcome.out.contains("\nprogram: "), "{}", outcome.out);

    fs::write(folder.path().join("guardlint.toml"), "select = ['nothing']").unwrap();
    has("nothing");
    fs::write(folder.path().join("guardlint.toml"), BAN).unwrap();
    fs::write(&own, NEW.replace("guardlint hook", "tools/guardlint hook")).unwrap();
    has("problem: `tools/guardlint` was not found\n");
    fs::write(&own, NEW.replace("guardlint hook", "uvx guardlint hook")).unwrap();
    let without = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .args(["setup", "claude", "--check"])
        .current_dir(folder.path())
        .env("CLAUDE_CONFIG_DIR", own.parent().unwrap())
        .env("PATH", folder.path())
        .output()
        .unwrap();
    let out = String::from_utf8(without.stdout).unwrap();
    assert!(
        out.contains("problem: `uvx` was not found on the PATH\n"),
        "{out}"
    );
}

#[test]
fn check_shows_problems_in_the_settings_line_by_line() {
    let folder = project(&[("guardlint.toml", "select = ["), (SETTINGS, NEW)]);
    let outcome = setup(folder.path(), &["--check"]);
    assert_eq!(outcome.code, 1);
    assert!(!outcome.out.contains("\\n"), "{}", outcome.out);
    assert!(outcome.out.contains("\n  "), "{}", outcome.out);

    let rules = "[python-plugins]\npaths = ['rules/own.py']\n";
    fs::write(folder.path().join("guardlint.toml"), rules).unwrap();
    let outcome = setup(folder.path(), &["--check"]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.contains("own.py, which does not exist"));
    fs::create_dir(folder.path().join("rules")).unwrap();
    fs::write(folder.path().join("rules/own.py"), "").unwrap();
    assert_eq!(setup(folder.path(), &["--check"]).code, 0);
}

#[test]
fn check_fills_in_the_folder_of_the_project() {
    let folder = project(&[("tools/guardlint", ""), ("tools/own.toml", BAN)]);
    fs::create_dir(folder.path().join(".claude")).unwrap();
    let check = |hook: &str| {
        let text = NEW.replace(r#""command": "guardlint hook""#, hook);
        fs::write(folder.path().join(SETTINGS), text).unwrap();
        setup(folder.path(), &["--check"])
    };
    for hook in [
        r#""command": "\"$CLAUDE_PROJECT_DIR\"/tools/guardlint hook --config $CLAUDE_PROJECT_DIR/tools/own.toml""#,
        r#""command": "${CLAUDE_PROJECT_DIR}/tools/guardlint", "args": ["hook", "--config", "${CLAUDE_PROJECT_DIR}/tools/own.toml"]"#,
    ] {
        let Outcome { code, out, .. } = check(hook);
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains("\nprogram: ") && out.contains("own.toml\n"),
            "{out}"
        );
        let Outcome { code, out, .. } = check(&hook.replace("/tools/g", "/other/g"));
        assert!(
            code == 1 && out.contains("other/guardlint` was not found\n"),
            "{out}"
        );
    }
    let Outcome { code, out, .. } = check(r#""command": "$TOOLS/guardlint hook""#);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("program: `$TOOLS/guardlint` was not looked for"),
        "{out}"
    );
}

#[cfg(unix)]
#[test]
fn check_reads_the_local_settings_at_the_root_of_the_repository() {
    let folder = project(&[
        ("main/sub/.claude/settings.json", NEW),
        ("main/.gitignore", ".claude/settings.local.json\n"),
    ]);
    let main = folder.path().join("main");
    git(&main, &["init", "-q"]);
    commit(&main);
    git(&main, &["worktree", "add", "-q", "../other"]);
    let off = r#"{"disableAllHooks": true}"#;
    let on = r#"{"disableAllHooks": false}"#;
    let write = |place: &str, text| {
        fs::create_dir_all(main.join(place).join(".claude")).unwrap();
        fs::write(main.join(place).join(".claude/settings.local.json"), text).unwrap();
    };
    for start in ["main/sub", "other/sub"] {
        let start = folder.path().join(start);
        fs::remove_file(main.join(".claude/settings.local.json")).ok();
        let outcome = setup(&start, &["--check"]);
        assert_eq!(outcome.code, 0, "{}", outcome.out);
        write("", off);
        let outcome = setup(&start, &["--check"]);
        assert_eq!(outcome.code, 1, "{}", outcome.out);
        assert!(
            outcome
                .out
                .contains("main/.claude/settings.local.json switches")
        );
    }
    // One in the starting folder still counts, but after the one at the root.
    write("sub", on);
    assert_eq!(setup(&main.join("sub"), &["--check"]).code, 1);
    write("", on);
    write("sub", off);
    assert_eq!(setup(&main.join("sub"), &["--check"]).code, 0);
    write("", "{}");
    assert_eq!(setup(&main.join("sub"), &["--check"]).code, 1);
    // A hook that is set up there counts too.
    write("sub", "{}");
    write("", NEW);
    fs::remove_file(main.join("sub/.claude/settings.json")).unwrap();
    assert_eq!(setup(&main.join("sub"), &["--check"]).code, 0);
}
