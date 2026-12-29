//! `guardlint setup`, which adds the hook to the settings of a coding agent and shows whether it runs.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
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
        .env_remove("UV")
        .output()
        .unwrap();
    Outcome {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `guardlint setup claude --check` with only this on the `PATH`.
#[cfg(unix)]
fn check_with_path(folder: &Path, path: &Path) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .args(["setup", "claude", "--check"])
        .current_dir(folder)
        .env("CLAUDE_CONFIG_DIR", folder.join("own"))
        .env("PATH", path)
        .env_remove("UV")
        .output()
        .unwrap();
    Outcome {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

fn make_program(file: &Path) {
    #[cfg(unix)]
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(file.is_file());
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
    ],
    "Stop": [
      {
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ],
    "SubagentStop": [
      {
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
        "SessionEnd": [{"hooks": [{"type": "command", "command": "say \u0068i"}]}],
        "Stop": [
            {
                "hooks": [{ "type": "command", "command": "pytest" }]
            }
        ],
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
    assert_eq!(new.matches("\"timeout\": 30").count(), 5);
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
fn setup_offers_the_last_check_to_those_who_have_the_rest() {
    let end = NEW.find(",\n    \"Stop\"").unwrap();
    let before = format!("{}\n  }}\n}}\n", &NEW[..end]);
    let folder = project(&[(SETTINGS, &before)]);
    let check = setup(folder.path(), &["--check"]);
    // What was right before the upgrade still is.
    assert_eq!(check.code, 0, "{}", check.out);
    for event in ["Stop", "SubagentStop"] {
        let line = format!(
            "\nnot set up: a last check at {event}, when the agent wants to stop. `guardlint setup claude` adds it\n"
        );
        assert!(check.out.contains(&line), "{}", check.out);
    }
    assert!(!check.out.contains("problem"), "{}", check.out);
    let outcome = setup(folder.path(), &[]);
    let lines = "  added `guardlint hook` at Stop\n  added `guardlint hook` at SubagentStop\n";
    assert!(outcome.out.contains(lines), "{}", outcome.out);
    assert_eq!(settings(&folder), NEW);
    assert!(
        !setup(folder.path(), &["--check"])
            .out
            .contains("not set up")
    );

    // Claude Code looks at the matcher only for subagents, where it names their kind, and starts no hook with an `if`.
    let hook = r#""hooks": [{ "type": "command", "command": "guardlint hook" }]"#;
    let stop = |fields: &str| {
        let (start, end) = NEW.split_at(NEW.find("\"Stop\"").unwrap());
        format!("{start}{}", end.replace(hook, fields))
    };
    let check = |text: &str| {
        fs::write(folder.path().join(SETTINGS), text).unwrap();
        setup(folder.path(), &["--check"]).out
    };
    let out = check(&stop(&format!(r#""matcher": "Explore", {hook}"#)));
    assert!(out.contains("hook: `guardlint hook` at Stop in "), "{out}");
    assert!(
        out.contains("at SubagentStop for only some agents in "),
        "{out}"
    );
    assert!(!out.contains("a last check at Stop"), "{out}");
    assert!(out.contains("a last check at SubagentStop"), "{out}");
    let out = check(&stop(&hook.replace("{ ", "{ \"if\": \"Bash\", ")));
    assert!(
        out.contains("at Stop for nothing, because of its `if`: `Bash` in "),
        "{out}"
    );
    assert_eq!(out.matches("not set up").count(), 2, "{out}");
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
    assert_eq!(new.matches("\"if\"").count(), 4, "{new}");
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
    let anyone = ["", r#""matcher": "*","#, r#""matcher": ".*","#];
    for command in commands {
        for ((edits, failures), any) in matchers.into_iter().zip(anyone) {
            let text = format!(
                r#"{{"hooks": {{"PostToolUse": [{{{edits} "hooks": [{{"type": "command", {command}}}]}}],
                "PostToolUseFailure": [{{{failures} "hooks": [{{"type": "command", {command}}}]}}],
                "Stop": [{{{edits} "hooks": [{{"type": "command", {command}}}]}}],
                "SubagentStop": [{{{any} "hooks": [{{"type": "command", {command}}}]}}]}}}}"#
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
    for command in [
        "Guardlint.EXE hook",
        r#"\"C:\\tools\\GUARDLINT.exe\" hook"#,
        r#"C:\\tools\\GUARDLINT.exe hook", "shell": "powershell"#,
        "uvx guardlint@latest hook --config=tools/own.toml",
        "~/tools/guardlint hook",
    ] {
        let text = NEW.replace("guardlint hook", command);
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

    fs::write(folder.path().join("pyproject.toml"), "").unwrap();
    let outcome = setup(folder.path(), &["--uv"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let new = settings(&folder);
    let command = r#""command": "uv", "args": ["run", "--project", "${CLAUDE_PROJECT_DIR}", "guardlint", "hook"]"#;
    assert_eq!(new.matches(command).count(), 4, "{new}");
    assert!(
        setup(folder.path(), &["--uv"])
            .out
            .starts_with("nothing to change")
    );
}

#[cfg(unix)]
#[test]
fn check_does_not_vouch_for_what_uv_starts() {
    // They would leave a trace.
    let trap = "#!/bin/sh\n: > started\n";
    let folder = project(&[("bin/uv", trap), ("bin/uvx", trap), (".claude/x", "")]);
    let check = |command: &str| {
        let text = NEW.replace("guardlint hook", command);
        fs::write(folder.path().join(SETTINGS), text).unwrap();
        check_with_path(folder.path(), &folder.path().join("bin"))
    };
    let in_project = r#"uv run --project \"$CLAUDE_PROJECT_DIR\" guardlint hook"#;
    // A file that can't be run is no program.
    let Outcome { code, out, .. } = check(in_project);
    let missing = "problem: `uv` was not found on the PATH\n";
    assert!(code == 1 && out.contains(missing), "{out}");
    make_program(&folder.path().join("bin/uv"));
    make_program(&folder.path().join("bin/uvx"));

    let in_folder = format!(
        "not checked: whether uv has a guardlint for {}. `uv run guardlint hook --help` there shows that",
        folder.path().canonicalize().unwrap().display()
    );
    let Outcome { code, out, .. } = check(in_project);
    assert!(code == 0 && out.contains(&in_folder), "{out}");
    assert!(!out.contains("other folders"), "{out}");
    let Outcome { code, out, .. } = check("uv run guardlint hook");
    assert!(code == 0 && out.contains(&in_folder), "{out}");
    assert!(out.contains("not checked: other folders."), "{out}");
    let Outcome { code, out, .. } = check("uvx guardlint@99.9 hook");
    let tool =
        "not checked: whether uv can start it. `uvx guardlint@99.9 hook --help` shows that\n";
    assert!(code == 0 && out.contains(tool), "{out}");
    let Outcome { code, out, .. } = check("uv run --project sub guardlint hook");
    let relative =
        "problem: `sub` is found only while the agent is in the folder where it was started.";
    assert!(code == 1 && out.contains(relative), "{out}");
    assert!(!folder.path().join("started").exists());
}

#[cfg(unix)]
#[test]
fn check_tries_the_guardlint_of_the_path_and_no_other() {
    // As the parser of an older one does, it stops at what it does not know.
    let old = "#!/bin/sh\n: > started\n[ \"$*\" = 'hook --help' ] && exit 0\necho >&2\necho \"error: what is $1\" >&2\nexit 2\n";
    let folder = project(&[("tools/guardlint", old), (".claude/x", "")]);
    make_program(&folder.path().join("tools/guardlint"));
    let started = folder.path().join("started");
    let check = |command: &str, path: &Path| {
        fs::write(
            folder.path().join(SETTINGS),
            NEW.replace("guardlint hook", command),
        )
        .unwrap();
        check_with_path(folder.path(), path)
    };
    let tools = folder.path().join("tools");
    let Outcome { code, out, .. } = check("guardlint hook", &tools);
    assert!(code == 0 && !out.contains("not checked"), "{out}");
    assert!(started.exists());
    let Outcome { code, out, .. } = check("guardlint hook --no-python-plugins", &tools);
    let problem = "problem: that program can't run the hook, perhaps because it is too old: error: what is hook\n";
    assert!(code == 1 && out.contains(problem), "{out}");

    // One that the settings name by its place is not started, since both can come with the project.
    fs::remove_file(&started).unwrap();
    let Outcome { code, out, .. } = check("$CLAUDE_PROJECT_DIR/tools/guardlint hook", &tools);
    let line = "not checked: whether that program knows the hook.";
    assert!(code == 0 && out.contains(line), "{out}");
    // The agent does not find these from another folder.
    for (command, path) in [
        ("tools/guardlint hook", tools.as_path()),
        ("guardlint hook", Path::new("tools")),
    ] {
        let Outcome { code, out, .. } = check(command, path);
        let relative =
            "guardlint` is found only while the agent is in the folder where it was started.";
        assert!(code == 1 && out.contains(relative), "{out}");
    }
    assert!(!started.exists());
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
        "{\"hooks\": {\"PostToolUse\": [{\"matcher\": \"(?=E)\", \"hooks\": [{\"type\": \"command\", \"command\": \"guardlint hook\"}]}]}}",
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

#[cfg(unix)]
#[test]
fn settings_that_cannot_be_written_completely_stay_as_they_were() {
    let before = format!("{{\"a\": \"{}\"}}\n", "x".repeat(80_000));
    let folder = project(&[(SETTINGS, &before)]);
    // A limit on the size of files stands for a full disk, as in the tests of the baseline.
    let script = "trap '' 25; ulimit -c 0; ulimit -f 64; exec \"$0\" setup claude";
    let output = Command::new("sh")
        .args(["-c", script, env!("CARGO_BIN_EXE_guardlint")])
        .current_dir(folder.path())
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(2), "{err}");
    assert!(err.contains("could not write "), "{err}");
    assert_eq!(settings(&folder), before);
    assert_eq!(
        fs::read_dir(folder.path().join(".claude")).unwrap().count(),
        1
    );
}

#[cfg(unix)]
#[test]
fn setup_keeps_a_link_to_the_settings_and_who_may_read_them() {
    let folder = project(&[("dotfiles/claude.json", "{}\n"), (".claude/x", "")]);
    let (real, link) = (
        folder.path().join("dotfiles/claude.json"),
        folder.path().join(SETTINGS),
    );
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    symlink("../dotfiles/claude.json", &link).unwrap();
    assert_eq!(setup(folder.path(), &[]).code, 0);
    assert!(link.is_symlink());
    assert_eq!(fs::read_to_string(&real).unwrap(), NEW);
    assert_eq!(real.metadata().unwrap().permissions().mode() & 0o777, 0o600);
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
    "PostToolUseFailure": [],
    "Stop": [],
    "SubagentStop": []
  }
}
"#;
    let folder = project(&[(SETTINGS, others)]);
    setup(folder.path(), &[]);
    assert_ne!(settings(&folder), others);
    let outcome = setup(folder.path(), &["--remove"]);
    assert_eq!(outcome.out.matches("  removed `").count(), 4);
    assert_eq!(settings(&folder), others);

    // Beside other hooks in one group, only its own goes.
    let ours = r#"{ "type": "command", "command": "guardlint hook" }"#;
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
    make_program(&folder.path().join("tools/guardlint"));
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
}

/// The settings with this as the command of the hook, and perhaps more fields.
fn with_command(command: &str) -> String {
    NEW.replace(r#""command": "guardlint hook""#, command)
}

#[test]
fn commands_that_are_more_than_the_hook_are_left_alone() {
    let plain = "because it is more than a plain `guardlint hook`,";
    for (command, why) in [
        (r#""command": "ruff format . ; guardlint hook""#, plain),
        (r#""command": "cd x && guardlint hook""#, plain),
        (r#""command": "guardlint hook || true""#, plain),
        (r#""command": "guardlint hook; exit $?""#, plain),
        (r#""command": "guardlint hook\nruff format""#, plain),
        (r##""command": "# guardlint hook""##, plain),
        (r#""command": "echo guardlint hook""#, plain),
        (r#""command": "poetry run guardlint hook""#, plain),
        (r#""command": "uv run --no-sync guardlint hook""#, plain),
        (r#""command": "$TOOLS/guardlint hook""#, plain),
        (r#""command": "$HOMES/guardlint hook""#, plain),
        (r#""command": "'$HOME'/guardlint hook""#, plain),
        (r#""command": "\"guardlint hook""#, plain),
        // Git Bash takes the backslashes away, and PowerShell runs no text.
        (r#""command": "C:\\tools\\guardlint.exe hook""#, plain),
        (
            r#""command": "\"C:\\guardlint.exe\" hook", "shell": "powershell""#,
            plain,
        ),
        (r#""command": "guardlint hook", "shell": "fish""#, plain),
        (r#""command": "guardlint hook", "args": []"#, plain),
        (r#""command": "guardlint", "args": ["hook", 1]"#, plain),
        (
            r#""command": "guardlint hook --nonsense""#,
            "does not know its options",
        ),
        (r#""command": "guardlint hook", "async": true"#, "`async`"),
        (r#""command": "guardlint hook", "timeout": 0"#, "`timeout`"),
        (
            r#""command": "guardlint hook", "type": "prompt""#,
            "its `type` is not `command`",
        ),
    ] {
        let before = with_command(command);
        let folder = project(&[(SETTINGS, &before)]);
        let check = setup(folder.path(), &["--check"]);
        assert_eq!(check.code, 1, "{command}: {}", check.out);
        let lines: Vec<&str> = check.out.lines().collect();
        assert!(
            lines[0].starts_with("not checked: `") && lines[0].contains(why),
            "{}",
            check.out
        );
        assert!(!check.out.contains("\nhook: "), "{}", check.out);

        let removed = setup(folder.path(), &["--remove"]);
        assert_eq!(removed.code, 0, "{}", removed.err);
        assert!(
            removed.out.starts_with("left as it is: `"),
            "{}",
            removed.out
        );
        assert_eq!(settings(&folder), before);

        // The plain hook is added beside it, and taken out alone.
        let new = after(&before);
        let plain = r#""hooks": [{ "type": "command", "command": "guardlint hook" }]"#;
        assert_eq!(new.matches(plain).count(), 4, "{new}");
        fs::write(folder.path().join(SETTINGS), new).unwrap();
        setup(folder.path(), &["--remove"]);
        assert_eq!(settings(&folder), before);
    }
    // It wakes the agent.
    let wakes = r#""command": "guardlint hook", "async": true, "asyncRewake": true"#;
    let folder = project(&[(SETTINGS, &with_command(wakes))]);
    assert_eq!(setup(folder.path(), &["--check"]).code, 0);
}

#[test]
fn check_does_not_count_what_uv_adds_to_the_path() {
    // Beside the program, so that it can be a link to the same file.
    let program = Path::new(env!("CARGO_BIN_EXE_guardlint"));
    let folder = TempDir::new_in(program.parent().unwrap()).unwrap();
    let folder = folder.path();
    let bin = folder.join("env/bin");
    let own = bin.join(program.file_name().unwrap());
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir(folder.join(".claude")).unwrap();
    fs::write(folder.join(SETTINGS), NEW).unwrap();
    fs::hard_link(program, &own).unwrap();
    let check = |uv: Option<&str>, path: &[&Path]| {
        let mut command = Command::new(&own);
        command
            .args(["setup", "claude", "--check"])
            .current_dir(folder)
            .env("CLAUDE_CONFIG_DIR", folder.join("own"))
            .env("PATH", std::env::join_paths(path).unwrap())
            .env_remove("UV");
        if let Some(uv) = uv {
            command.env("UV", uv);
        }
        let output = command.output().unwrap();
        let out = String::from_utf8(output.stdout).unwrap();
        (output.status.code().unwrap(), out)
    };
    // uv started another program, which started one that is in no environment.
    assert_eq!(check(Some("uv"), &[&bin]).0, 0);
    fs::write(folder.join("env/pyvenv.cfg"), "").unwrap();
    let (code, out) = check(Some("uv"), &[&bin]);
    let problem = "problem: `guardlint` is on the PATH only because uv started this command";
    assert!(code == 1 && out.contains(problem), "{out}");
    // The environment is active in the terminal too.
    assert_eq!(check(Some("uv"), &[&bin, &bin]).0, 0);
    assert_eq!(check(None, &[&bin]).0, 0);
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
