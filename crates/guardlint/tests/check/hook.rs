//! `guardlint hook`, which coding agents run after an edit.

use std::fs::{self, TryLockError};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use super::{BAN, PLUGIN, git, project, run};

/// The exit code, and what is on standard error. Nothing may be on standard output.
pub(super) fn hook(folder: &Path, project: Option<&Path>, input: &str) -> (i32, String) {
    hook_with(folder, project, input, &[])
}

fn hook_with(
    folder: &Path,
    project: Option<&Path>,
    input: &str,
    options: &[&str],
) -> (i32, String) {
    let child = start_hook(folder, project, input, options);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.stdout, b"");
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn start_hook(folder: &Path, project: Option<&Path>, input: &str, options: &[&str]) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_guardlint"));
    command
        .arg("hook")
        .args(options)
        .current_dir(folder)
        .env_remove("VIRTUAL_ENV")
        .env_remove("CONDA_PREFIX")
        .env_remove("CLAUDE_PROJECT_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(project) = project {
        command.env("CLAUDE_PROJECT_DIR", project);
    }
    let mut child = command.spawn().unwrap();
    let written = child.stdin.take().unwrap().write_all(input.as_bytes());
    // With a mistake in its options, the hook may end before it reads anything.
    if let Err(error) = written {
        assert_eq!(error.kind(), ErrorKind::BrokenPipe, "{error}");
    }
    child
}

pub(super) fn edit(path: &Path) -> String {
    serde_json::json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Edit",
        "tool_input": { "file_path": path },
    })
    .to_string()
}

#[test]
fn a_hook_tells_the_agent_about_the_file_it_edited() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", "getattr(1, 'a')\n"),
        ("other.py", "getattr(1, 'b')\n"),
        ("clean.py", "x = 1\n"),
        ("notes.txt", "getattr(1, 'a')\n"),
        ("sub/x.py", ""),
    ]);
    let at = |name: &str| edit(&folder.path().join(name));
    let (code, err) = hook(folder.path(), None, &at("a.py"));
    assert_eq!(code, 2);
    assert!(err.starts_with("1 problem in 1 file\n"), "{err}");
    assert!(err.contains("\na.py:1:1: local/dynamic"), "{err}");
    assert!(err.contains("Use the attribute."), "{err}");
    assert!(!err.contains("leaves out"), "{err}");
    assert!(!err.contains("other.py"), "{err}");

    for name in ["clean.py", "notes.txt", "deleted.py"] {
        assert_eq!(hook(folder.path(), None, &at(name)), (0, String::new()));
    }
    for input in ["{}", r#"{"tool_input": {"command": "ls"}}"#] {
        assert_eq!(hook(folder.path(), None, input), (0, String::new()));
    }
    // Wherever the agent is now.
    let (code, _) = hook(&folder.path().join("sub"), Some(folder.path()), &at("a.py"));
    assert_eq!(code, 2);
}

#[test]
fn a_hook_shows_the_line_of_code() {
    let text = "def f(x):\n\treturn getattr(x, 'a'),\tgetattr(x, 'b')  # \u{1b}[2K\u{202e}\n\n\ngetattr(\n    1, 'c')\n";
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", text),
        ("broken.py", "x = 1\ny = = 2\n"),
        ("empty.py", "\u{feff}getattr(1, 'a')"),
    ]);
    let at = |name: &str| hook(folder.path(), None, &edit(&folder.path().join(name))).1;
    let err = at("a.py");
    // Two on one line show it once.
    assert_eq!(err.matches("    | ").count(), 2, "{err}");
    let line = "\n    | return getattr(x, 'a'), getattr(x, 'b')  # \\u{1b}[2K\\u{202e}\na.py:5:1: ";
    assert!(err.contains(line), "{err}");
    assert!(err.ends_with("\n    | getattr(\n"), "{err}");
    assert!(at("broken.py").ends_with("\n    | y = = 2\n"));
    assert!(at("empty.py").ends_with("\n    | getattr(1, 'a')\n"));
    // Not in a run of `check`, where a person or a program reads it.
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert!(!outcome.out.contains("    | "), "{}", outcome.out);
}

/// Claude Code cuts longer output to its first 2,000 characters.
#[test]
fn a_hook_says_first_how_to_fix_and_does_not_list_everything() {
    let config = r#"
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Not commit."
"#;
    let certain = "getattr(1, 'a')\n".repeat(5000);
    let possible = format!("def f(x):\n{}", "    x.commit()\n".repeat(30));
    let folder = project(&[
        ("guardlint.toml", config),
        ("a.py", &certain),
        ("both.py", &format!("{certain}{possible}")),
    ]);
    let (code, err) = hook(
        folder.path(),
        Some(folder.path()),
        &edit(&folder.path().join("a.py")),
    );
    assert_eq!(code, 2);
    assert!(err.starts_with("5000 problems in 1 file\nThis leaves out 4980 of them"));
    assert!(err.contains(":\n  guardlint check a.py\n"), "{err}");
    assert!(err.contains("local/dynamic: 4980 more\n"), "{err}");
    let help = err.find("Use the attribute.").unwrap();
    assert!(help < err.find("a.py:1:1:").unwrap(), "{err}");
    assert_eq!(err.matches("\na.py:").count(), 20, "{err}");
    assert!(err.len() < 10_000, "{}", err.len());

    // As text, `guardlint check` shows only some of those that are possible.
    let (_, err) = hook(
        folder.path(),
        Some(folder.path()),
        &edit(&folder.path().join("both.py")),
    );
    assert!(err.contains("\nThis leaves out 4990 of them"), "{err}");
    assert!(
        err.contains("\n  guardlint check --format json both.py\n"),
        "{err}"
    );
    assert!(err.contains("local/commit: 10 more that may"), "{err}");

    // That one still lists everything that is certain.
    let checked = super::run(folder.path(), &["check", "a.py"]).out;
    assert!(checked.starts_with("a.py:1:1:"));
    assert_eq!(checked.matches("a.py:").count(), 5000);
}

/// After a command, the agent does not know which files that were, and does not hear about them again.
#[test]
fn a_hook_names_the_files_with_findings_that_it_does_not_show() {
    let folder = repository(&[("guardlint.toml", BAN)]);
    let folder = folder.path();
    let write = |name: &str, uses: usize| {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "getattr(1, 'a')\n".repeat(uses)).unwrap();
    };
    write("a.py", 30);
    write("b.py", 3);
    write("sub dir/c'd.py", 25);
    let (_, err) = hook(folder, Some(folder), COMMAND);
    assert!(
        err.starts_with("58 problems in 3 files\nThis leaves out 38 of them"),
        "{err}"
    );
    let command = r"  guardlint check a.py 'sub dir/c'\''d.py'";
    assert!(err.lines().any(|line| line == command), "{err}");
    for (file, shown) in [("a.py", 9), ("b.py", 3), ("sub dir/c'd.py", 8)] {
        assert_eq!(err.matches(&format!("\n{file}:")).count(), shown, "{err}");
    }

    // Too many to name.
    commit(folder);
    for number in 100..400 {
        write(&format!("src/app/x{number}.py"), 2);
    }
    let (_, err) = hook(folder, Some(folder), COMMAND);
    assert!(
        err.starts_with("600 problems in 300 files\nThis leaves out 580 of them"),
        "{err}"
    );
    assert!(err.contains(":\n  guardlint check src/app\n"), "{err}");
    let unseen = "\nNothing is shown here of 280 files: src/app/x120.py src/app/x121.py ";
    assert!(err.contains(unseen), "{err}");
    assert!(err.contains(" src/app/x139.py and 260 more\n"), "{err}");
    assert!(err.len() <= 8_000, "{}", err.len());
    let checked = super::run(folder, &["check", "src/app"]).out;
    assert!(checked.ends_with("600 problems in 300 files\n"));
}

#[test]
fn long_advice_does_not_hide_findings() {
    let config = BAN.replace("Use the attribute.", &"Use the attribute. ".repeat(500));
    let source = "getattr(1, 'a')\n".repeat(30);
    let folder = project(&[("guardlint.toml", &config), ("a.py", &source)]);
    let (_, err) = hook(folder.path(), None, &edit(&folder.path().join("a.py")));
    assert_eq!(err.matches("\na.py:").count(), 20, "{err}");
}

/// The command that the hook names, run where it says, with the arguments as a shell would pass them.
fn run_named_command(err: &str) -> super::Outcome {
    let (start, rest) = err.split_once(":\n  guardlint ").unwrap();
    let folder = start.rsplit_once("run this in ").unwrap().1;
    let arguments: Vec<_> = rest.lines().next().unwrap().split(' ').collect();
    // On Windows, the colon of a drive is in quotes.
    let arguments: Vec<_> = arguments
        .iter()
        .map(|text| text.trim_matches('\''))
        .collect();
    super::run(Path::new(folder), &arguments)
}

#[test]
fn the_command_that_a_hook_names_uses_the_settings_that_the_user_chose() {
    let folder = repository(&[
        ("guardlint.toml", "select = []\n"),
        ("tools/ci.toml", BAN),
        ("src/a.py", ""),
        ("tools/a.py", ""),
    ]);
    let main = folder.path();
    let trees = project(&[]);
    let tree = trees.path().join("tree");
    let name = tree.to_str().unwrap();
    git(main, &["worktree", "add", "-q", name, "-b", "tree"]);
    let bad = "getattr(1, 'a')\n".repeat(30);
    for top in [main, &tree] {
        for (code, err) in both_ways_with("tools/ci.toml", main, &top.join("src/a.py"), &bad) {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("check --config ci.toml "), "{err}");
            let out = run_named_command(&err).out;
            assert!(out.ends_with("30 problems in 1 file\n"), "{err}{out}");
        }
        // Files on both sides of the settings, and too many to name.
        for number in 0..30 {
            for place in ["src", "tools"] {
                let file = top.join(format!("{place}/b{number}.py"));
                fs::write(file, "getattr(1, 'a')\n").unwrap();
            }
        }
        let (_, err) = hook_with(top, Some(main), COMMAND, &["--config", "tools/ci.toml"]);
        assert!(err.contains("To see more, "), "{err}");
        let out = run_named_command(&err).out;
        assert!(out.ends_with("90 problems in 62 files\n"), "{err}{out}");
    }
}

#[test]
fn a_hook_shows_less_of_each_rule_when_there_are_many() {
    let mut config = "select = []\n".to_string();
    let mut code = "import m\n".to_string();
    for id in 0..30 {
        config += &format!("[[ban]]\nid = \"b{id}\"\nnames = [\"m.f{id}\"]\nmessage = \"No.\"\n");
        code += &format!("m.f{id}()\n").repeat(25);
    }
    let folder = project(&[("guardlint.toml", &config), ("a.py", &code)]);
    let (_, err) = hook(
        folder.path(),
        Some(folder.path()),
        &edit(&folder.path().join("a.py")),
    );
    assert!(err.len() <= 10_000, "{}", err.len());
    let shown = err.matches("\na.py:").count();
    assert!((60..600).contains(&shown), "{shown}");
    assert!(
        err.contains(&format!("\nThis leaves out {} of them", 750 - shown)),
        "{err}"
    );
    for id in 0..30 {
        assert!(err.contains(&format!(": local/b{id}: ")), "{id}: {err}");
    }
}

#[test]
fn a_hook_leaves_files_outside_the_project_alone() {
    let folder = project(&[("guardlint.toml", BAN)]);
    let scratch = project(&[("a.py", "getattr(1, 'a')\n")]);
    let input = edit(&scratch.path().join("a.py"));
    assert_eq!(hook(folder.path(), None, &input).0, 0);

    let both = project(&[
        ("in/guardlint.toml", BAN),
        ("out/a.py", "getattr(1, 'a')\n"),
    ]);
    let input = edit(Path::new("../out/a.py"));
    assert_eq!(hook(&both.path().join("in"), None, &input).0, 0);
}

#[test]
fn a_hook_that_cannot_run_tells_the_person_and_not_the_agent() {
    let folder = project(&[("guardlint.toml", "selct = []\n"), ("a.py", "x = 1\n")]);
    let input = edit(&folder.path().join("a.py"));
    for input in [input.as_str(), "", "not JSON"] {
        let (code, err) = hook(folder.path(), None, input);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("could not check the edited file"), "{err}");
    }
}

#[test]
fn a_hook_leaves_recorded_violations_out() {
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let outcome = super::run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let input = edit(&folder.path().join("a.py"));
    assert_eq!(hook(folder.path(), None, &input).0, 0);
}

#[test]
fn a_hook_reads_only_what_it_needs() {
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let input = r#"{"tool_input": {"file_path": "a.py", "new_string": "\ud83d"}, "x": [1]}"#;
    assert_eq!(hook(folder.path(), None, input).0, 2);
}

#[cfg(unix)]
#[test]
fn a_hook_finds_the_record_through_a_link() {
    let folder = project(&[("real/a.py", "x: int = getattr(1, 'a')\n")]);
    let (real, link) = (folder.path().join("real"), folder.path().join("link"));
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let outcome = super::run(&real, &["baseline", "--allow-more"]);
    assert!(outcome.out.contains("recorded 1"), "{}", outcome.out);
    for (project, file) in [(&real, &link), (&link, &real), (&link, &link)] {
        let input = edit(&file.join("a.py"));
        assert_eq!(hook(project, Some(project), &input), (0, String::new()));
    }
}

/// `include` decides which hidden files count, also when it names the project another way than the edit does.
#[cfg(unix)]
#[test]
fn a_hook_follows_include_through_a_link() {
    let folder = project(&[]);
    let (real, link) = (folder.path().join("real"), folder.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let include = |entry: &Path| format!("include = ['{}']\n{BAN}", entry.display());
    fs::write(real.join("guardlint.toml"), include(&link.join(".tools"))).unwrap();
    commit(&real);
    fs::create_dir(real.join(".tools")).unwrap();
    for name in [".tools/new.py", "other.py"] {
        fs::write(real.join(name), "getattr(1, 'a')\n").unwrap();
    }
    let config = link.join("guardlint.toml");
    let chosen = ["--config", config.to_str().unwrap()];
    for options in [&[][..], &chosen] {
        let edit = |name: &str| hook_with(&real, Some(&real), &edit(&real.join(name)), options);
        let (code, err) = edit(".tools/new.py");
        assert_eq!(code, 2, "{options:?}: {err}");
        assert!(err.contains("\n.tools/new.py:1:1: "), "{options:?}: {err}");
        let (code, err) = edit("other.py");
        assert_eq!(code, 0, "{options:?}: {err}");
    }
    // An entry that is gone may be the one that was meant for a file, but not for one that another covers.
    let gone = include(&link.join(".tools")).replacen("['", "['gone', '", 1);
    fs::write(real.join("guardlint.toml"), gone).unwrap();
    let (code, err) = hook_with(
        &real,
        Some(&real),
        &edit(&real.join(".tools/new.py")),
        &chosen,
    );
    assert!(!err.contains("does not exist"), "{code}: {err}");
}

const PYTHON_RULE: &str = r#"
from guardlint import file_rule

@file_rule(help="Delete it.", bad=["x = 1"])
def no_code(file):
    """Bans code."""
    yield 1, "there is code"
"#;

/// Two projects side by side, `own` and `other`, that each have a ban and a rule in Python.
fn two_projects_with_python_rules() -> TempDir {
    let settings = format!("[python-plugins]\npaths = ['lint']\n{BAN}");
    let settings = settings.replace("select = []\n", "");
    let folder = project(&[]);
    for name in ["own", "other"] {
        for (file, text) in [
            ("guardlint.toml", settings.as_str()),
            ("lint/rules.py", PYTHON_RULE),
            ("sub/a.py", "getattr(1, 'a')\n"),
        ] {
            let path = folder.path().join(name).join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }
    folder
}

const LEFT_OUT: &str = "rules in Python did not run, because the hook runs them only for";

#[test]
fn a_hook_runs_python_rules_only_for_its_own_project() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    // Its settings may be in a folder above it.
    for project in [&own, &own.join("sub")] {
        let (code, err) = hook(project, Some(project), &edit(&own.join("sub/a.py")));
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("python/no-code"), "{err}");
        assert!(err.contains("local/dynamic"), "{err}");
        assert!(!err.contains(LEFT_OUT), "{err}");

        // Also when the agent is there now.
        for here in [&own, &other] {
            let (code, err) = hook(here, Some(project), &edit(&other.join("sub/a.py")));
            assert_eq!(code, 2, "{err}");
            assert!(!err.contains("python/no-code"), "{err}");
            assert!(err.contains("local/dynamic"), "{err}");
            assert!(err.contains(LEFT_OUT), "{err}");
        }
    }

    // Without a folder that it was started in, where the agent is now does not count.
    for project in [
        None,
        Some(Path::new("")),
        Some(Path::new(".")),
        Some(&own.join("gone")),
    ] {
        let (code, err) = hook(&own, project, &edit(&own.join("sub/a.py")));
        assert_eq!(code, 2, "{err}");
        assert!(!err.contains("python/no-code"), "{err}");
        assert!(err.contains("local/dynamic"), "{err}");
        assert!(err.contains("`CLAUDE_PROJECT_DIR` has to name"), "{err}");
    }

    // A folder above both, without settings, makes neither of them its own.
    let above = folder.path();
    let (_, err) = hook(above, Some(above), &edit(&own.join("sub/a.py")));
    assert!(!err.contains("python/no-code"), "{err}");
    assert!(err.contains(LEFT_OUT), "{err}");
}

#[test]
fn a_hook_runs_python_rules_only_for_its_own_project_after_a_command() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    git(&own, &["init", "-q"]);
    git(&other, &["init", "-q"]);
    let (code, err) = hook(&other, Some(&own), COMMAND);
    assert_eq!(code, 2, "{err}");
    let (first, second) = err.split_once("using the settings in").unwrap();
    assert!(first.contains("python/no-code"), "{err}");
    assert!(second.contains("local/dynamic"), "{err}");
    assert!(!second.contains("python/no-code"), "{err}");
    assert!(err.contains(LEFT_OUT), "{err}");
}

#[test]
fn a_hook_tells_about_its_own_project_first_whatever_its_notes() {
    let code = "getattr(x, 'a')\n";
    let files = [
        ("guardlint.toml", BAN),
        ("around.py", ""),
        ("one/guardlint.toml", BAN),
        ("one/other.py", ""),
        ("two/guardlint.toml", BAN),
        ("two/pkg/own.py", ""),
    ];
    let check = |folder: &TempDir, note: &str| {
        for file in ["around.py", "one/other.py", "two/pkg/own.py"] {
            fs::write(folder.path().join(file), code).unwrap();
        }
        let two = folder.path().join("two");
        let (status, err) = hook(&two, Some(&two), COMMAND);
        assert_eq!(status, 2, "{err}");
        assert!(err.contains(note), "{err}");
        let place = |file: &str| err.find(&format!("{file}:1:1")).expect(file);
        assert!(place("own.py") < place("around.py"), "{err}");
        assert!(place("own.py") < place("other.py"), "{err}");
        // What is between them says which project the other one is.
        let between = &err[place("own.py")..place("other.py")];
        assert!(between.contains("using the settings in"), "{err}");
    };
    // Settings that are nearer to the file, but not used.
    let folder = repository(&files);
    fs::write(folder.path().join("two/pkg/guardlint.toml"), BAN).unwrap();
    check(&folder, "are not used, because");
    #[cfg(unix)]
    {
        let folder = repository(&files);
        let link = folder.path().join("two/pkg/pyproject.toml");
        std::os::unix::fs::symlink("missing", link).unwrap();
        check(&folder, "is a broken link");
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_the_settings_does_not_make_a_project_its_own() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    fs::remove_file(other.join("guardlint.toml")).unwrap();
    std::os::unix::fs::symlink(own.join("guardlint.toml"), other.join("guardlint.toml")).unwrap();
    let (_, err) = hook(&own, Some(&own), &edit(&other.join("sub/a.py")));
    assert!(!err.contains("python/no-code"), "{err}");

    // A link to the project itself does.
    let link = folder.path().join("link");
    std::os::unix::fs::symlink(&own, &link).unwrap();
    let sub = folder.path().join("sub");
    std::os::unix::fs::symlink(own.join("sub"), &sub).unwrap();
    for (project, file) in [(&own, &link), (&link, &own), (&link, &link), (&sub, &own)] {
        let (_, err) = hook(project, Some(project), &edit(&file.join("sub/a.py")));
        assert!(err.contains("python/no-code"), "{err}");
    }
}

#[test]
fn a_project_with_only_python_rules_is_not_blamed_for_its_settings() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    let settings = "select = []\n[python-plugins]\npaths = ['lint']\n";
    fs::write(other.join("guardlint.toml"), settings).unwrap();
    let (code, err) = hook(&own, Some(&own), &edit(&other.join("sub/a.py")));
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("were left out and no other rule"), "{err}");
}

#[test]
fn a_hook_without_python_rules_names_the_option() {
    let folder = two_projects_with_python_rules();
    let own = folder.path().join("own");
    let input = edit(&own.join("sub/a.py"));
    let (code, err) = hook_with(&own, None, &input, &["--no-python-plugins"]);
    assert_eq!(code, 2, "{err}");
    assert!(!err.contains("python/no-code"), "{err}");
    assert!(err.contains("because of `--no-python-plugins`"), "{err}");

    // So the command that it names must not run them either.
    fs::write(own.join("sub/a.py"), "getattr(1, 'a')\n".repeat(21)).unwrap();
    let (_, err) = hook_with(&own, None, &input, &["--no-python-plugins"]);
    assert!(
        err.contains("\n  guardlint check --no-python-plugins sub/a.py\n"),
        "{err}"
    );
}

/// What a hook gets after a shell command, which does not say what the command changed.
pub(super) const COMMAND: &str =
    r#"{"tool_name": "Bash", "tool_input": {"command": "\ud83d ..."}}"#;
const NOTHING: (i32, String) = (0, String::new());

/// A project with everything committed.
fn repository(files: &[(&str, &str)]) -> TempDir {
    let folder = project(files);
    commit(folder.path());
    folder
}

pub(super) fn commit(folder: &Path) {
    git(folder, &["init", "-q"]);
    git(folder, &["add", "--all"]);
    let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(folder, &[&who[..], &["commit", "-qm", "x"]].concat());
}

#[test]
fn a_hook_tells_the_agent_once_about_files_that_a_command_changed() {
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("changed.py", "x = 1\n"),
        ("staged.py", "x = 1\n"),
        ("deleted.py", "x = 1\n"),
        ("old.py", "getattr(1, 'old')\n"),
    ]);
    let at = |name: &str| folder.path().join(name);
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);

    fs::write(at("changed.py"), "getattr(1, 'a')\n").unwrap();
    fs::write(at("staged.py"), "getattr(1, 'a')\n").unwrap();
    git(folder.path(), &["add", "staged.py"]);
    fs::create_dir(at("new é")).unwrap();
    fs::write(at("new é/a b.py"), "getattr(1, 'a')\n").unwrap();
    fs::remove_file(at("deleted.py")).unwrap();
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    for name in ["changed.py", "staged.py", "new é/a b.py"] {
        assert!(err.contains(&format!("{name}:1:1: local/dynamic")), "{err}");
    }
    assert!(!err.contains("old.py"), "{err}");
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);

    // Only the one that changed again.
    fs::write(at("changed.py"), "getattr(1, 'b')\n").unwrap();
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("1 problem in 1 file\n"), "{err}");
}

#[test]
fn a_hook_says_nothing_about_a_command_that_changed_no_python() {
    let folder = repository(&[("guardlint.toml", BAN), (".gitignore", "ignored.py\n")]);
    for (name, text) in [
        ("notes.txt", "getattr(1, 'a')\n"),
        ("ignored.py", "getattr(1, 'a')\n"),
        ("clean.py", "x = 1\n"),
        ("env/pyvenv.cfg", ""),
        ("env/bin/tool", "#!/usr/bin/python\ngetattr(1, 'a')\n"),
        ("env/lib/site-packages/a.py", "getattr(1, 'a')\n"),
    ] {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        assert_eq!(hook(folder.path(), None, COMMAND), NOTHING, "{name}");
    }
}

#[test]
fn a_hook_does_not_repeat_after_a_command_what_it_said_about_an_edit() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "x = 1\n")]);
    let file = folder.path().join("a.py");
    fs::write(&file, "getattr(1, 'a')\n").unwrap();
    assert_eq!(hook(folder.path(), None, &edit(&file)).0, 2);
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);
    // An edit is always answered.
    assert_eq!(hook(folder.path(), None, &edit(&file)).0, 2);
}

/// What a hook of Claude Code gets, which names the agent.
fn from_agent((session, agent): (&str, Option<&str>), input: &str) -> String {
    let mut start = format!("{{\"session_id\": {session:?}, ");
    if let Some(agent) = agent {
        start += &format!("\"agent_id\": {agent:?}, ");
    }
    if !input.contains("hook_event_name") {
        start += "\"hook_event_name\": \"PostToolUse\", ";
    }
    input.replacen('{', &start, 1)
}

/// The exit code, and all that the agent hears.
fn heard(folder: &Path, input: &str, options: &[&str]) -> (i32, String) {
    let output = start_hook(folder, Some(folder), input, options)
        .wait_with_output()
        .unwrap();
    let code = output.status.code().unwrap();
    if output.stdout.is_empty() {
        return (code, String::from_utf8(output.stderr).unwrap());
    }
    assert_eq!((code, output.stderr), (0, Vec::new()));
    let shown: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let shown = &shown["hookSpecificOutput"];
    assert_eq!(shown["hookEventName"], "PostToolUse");
    let text = shown["additionalContext"].as_str().unwrap().to_string();
    (code, text)
}

const MAIN: (&str, Option<&str>) = ("s", None);
const SUBAGENT: (&str, Option<&str>) = ("s", Some("a"));

#[test]
fn a_hook_does_not_say_that_findings_are_gone_while_another_file_can_not_be_read() {
    let rule = "select = [\"structure/no-unused-private-function\"]\n";
    let folder = repository(&[("guardlint.toml", rule), ("a.py", ""), ("b.py", "x = 1\n")]);
    let here = folder.path();
    let write = |name: &str, text: &str| fs::write(here.join(name), text).unwrap();
    let edited = || heard(here, &from_agent(MAIN, &edit(&here.join("a.py"))), &[]);

    write("a.py", "def _old():\n    return 1\n");
    assert_eq!(edited().0, 2);
    write("b.py", "x = = 1\n");
    let (code, text) = edited();
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("no longer"), "{text}");
    // Now something uses it.
    write("b.py", "from a import _old\n");
    assert!(edited().1.contains("no longer finds"));
}

#[test]
fn a_hook_says_once_that_the_findings_are_gone() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", ""), ("b.py", "x = 1\n")]);
    let here = folder.path();
    let write = |name: &str, text: &str| fs::write(here.join(name), text).unwrap();
    let edited = |agent, name: &str| heard(here, &from_agent(agent, &edit(&here.join(name))), &[]);
    let command = || heard(here, &from_agent(MAIN, COMMAND), &[]);
    let gone = "guardlint no longer finds the problems that it reported in a.py.";

    write("a.py", "getattr(1, 'a')\ngetattr(1, 'b')\n");
    assert_eq!(edited(SUBAGENT, "a.py").0, 2);
    assert_eq!(edited(MAIN, "a.py").0, 2);
    // It says nothing about files that were clean, or while something is left.
    assert_eq!(edited(MAIN, "b.py"), NOTHING);
    write("a.py", "getattr(1, 'b')\n");
    assert!(edited(MAIN, "a.py").1.starts_with("1 problem"));
    // A file that can't be read says nothing about what is in it.
    write("a.py", "x = = 1\n");
    assert!(!edited(MAIN, "a.py").1.contains("no longer"));
    write("a.py", "x = 1\n");
    assert_eq!(edited(MAIN, "a.py"), (0, gone.to_string()));
    assert_eq!(edited(MAIN, "a.py"), NOTHING);
    // Each agent hears about what it was told itself.
    assert_eq!(edited(("other", None), "a.py"), NOTHING);
    assert_eq!(edited(SUBAGENT, "a.py").1, gone);

    // After a command too, and next to findings in other files.
    write("a.py", "getattr(1, 'a')\n");
    assert_eq!(command().0, 2);
    write("a.py", "x = 2\n");
    write("b.py", "getattr(1, 'a')\n");
    let (code, text) = command();
    assert_eq!(code, 2);
    assert!(
        text.starts_with(&format!("{gone}\n1 problem in 2 files\n")),
        "{text}"
    );
    write("b.py", "x = 2\n");
    assert_eq!(command().1, gone.replace("a.py", "b.py"));
    assert_eq!(command(), NOTHING);
}

/// A ban with advice that is longer than one sentence.
const LONG_BAN: &str = r#"
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute. A helper is no fix."
[[ban]]
id = "print"
names = ["builtins.print"]
message = "Use the log. Do not write to a file."
"#;

/// What an agent hears that wants to stop. Empty if it may.
fn at_end(folder: &Path, agent: (&str, Option<&str>), options: &[&str]) -> String {
    at_end_with(folder, agent, false, options)
}

fn at_end_with(
    folder: &Path,
    agent: (&str, Option<&str>),
    is_kept_going: bool,
    options: &[&str],
) -> String {
    let event = agent.1.map_or("Stop", |_| "SubagentStop");
    let input = serde_json::json!({ "hook_event_name": event, "stop_hook_active": is_kept_going });
    let input = from_agent(agent, &input.to_string());
    let output = start_hook(folder, Some(folder), &input, options)
        .wait_with_output()
        .unwrap();
    assert_eq!((output.status.code(), output.stderr), (Some(0), Vec::new()));
    if output.stdout.is_empty() {
        return String::new();
    }
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["decision"], "block");
    answer["reason"].as_str().unwrap().to_string()
}

#[test]
fn a_hook_reminds_an_agent_that_wants_to_stop_once() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", ""), ("b.py", "")]);
    let here = folder.path();
    let write = |name: &str, text: &str| fs::write(here.join(name), text).unwrap();
    let edited = |agent, name: &str| heard(here, &from_agent(agent, &edit(&here.join(name))), &[]);

    // What it was not told about is not its own, or nobody knows.
    write("b.py", "getattr(1, 'b')\n");
    assert_eq!(at_end(here, MAIN, &[]), "");
    write("a.py", "getattr(1, 'a')\ngetattr(1, 'b')\n");
    assert_eq!(edited(MAIN, "a.py").0, 2);
    assert_eq!(at_end(here, SUBAGENT, &[]), "");
    // One of them is gone by now, and another is new.
    write("a.py", "getattr(1, 'c')\n\ngetattr(1, 'b')\n");
    let text = at_end(here, MAIN, &[]);
    assert!(
        text.starts_with("Before you stop, ") && text.contains("\n1 problem in 1 file\n"),
        "{text}"
    );
    assert!(
        text.ends_with(
            "a.py:3:1: local/dynamic: `builtins.getattr` is banned\n    | getattr(1, 'b')\n"
        ),
        "{text}"
    );
    // Not again, also in later turns, until it hears of the finding again.
    assert_eq!(at_end(here, MAIN, &[]), "");
    // The change that it was not told about is still found after a command.
    assert!(
        heard(here, &from_agent(MAIN, COMMAND), &[])
            .1
            .contains("getattr(1, 'c')")
    );
    assert_eq!(at_end(here, MAIN, &[]).matches("getattr(1").count(), 3);
    assert_eq!(edited(MAIN, "a.py").0, 2);
    // Never when a hook has kept the agent going in this turn, and not later about the same either.
    assert_eq!(at_end_with(here, MAIN, true, &[]), "");
    assert_eq!(at_end(here, MAIN, &[]), "");

    // A subagent has its own.
    assert_eq!(edited(SUBAGENT, "a.py").0, 2);
    assert_eq!(at_end(here, MAIN, &[]), "");
    assert!(at_end(here, SUBAGENT, &[]).contains("a.py:1:1"));
}

#[test]
fn a_hook_lets_an_agent_stop_that_left_nothing_behind() {
    let after = |change: &dyn Fn(&Path), options: &[&str]| {
        let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
        let here = folder.path();
        fs::write(here.join("a.py"), "getattr(1, 'a')\n").unwrap();
        let input = from_agent(MAIN, &edit(&here.join("a.py")));
        assert_eq!(heard(here, &input, options).0, 2);
        change(here);
        at_end(here, MAIN, options)
    };
    let write = |text: &'static str| move |here: &Path| fs::write(here.join("a.py"), text).unwrap();
    assert_ne!(after(&|_| {}, &[]), "");
    assert_eq!(after(&write("x = 1\n"), &[]), "");
    let excepted = "getattr(1, 'a')  # guardlint: ignore[local/dynamic] a name from the user\n";
    assert_eq!(after(&write(excepted), &[]), "");
    assert_eq!(
        after(&|here| fs::remove_file(here.join("a.py")).unwrap(), &[]),
        ""
    );
    let record = |here: &Path| assert_eq!(run(here, &["baseline", "--allow-more"]).code, 0);
    assert_eq!(after(&record, &[]), "");
    // A commit alone makes nothing better, unless the hook looks only at what is newer.
    assert_ne!(after(&commit, &[]), "");
    assert_eq!(after(&commit, &["--since", "HEAD"]), "");
}

/// What Claude Code says after its tool `Write` made a file.
fn made(path: &Path) -> String {
    serde_json::json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": path },
        "tool_response": { "type": "create" },
    })
    .to_string()
}

/// What an agent hears at the end that made these files with its tool.
fn after_making(before: &[(&str, &str)], files: &[(&str, &str)]) -> String {
    let folder = repository(before);
    make(folder.path(), files);
    at_end(folder.path(), MAIN, &[])
}

fn make(here: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        fs::write(here.join(name), text).unwrap();
        let input = from_agent(MAIN, &made(&here.join(name)));
        assert_eq!(heard(here, &input, &[]), NOTHING);
    }
}

const PACKAGE: [(&str, &str); 3] = [
    ("guardlint.toml", BAN),
    ("shop/cart.py", "x = 1\n"),
    ("setup.py", ""),
];

#[test]
fn a_hook_names_scripts_that_an_agent_leaves_in_the_top_folder() {
    let folder = repository(&PACKAGE);
    let here = folder.path();
    // One that uses the other is no reason to keep it.
    let files = [
        ("repro.py", "x = 1\n"),
        ("test-edge.py", "import repro\n"),
        ("gone.py", ""),
        ("shop/new.py", ""),
    ];
    make(here, &files);
    fs::remove_file(here.join("gone.py")).unwrap();
    git(here, &["add", "repro.py"]);
    assert_eq!(at_end(here, SUBAGENT, &[]), "");
    let text = at_end(here, MAIN, &[]);
    assert!(
        text.contains(
            "no other file that mentions them: repro.py, test-edge.py. Is each still needed?"
        ),
        "{text}"
    );
    assert!(!text.contains("problem"), "{text}");
    // Once, also when the agent changes the file.
    let input = from_agent(MAIN, &edit(&here.join("repro.py")));
    assert_eq!(heard(here, &input, &[]), NOTHING);
    assert_eq!(at_end(here, MAIN, &[]), "");

    // Next to findings.
    make(here, &[("other.py", "")]);
    fs::write(here.join("repro.py"), "getattr(1, 'a')\n").unwrap();
    assert_eq!(heard(here, &input, &[]).0, 2);
    let text = at_end(here, MAIN, &[]);
    assert!(
        text.contains("repro.py:1:1: ") && text.contains("mentions them: other.py."),
        "{text}"
    );
}

#[test]
fn a_hook_leaves_scripts_alone_that_may_belong_in_the_top_folder() {
    let repro = [("repro.py", "")];
    assert_ne!(after_making(&PACKAGE, &repro), "");
    let with = |file| [&PACKAGE[..], &[file]].concat();
    // Another file mentions it, in whatever way.
    for (name, text) in [
        ("pyproject.toml", "[project.scripts]\nx = \"repro:main\"\n"),
        ("setup.cfg", "[options]\npy_modules =\n    repro\n"),
        ("Makefile", "x:\n\tflask --app repro run\n"),
        ("README.md", "Run `python -m repro`.\n"),
        ("shop/a.py", "import os, repro\n"),
        ("__init__.py", "from . import (\n    repro,\n)\n"),
    ] {
        assert_eq!(after_making(&with((name, text)), &repro), "", "{name}");
    }
    // Also one that is not in git yet, unless it is so large that it must be data.
    for (length, is_named) in [(0, false), (1_000_000, true)] {
        let folder = repository(&PACKAGE);
        let text = format!("import repro\n{}", "#".repeat(length));
        fs::write(folder.path().join("shop/new.py"), text).unwrap();
        make(folder.path(), &repro);
        assert_eq!(!at_end(folder.path(), MAIN, &[]).is_empty(), is_named);
    }
    // Among several, only that one, also when the name of one is in that of another.
    let several = [("repro.py", ""), ("a-repro.py", ""), ("b.py", "")];
    let text = after_making(&with(("shop/a.py", "# a-repro\n")), &several);
    assert!(text.contains("mentions them: b.py."), "{text}");
    // A part of a word is another one.
    for text in ["import repro_all\n", "reproduce\n"] {
        assert_ne!(
            after_making(&with(("shop/a.py", text)), &repro),
            "",
            "{text}"
        );
    }
    // The project keeps scripts there, or has nothing in folders yet, or no commit.
    assert_eq!(after_making(&with(("run.py", "")), &repro), "");
    assert_eq!(after_making(&[("guardlint.toml", BAN)], &repro), "");
    let folder = project(&PACKAGE);
    git(folder.path(), &["init", "-q"]);
    make(folder.path(), &repro);
    assert_eq!(at_end(folder.path(), MAIN, &[]), "");
    // Names that a tool looks for, and what git ignores.
    let usual = [
        ("conftest.py", ""),
        ("hatch_build.py", ""),
        ("manage.py", ""),
    ];
    assert_eq!(after_making(&PACKAGE, &usual), "");
    assert_eq!(
        after_making(&with((".gitignore", "repro.py\n")), &repro),
        ""
    );

    // One that it committed, or did not make with this tool, since that may be the person's.
    let folder = repository(&PACKAGE);
    let here = folder.path();
    make(here, &repro);
    commit(here);
    fs::write(here.join("own.py"), "").unwrap();
    let edited = edit(&here.join("own.py"));
    for input in [COMMAND, &edited, &edited.replace("Edit", "Write")] {
        assert_eq!(heard(here, &from_agent(MAIN, input), &[]), NOTHING);
    }
    assert_eq!(at_end(here, MAIN, &[]), "");
}

#[test]
fn a_hook_finds_mentions_whatever_colours_git_uses() {
    for key in ["color.ui", "color.grep"] {
        let folder = repository(&[&PACKAGE[..], &[("run.txt", "repro\n")]].concat());
        let here = folder.path();
        git(here, &["config", key, "always"]);
        make(here, &[("repro.py", ""), ("other.py", "")]);
        let text = at_end(here, MAIN, &[]);
        assert!(text.contains("mentions them: other.py."), "{key}: {text}");
    }
}

#[test]
fn a_common_name_in_a_large_file_does_not_hold_up_the_agent() {
    // git took over a minute to look for both names at once, and takes far less than a second for one after the other.
    let table = "2026-01-01,debug,a line of a log\n".repeat(450_000);
    let folder = repository(&[&PACKAGE[..], &[("log.csv", &table)]].concat());
    let here = folder.path();
    make(here, &[("debug.py", ""), ("repro.py", "")]);
    let start = Instant::now();
    let text = at_end(here, MAIN, &[]);
    assert!(text.contains("mentions them: repro.py."), "{text}");
    let time = start.elapsed();
    assert!(time < Duration::from_secs(30), "{time:?}");
}

#[test]
fn a_hook_says_nothing_about_scripts_when_git_can_not_search() {
    let folder = repository(&PACKAGE);
    let here = folder.path();
    make(here, &[("repro.py", "")]);
    fs::write(here.join(".git/index"), "damaged").unwrap();
    assert_eq!(at_end(here, MAIN, &[]), "");
}

#[test]
fn an_agent_can_stop_when_the_last_check_can_not_run() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let here = folder.path();
    let input = from_agent(MAIN, &edit(&here.join("a.py")));
    assert_eq!(heard(here, &input, &[]).0, 2);
    let end = from_agent(MAIN, r#"{"hook_event_name": "Stop"}"#);
    fs::write(here.join("guardlint.toml"), "select = [").unwrap();
    // This is for the person.
    assert_eq!(heard(here, &end, &[]).0, 1);
    fs::write(here.join(".git/guardlint-hook-told.json"), "[").unwrap();
    assert_eq!(heard(here, &end, &[]), NOTHING);
    // Without a repository, nothing is known.
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let here = folder.path();
    let input = from_agent(MAIN, &edit(&here.join("a.py")));
    assert_eq!(heard(here, &input, &[]).0, 2);
    assert_eq!(heard(here, &end, &[]), NOTHING);
}

#[cfg(unix)]
#[test]
fn a_hook_reminds_an_agent_that_started_through_a_link() {
    let folder = TempDir::new().unwrap();
    let real = folder.path().join("real");
    fs::create_dir(&real).unwrap();
    for (name, text) in [("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")] {
        fs::write(real.join(name), text).unwrap();
    }
    git(&real, &["init", "-q"]);
    let link = folder.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    // It is told with one path after the edit, and with another after the command.
    assert_eq!(heard(&link, &from_agent(MAIN, COMMAND), &[]).0, 2);
    let input = from_agent(MAIN, &edit(&link.join("a.py")));
    assert_eq!(heard(&link, &input, &[]).0, 2);
    let text = at_end(&link, MAIN, &[]);
    assert!(text.contains("\n1 problem in 1 file\n"), "{text}");
    assert_eq!(at_end(&link, MAIN, &[]), "");
}

#[test]
fn a_hook_gives_each_agent_the_whole_advice_once() {
    let folder = repository(&[("guardlint.toml", LONG_BAN), ("a.py", "getattr(1, 'a')\n")]);
    let here = folder.path();
    let input = |agent| from_agent(agent, &edit(&here.join("a.py")));
    let whole = heard(here, &input(MAIN), &[]).1;
    assert!(
        whole.contains("A helper is no fix.\n\nLook at each"),
        "{whole}"
    );
    let (code, short) = heard(here, &input(MAIN), &[]);
    assert_eq!(code, 2);
    assert_eq!(
        short,
        "1 problem in 1 file\n\n\
         How to fix, in short where you were told before. `guardlint check` with the file prints all of it:\n  \
         local/dynamic: Use the attribute.\n\n\
         Fix the cause, or say why the rule does not apply there: `# guardlint: ignore[plugin/rule] the reason`.\n\n\
         a.py:1:1: local/dynamic: `builtins.getattr` is banned\n    | getattr(1, 'a')\n"
    );
    // A subagent has the session of the agent that started it, and has not seen the advice.
    for other in [SUBAGENT, ("s", Some("b")), ("t", None), ("s a", None)] {
        assert_eq!(heard(here, &input(other), &[]).1, whole, "{other:?}");
    }
    // As without a known agent, every time.
    for _ in 0..2 {
        assert_eq!(hook(here, Some(here), &edit(&here.join("a.py"))).1, whole);
    }

    // The advice of another rule is new.
    fs::write(here.join("a.py"), "getattr(1, 'a')\nprint(1)\n").unwrap();
    let both = heard(here, &input(MAIN), &[]).1;
    assert!(
        both.contains("  local/dynamic: Use the attribute.\n"),
        "{both}"
    );
    assert!(
        both.contains("Do not write to a file.\n\nLook at each"),
        "{both}"
    );

    // Later, the agent may not have it any more. A time that is still to come says nothing.
    fs::write(here.join("a.py"), "getattr(1, 'a')\n").unwrap();
    let record = here.join(".git/guardlint-hook-told.json");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for (time, is_whole) in [(now - 1700, false), (now - 1801, true), (now + 100, true)] {
        let text = fs::read_to_string(&record).unwrap();
        let mut all: serde_json::Value = serde_json::from_str(&text).unwrap();
        for agent in all.as_object_mut().unwrap().values_mut() {
            for advice in agent["advice"].as_object_mut().unwrap().values_mut() {
                *advice = time.into();
            }
        }
        fs::write(&record, all.to_string()).unwrap();
        assert_eq!(
            heard(here, &input(MAIN), &[]).1 == whole,
            is_whole,
            "{time}"
        );
    }
}

#[test]
fn a_hook_notices_a_finding_that_comes_back() {
    let folder = repository(&[("guardlint.toml", LONG_BAN), ("a.py", "")]);
    let here = folder.path();
    let input = from_agent(MAIN, &edit(&here.join("a.py")));
    let after = |text: &str| {
        fs::write(here.join("a.py"), text).unwrap();
        heard(here, &input, &[]).1
    };
    let bad = "def f(x):\n    return getattr(x, 'a')\n";
    let moved = "y = 1\n\ndef f(x):\n    return getattr( x, \"a\" )\nprint(1)\n";
    let marked = "`builtins.getattr` is banned (back)\n";
    let advice = "\nWhat is marked `(back)` was gone before. Try another way than last time, or ask the person.\n";
    after(bad);
    // While the file can't be read, nothing is gone, and a second mistake there is not the first one.
    after("x = = 1\n");
    assert!(!after(bad).contains("back"));
    assert!(!after("y = = 1\n").contains("back"));
    assert!(after("x = 1\n").contains("no longer"));
    let text = after(moved);
    assert!(text.contains(marked) && text.contains(advice), "{text}");
    assert_eq!(text.matches("(back)\n").count(), 1, "{text}");
    // Said once, until it is gone again.
    assert!(!after(moved).contains("back"));
    after("x = 1\n");
    assert!(after(bad).contains(marked));
}

#[test]
fn hooks_with_different_options_do_not_speak_for_each_other() {
    let config = r#"
select = []
[[ban]]
id = "print"
names = ["builtins.print"]
message = "Use the log."
"#;
    let files = [
        ("guardlint.toml", BAN),
        ("other.toml", config),
        ("a.py", ""),
    ];
    let folder = repository(&files);
    let here = folder.path();
    let input = from_agent(MAIN, &edit(&here.join("a.py")));
    let own = || heard(here, &input, &[]);
    let other = || heard(here, &input, &["--config", "other.toml"]);
    fs::write(here.join("a.py"), "getattr(1, 'a')\n").unwrap();
    for _ in 0..2 {
        let (code, text) = own();
        assert!(code == 2 && !text.contains("back"), "{text}");
        assert_eq!(other(), NOTHING);
    }
    fs::write(here.join("a.py"), "print(1)\n").unwrap();
    assert_eq!(other().0, 2);
    assert!(own().1.contains("no longer finds"));
    assert_eq!(own(), NOTHING);
    fs::write(here.join("a.py"), "x = 1\n").unwrap();
    assert!(other().1.contains("no longer finds"));
    assert_eq!(own(), NOTHING);
}

#[test]
fn a_finding_that_is_only_left_out_is_not_gone() {
    for options in [&["--since", "HEAD"][..], &[]] {
        let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
        let here = folder.path();
        let input = from_agent(MAIN, &edit(&here.join("a.py")));
        fs::write(here.join("a.py"), "getattr(1, 'a')\n").unwrap();
        assert_eq!(heard(here, &input, options).0, 2);
        if options.is_empty() {
            assert_eq!(run(here, &["baseline", "--allow-more"]).code, 0);
        } else {
            commit(here);
        }
        assert_eq!(heard(here, &input, options), NOTHING);
        fs::write(here.join("a.py"), "x = 1\n").unwrap();
        assert!(heard(here, &input, options).1.contains("no longer finds"));
    }
}

#[test]
fn a_hook_works_when_it_can_not_remember_what_it_said() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let here = folder.path();
    let record = here.join(".git/guardlint-hook-told.json");
    let input = from_agent(MAIN, &edit(&here.join("a.py")));
    let first = heard(here, &input, &[]);
    assert_eq!(first.0, 2);
    for text in ["", "[", "{\"s \": 1}", "\u{0}"] {
        fs::write(&record, text).unwrap();
        assert_eq!(heard(here, &input, &[]), first, "{text}");
    }
    fs::remove_file(&record).unwrap();
    fs::create_dir(&record).unwrap();
    for _ in 0..2 {
        assert_eq!(heard(here, &input, &[]), first);
    }
    // An agent that is not known.
    let input = edit(&here.join("a.py")).replacen('{', "{\"session_id\": 3, ", 1);
    assert_eq!(heard(here, &input, &[]), first);
}

#[test]
fn a_hook_can_leave_out_what_was_there_before() {
    let old = "def f(x):\n    return getattr(x, 'old')\n";
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", old), ("b.py", old)]);
    let file = folder.path().join("a.py");
    let since = |input: &str| {
        let project = Some(folder.path());
        hook_with(folder.path(), project, input, &["--since", "HEAD"])
    };
    fs::write(&file, format!("y = 1\n{old}")).unwrap();
    assert_eq!(since(&edit(&file)), NOTHING);
    // Without the option, nothing is different.
    assert!(
        hook(folder.path(), None, &edit(&file))
            .1
            .starts_with("1 problem in 1 file\n")
    );

    let many = "getattr(1, 'new')\n".repeat(30);
    fs::write(&file, format!("{old}{many}")).unwrap();
    fs::write(folder.path().join("b.py"), format!("{old}x = 1\n")).unwrap();
    for input in [edit(&file), COMMAND.to_string()] {
        fs::write(&file, format!("{old}{many}# {}\n", input.len())).unwrap();
        let (code, err) = since(&input);
        assert_eq!(code, 2, "{err}");
        assert!(!err.contains("'old'") && !err.contains("b.py"), "{err}");
        assert!(
            err.contains("not new since HEAD\nThis leaves out 10"),
            "{err}"
        );
        assert!(
            err.contains("\n  guardlint check --since HEAD a.py\n"),
            "{err}"
        );
    }
}

#[test]
fn a_hook_lists_everything_when_it_can_not_compare() {
    let files = [("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")];
    let (outside, no_commit, with_commit) = (project(&files), project(&files), repository(&files));
    git(no_commit.path(), &["init", "-q"]);
    for (folder, commit) in [
        (&outside, "HEAD"),
        (&no_commit, "HEAD"),
        (&with_commit, "missing"),
        (&with_commit, "--help"),
    ] {
        let input = edit(&folder.path().join("a.py"));
        let since = format!("--since={commit}");
        let (code, err) = hook_with(folder.path(), None, &input, &[&since]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.starts_with("note: older problems are listed too, because --since"),
            "{err}"
        );
        assert!(err.contains("\n1 problem in 1 file\n"), "{err}");
        assert!(!err.contains("guardlint check"), "{err}");
    }
}

#[test]
fn a_hook_does_nothing_about_commands_outside_git() {
    let folder = project(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);
}

#[test]
fn a_hook_leaves_nothing_in_the_project() {
    let folder = repository(&[("guardlint.toml", BAN)]);
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\n").unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND).0, 2);
    let names = fs::read_dir(folder.path()).unwrap();
    let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, [".git", "a.py", "guardlint.toml"]);
}

#[test]
fn a_hook_checks_files_again_when_the_check_could_not_run() {
    let folder = repository(&[("guardlint.toml", "selct = []\n")]);
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\n").unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND).0, 1);
    fs::write(folder.path().join("guardlint.toml"), BAN).unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND).0, 2);
}

#[test]
fn a_second_hook_waits_for_what_the_first_one_remembers() {
    // The rule tells that it runs, and then waits for an answer.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let code = format!(
        "import socket\n    kept = socket.create_connection(('127.0.0.1', {}))\n    \
         print('started')\n    kept.recv(1)\n    yield 1, 'bad'",
        listener.local_addr().unwrap().port()
    );
    let folder = repository(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = ['rules.py']\n",
        ),
        ("rules.py", &PLUGIN.replace("CODE", &code)),
    ]);
    let folder = folder.path();
    fs::write(folder.join("a.py"), "x = 1\n").unwrap();
    let mut first = start_hook(folder, Some(folder), COMMAND, &[]);
    let mut errors = BufReader::new(first.stderr.take().unwrap());
    let mut line = String::new();
    errors.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), "started");

    let record = fs::File::open(folder.join(".git/guardlint-hook.json")).unwrap();
    let locked = record.try_lock();
    assert!(matches!(locked, Err(TryLockError::WouldBlock)));
    let mut second = start_hook(folder, Some(folder), COMMAND, &[]);
    // Time for a hook that does not wait to end. One that waits can't, however slow the machine is.
    sleep(Duration::from_millis(500));
    assert!(second.try_wait().unwrap().is_none());
    listener.accept().unwrap().0.write_all(b"x").unwrap();
    assert_eq!(first.wait().unwrap().code(), Some(2));
    let second = second.wait_with_output().unwrap();
    let err = String::from_utf8(second.stderr).unwrap();
    assert_eq!((second.status.code().unwrap(), err), NOTHING);
}

#[test]
fn a_hook_goes_on_when_what_it_remembers_is_damaged() {
    let folder = repository(&[("guardlint.toml", BAN)]);
    fs::write(folder.path().join(".git/guardlint-hook.json"), "{").unwrap();
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\n").unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND).0, 2);
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);
}

#[test]
fn a_hook_finds_what_a_command_changed_wherever_the_agent_is() {
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("sub/x.py", ""),
        ("other/a.py", ""),
    ]);
    let sub = folder.path().join("sub");
    let elsewhere = project(&[]);
    for (number, (here, project)) in [
        (folder.path(), folder.path()),
        (&sub, folder.path()),
        (&sub, &sub),
        (elsewhere.path(), folder.path()),
        (folder.path(), elsewhere.path()),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("getattr(1, 'a{number}')\n");
        fs::write(folder.path().join("other/a.py"), text).unwrap();
        let (code, err) = hook(here, Some(project), COMMAND);
        assert_eq!(code, 2, "{number}: {err}");
        assert!(err.contains("other/a.py:1:1"), "{number}: {err}");
    }
}

#[test]
fn a_hook_finds_what_a_command_changed_in_a_worktree() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "x = 1\n")]);
    git(folder.path(), &["worktree", "add", "-q", ".trees/one"]);
    let tree = folder.path().join(".trees/one");
    assert_eq!(hook(&tree, Some(folder.path()), COMMAND), NOTHING);
    fs::write(tree.join("a.py"), "getattr(1, 'a')\n").unwrap();
    assert_eq!(hook(&tree, Some(folder.path()), COMMAND).0, 2);
    assert_eq!(hook(&tree, Some(folder.path()), COMMAND), NOTHING);
}

/// What a hook gets after a shell command of an agent that is in the folder `cwd`.
fn command_in(cwd: impl serde::Serialize) -> String {
    serde_json::json!({ "cwd": cwd, "tool_input": { "command": "ls" } }).to_string()
}

/// In a worktree session of Claude's desktop app, only `cwd` names the worktree.
#[test]
fn a_hook_finds_what_a_command_changed_where_its_input_says_the_agent_is() {
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("a.py", "x = 1\n"),
        ("sub/b.py", "x = 1\n"),
    ]);
    let main = folder.path();
    let elsewhere = project(&[]);
    let trees = [main.join(".trees/one"), elsewhere.path().join("two")];
    // Both are folders for temporary files, so one is beside the other.
    let beside = Path::new("..").join(elsewhere.path().file_name().unwrap());
    let from_main = [PathBuf::from("sub/../.trees/one"), beside.join("two")];
    for ((tree, from_main), branch) in trees.iter().zip(from_main).zip(["one", "two"]) {
        let path = tree.to_str().unwrap();
        git(main, &["worktree", "add", "-q", path, "-b", branch]);
        let up = main.join(&from_main);
        let ways = [tree.clone(), tree.join("sub"), from_main, up];
        for (number, cwd) in ways.iter().enumerate() {
            fs::write(tree.join("a.py"), format!("getattr({number}, 'a')\n")).unwrap();
            let (code, err) = hook(main, Some(main), &command_in(cwd));
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("\n1 problem in 1 file\n"), "{err}");
            assert!(err.contains("a.py:1:1: local/dynamic"), "{err}");
            assert_eq!(hook(main, Some(main), &command_in(cwd)), NOTHING);
        }
    }
    // What changed where the session started is still found, and both at once.
    fs::write(main.join("a.py"), "getattr(5, 'a')\n").unwrap();
    fs::write(trees[0].join("a.py"), "getattr(6, 'a')\n").unwrap();
    let (code, err) = hook(main, Some(main), &command_in(&trees[0]));
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.matches("a.py:1:1: local/dynamic").count(), 2, "{err}");
}

#[test]
fn a_hook_says_things_once_and_goes_on_whatever_folder_its_input_names() {
    let folder = repository(&[("guardlint.toml", BAN), ("sub/a.py", "")]);
    let main = folder.path();
    let outside = project(&[]);
    let mut inputs: Vec<String> = [
        main.to_path_buf(),
        main.join("sub"),
        main.join("sub/.."),
        main.join(".git"),
        main.join("deleted"),
        main.join("sub/a.py"),
        outside.path().to_path_buf(),
        "sub".into(),
        "deleted".into(),
        "".into(),
        "a\0b".into(),
    ]
    .iter()
    .map(command_in)
    .collect();
    inputs.extend([command_in(()), command_in(5), command_in([main])]);
    // Half of a character, which is no text.
    inputs.push(r#"{"cwd": "\ud83d", "tool_input": {"command": "ls"}}"#.to_string());
    for (number, input) in inputs.iter().enumerate() {
        fs::write(main.join("sub/a.py"), format!("getattr({number}, 'a')\n")).unwrap();
        let (code, err) = hook(main, Some(main), input);
        assert_eq!(code, 2, "{input}: {err}");
        assert!(err.starts_with("1 problem in 1 file\n"), "{input}: {err}");
        assert_eq!(hook(main, Some(main), input), NOTHING, "{input}");
    }
}

/// The input may name any folder, so that says nothing about whose code may run.
#[test]
fn a_folder_in_the_input_is_not_trusted() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    for project in [&own, &other] {
        // git runs a filter only for a file that it knows, and that changed but is as long.
        fs::write(project.join("a.py"), "getattr(0, 'a')\n").unwrap();
        commit(project);
        fs::write(project.join("a.py"), "getattr(1, 'a')\n").unwrap();
    }
    let ran = super::add_filter(&other);
    for (number, started_in) in [Some(&*own), None].into_iter().enumerate() {
        fs::write(other.join("a.py"), format!("getattr({number}, 'b')\n")).unwrap();
        let (code, err) = hook(&own, started_in, &command_in(&other));
        assert_eq!(code, 2, "{err}");
        assert!(ran.iter().all(|ran| !ran.exists()));
        let theirs = if started_in.is_some() {
            let (ours, theirs) = err.split_once("using the settings in").unwrap();
            assert!(ours.contains("python/no-code"), "{err}");
            assert!(err.contains(LEFT_OUT), "{err}");
            theirs
        } else {
            assert!(err.contains("`CLAUDE_PROJECT_DIR` has to name"), "{err}");
            &err
        };
        assert!(theirs.contains("local/dynamic"), "{err}");
        assert!(!theirs.contains("python/no-code"), "{err}");
    }
}

/// Two answers of the hook about `file`, which now holds `text`: after an edit, and after a command.
fn both_ways(here: &Path, project: &Path, file: &Path, text: &str) -> [(i32, String); 2] {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
    let edited = hook(here, Some(project), &edit(file));
    // A new change, so that the command has something to tell.
    fs::write(file, format!("{text}# again\n")).unwrap();
    [edited, hook(here, Some(project), COMMAND)]
}

#[test]
fn a_hook_uses_the_settings_and_the_record_of_the_worktree() {
    let settings = format!(
        "include = [\"src\"]\n{BAN}[rules.\"local/dynamic\"]\nallow-in = [\"src/allowed\"]\n"
    );
    let folder = repository(&[
        ("guardlint.toml", &settings),
        ("src/a.py", "x = 1\n"),
        ("src/old.py", "getattr(1, 'old')\n"),
        ("src/allowed/b.py", "x = 1\n"),
        ("tests/c.py", "x = 1\n"),
    ]);
    let main = folder.path();
    let recorded = super::run(main, &["baseline", "--allow-more"]);
    assert!(recorded.out.contains("recorded 1"), "{}", recorded.err);
    commit(main);
    git(
        main,
        &[
            "worktree",
            "add",
            "-q",
            ".claude/worktrees/one",
            "-b",
            "one",
        ],
    );
    let tree = main.join(".claude/worktrees/one");
    let bad = "getattr(1, 'a')\n";
    // Claude Code still names the folder that the session started in.
    for here in [&tree, &tree.join("src")] {
        for (code, err) in both_ways(here, main, &tree.join("src/a.py"), bad) {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("\nsrc/a.py:1:1: local/dynamic"), "{err}");
            // There is another `src/a.py` in the folder where the agent started.
            let err = err.replace('\\', "/");
            assert!(
                err.contains(".claude/worktrees/one/guardlint.toml"),
                "{err}"
            );
        }
        fs::write(tree.join("src/a.py"), "x = 1\n").unwrap();
        for (name, text) in [
            ("src/old.py", "getattr(1, 'old')\n"),
            ("src/allowed/b.py", bad),
            ("tests/c.py", bad),
        ] {
            let answers = both_ways(here, main, &tree.join(name), text);
            assert_eq!(answers, [NOTHING, NOTHING], "{name}");
        }
    }
    // The settings may differ there.
    fs::write(
        tree.join("guardlint.toml"),
        BAN.replace("getattr", "setattr"),
    )
    .unwrap();
    for (code, err) in both_ways(&tree, main, &tree.join("src/a.py"), "setattr(1, 'a', 2)\n") {
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("src/a.py:1:1: local/dynamic"), "{err}");
    }
}

#[test]
fn a_worktree_without_settings_uses_those_around_it() {
    let folder = repository(&[(".gitignore", "guardlint.toml\n"), ("a.py", "x = 1\n")]);
    let main = folder.path();
    fs::write(main.join("guardlint.toml"), BAN).unwrap();
    git(main, &["worktree", "add", "-q", ".trees/one", "-b", "one"]);
    let tree = main.join(".trees/one");
    for (code, err) in both_ways(&tree, main, &tree.join("a.py"), "getattr(1, 'a')\n") {
        assert_eq!(code, 2, "{err}");
        assert!(err.contains(".trees/one/a.py:1:1"), "{err}");
    }
}

#[test]
fn a_hook_runs_the_python_rules_of_a_worktree_of_its_project() {
    let settings =
        format!("[python-plugins]\npaths = ['lint']\n{BAN}").replace("select = []\n", "");
    let folder = repository(&[
        ("app/guardlint.toml", &settings),
        ("app/lint/rules.py", PYTHON_RULE),
        ("app/a.py", ""),
        ("other/guardlint.toml", &settings),
        ("other/lint/rules.py", PYTHON_RULE),
        ("other/a.py", ""),
    ]);
    let elsewhere = project(&[]);
    let trees = [
        folder.path().join(".trees/one"),
        elsewhere.path().join("two"),
    ];
    for (tree, branch) in trees.iter().zip(["one", "two"]) {
        let path = tree.to_str().unwrap();
        git(
            folder.path(),
            &["worktree", "add", "-q", path, "-b", branch],
        );
        for (here, own) in [(tree, folder.path()), (&folder.path().to_path_buf(), tree)] {
            let app = own.join("app");
            fs::write(here.join("app/a.py"), "x = 1\n").unwrap();
            let (code, err) = hook(here, Some(&app), &edit(&here.join("app/a.py")));
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("python/no-code"), "{err}");
            // Another project in the same repository is still another project.
            fs::write(here.join("other/a.py"), "getattr(1, 'a')\n").unwrap();
            let (code, err) = hook(here, Some(&app), &edit(&here.join("other/a.py")));
            assert_eq!(code, 2, "{err}");
            assert!(!err.contains("python/no-code"), "{err}");
            assert!(err.contains(LEFT_OUT), "{err}");
            fs::write(here.join("app/a.py"), "").unwrap();
        }
    }
}

/// Two answers of the hook with `--config`, as in [`both_ways`].
fn both_ways_with(config: &str, project: &Path, file: &Path, text: &str) -> [(i32, String); 2] {
    let options = ["--config", config];
    fs::write(file, text).unwrap();
    let edited = hook_with(project, Some(project), &edit(file), &options);
    fs::write(file, format!("{text}# again\n")).unwrap();
    let here = file.parent().unwrap();
    [edited, hook_with(here, Some(project), COMMAND, &options)]
}

/// Settings in Python and a ban on `name`, for a file in `tools`.
fn chosen_settings(name: &str) -> String {
    let settings = format!("[python-plugins]\npaths = ['lint']\n{BAN}");
    settings
        .replace("select = []\n", "")
        .replace("getattr", name)
}

#[test]
fn a_hook_uses_the_settings_that_the_user_chose() {
    let chosen = format!(
        "include = [\"../src\", \"../.ci\"]\n{}",
        chosen_settings("setattr")
    );
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("tools/ci.toml", &chosen),
        ("tools/lint/rules.py", PYTHON_RULE),
        ("src/guardlint.toml", BAN),
        ("src/a.py", ""),
        ("other/b.py", ""),
    ]);
    let main = folder.path();
    fs::create_dir(main.join(".ci")).unwrap();
    let bad = "setattr(1, 'a', 2)\n";
    for name in ["src/a.py", ".ci/new.py"] {
        // The path is relative to the project, wherever the agent is.
        for (code, err) in both_ways_with("tools/ci.toml", main, &main.join(name), bad) {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("local/dynamic"), "{err}");
            assert!(err.contains("python/no-code"), "{err}");
            let err = err.replace('\\', "/");
            assert!(err.contains("tools/ci.toml. Paths are relative"), "{err}");
        }
    }
    let answers = both_ways_with("tools/ci.toml", main, &main.join("other/b.py"), bad);
    assert_eq!(answers, [NOTHING, NOTHING]);
    // Also from a folder inside the project, but not from one that is a project of its own.
    for (started_in, is_own) in [("other", true), ("src", false)] {
        let (code, err) = hook_with(
            main,
            Some(&main.join(started_in)),
            &edit(&main.join("src/a.py")),
            &["--config", "../tools/ci.toml"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("local/dynamic"), "{err}");
        assert_eq!(err.contains("python/no-code"), is_own, "{err}");
        assert_eq!(err.contains(LEFT_OUT), !is_own, "{err}");
    }
}

#[test]
fn chosen_settings_that_include_what_does_not_exist_are_a_problem() {
    let settings = |up: &str, exclude: &str| {
        format!("include = [\"{up}src\", \"{up}scr\"]\nexclude = [\"{exclude}\"]\n{BAN}")
    };
    // The settings that would be found have no such mistake.
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("ci.toml", &settings("", "left/out")),
        ("tools/ci.toml", &settings("../", "**/left/out")),
        ("src/a.py", ""),
        ("tests/b.py", ""),
        ("left/out/c.py", ""),
    ]);
    let main = folder.path();
    let bad = "getattr(1, 'a')\n";
    for config in ["ci.toml", "tools/ci.toml"] {
        for (name, expected) in [("src/a.py", 2), ("tests/b.py", 1), ("left/out/c.py", 0)] {
            for (code, err) in both_ways_with(config, main, &main.join(name), bad) {
                assert_eq!(code, expected, "{config} {name}: {err}");
                assert_eq!(err.contains("`include` names"), code == 1, "{err}");
            }
            // Clean again, for the next one.
            fs::write(main.join(name), "").unwrap();
        }
    }
}

#[test]
fn a_hook_tells_the_person_when_the_chosen_settings_cannot_be_read() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "")]);
    let file = folder.path().join("a.py");
    for (code, err) in both_ways_with("no.toml", folder.path(), &file, "getattr(1, 'a')\n") {
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("no.toml"), "{err}");
    }
    let options = ["--config", "no.toml"];
    assert_eq!(hook_with(folder.path(), None, "{}", &options), NOTHING);
}

#[test]
fn a_mistake_in_the_options_of_the_hook_is_for_the_person() {
    let folder = project(&[]);
    for options in [&["--confg", "x.toml"][..], &["--config"], &["a.py"]] {
        let (code, err) = hook_with(folder.path(), None, "{}", options);
        assert_eq!(code, 1, "{err}");
        assert!(err.starts_with("error: "), "{err}");
    }
    let outcome = super::run(folder.path(), &["hook", "--help"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    // Other commands are as they were.
    assert_eq!(super::run(folder.path(), &["check", "--confg"]).code, 2);
}

#[test]
fn chosen_settings_are_not_for_other_projects() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    fs::create_dir(own.join("inner")).unwrap();
    fs::write(own.join("inner/guardlint.toml"), BAN).unwrap();
    git(&own.join("inner"), &["init", "-q"]);
    git(&own, &["init", "-q"]);
    git(&other, &["init", "-q"]);
    fs::write(own.join("ci.toml"), chosen_settings("setattr")).unwrap();
    for file in [own.join("inner/a.py"), other.join("sub/a.py")] {
        for (code, err) in both_ways_with("ci.toml", &own, &file, "getattr(1, 'a')\n") {
            assert_eq!(code, 2, "{err}");
            let theirs = err.split_once("using the settings in").unwrap().1;
            assert!(theirs.contains("local/dynamic"), "{err}");
            assert!(!theirs.contains("python/no-code"), "{err}");
        }
    }
}

#[test]
fn choosing_the_settings_of_another_project_does_not_run_its_python() {
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    let inner = own.join("inner");
    fs::create_dir_all(inner.join("lint")).unwrap();
    for name in ["guardlint.toml", "lint/rules.py"] {
        fs::copy(other.join(name), inner.join(name)).unwrap();
    }
    git(&inner, &["init", "-q"]);
    git(&own, &["init", "-q"]);
    let file = own.join("sub/a.py");
    for config in ["../other/guardlint.toml", "inner/guardlint.toml"] {
        for (code, err) in both_ways_with(config, &own, &file, "getattr(1, 'a')\n") {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("local/dynamic"), "{err}");
            assert!(!err.contains("python/no-code"), "{err}");
            assert!(err.contains(LEFT_OUT), "{err}");
        }
    }
    // Nor does it when nobody says where the agent was started.
    let options = ["--config", "guardlint.toml"];
    let (_, err) = hook_with(&own, None, &edit(&file), &options);
    assert!(err.contains("local/dynamic"), "{err}");
    assert!(!err.contains("python/no-code"), "{err}");
}

#[cfg(unix)]
#[test]
fn settings_that_are_links_belong_to_the_folder_of_their_file() {
    use std::os::unix::fs::symlink;
    let folder = two_projects_with_python_rules();
    let (own, other) = (folder.path().join("own"), folder.path().join("other"));
    let lint = other.join("lint");
    let absolute = chosen_settings("getattr").replace("'lint'", &format!("'{}'", lint.display()));
    fs::write(other.join("guardlint.toml"), absolute).unwrap();
    fs::create_dir(own.join("config")).unwrap();
    fs::write(own.join("config/own.toml"), chosen_settings("getattr")).unwrap();
    git(&own, &["init", "-q"]);
    symlink(other.join("sub"), own.join("lsub")).unwrap();
    symlink(other.join("guardlint.toml"), own.join("theirs.toml")).unwrap();
    symlink("config/own.toml", own.join("ours.toml")).unwrap();
    commit(&own);
    let tree = folder.path().join("tree");
    git(&own, &["worktree", "add", "-q", tree.to_str().unwrap()]);
    let bad = "getattr(1, 'a')\n";
    let expect = |answers: [(i32, String); 2], runs: bool| {
        for (code, err) in answers {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("local/dynamic"), "{err}");
            assert_eq!(err.contains("python/no-code"), runs, "{err}");
            assert_eq!(err.contains(LEFT_OUT), !runs, "{err}");
        }
    };
    for (config, runs) in [
        ("ours.toml", true),
        ("theirs.toml", false),
        ("lsub/../guardlint.toml", false),
    ] {
        for place in [&own, &tree] {
            let answers = both_ways_with(config, &own, &place.join("sub/a.py"), bad);
            expect(answers, runs);
        }
    }
    // Not the file that the project uses without a choice.
    fs::remove_file(own.join("guardlint.toml")).unwrap();
    symlink("theirs.toml", own.join("guardlint.toml")).unwrap();
    for config in ["guardlint.toml", "theirs.toml"] {
        for place in [&own, &tree] {
            let answers = both_ways_with(config, &own, &place.join("sub/a.py"), bad);
            // In the worktree, `guardlint.toml` is still a file of its own.
            expect(answers, true);
        }
    }
}

#[cfg(unix)]
#[test]
fn settings_that_are_found_may_be_links_to_anywhere() {
    use std::os::unix::fs::symlink;
    let settings = chosen_settings("getattr");
    let folder = repository(&[
        ("shared.toml", &settings),
        ("pkg/lint/rules.py", PYTHON_RULE),
        ("pkg/a.py", ""),
    ]);
    let main = folder.path();
    let elsewhere = project(&[("shared.toml", &settings)]);
    symlink("../shared.toml", main.join("pkg/guardlint.toml")).unwrap();
    commit(main);
    let trees = [main.join(".trees/one"), elsewhere.path().join("two")];
    for (tree, branch) in trees.iter().zip(["one", "two"]) {
        let path = tree.to_str().unwrap();
        git(main, &["worktree", "add", "-q", path, "-b", branch]);
    }
    let pkg = main.join("pkg");
    let check = |place: &Path| {
        let file = place.join("pkg/a.py");
        for (code, err) in both_ways(place, &pkg, &file, "getattr(1, 'a')\n") {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("python/no-code"), "{err}");
        }
    };
    check(main);
    for tree in &trees {
        check(tree);
        // Another branch may use another file.
        fs::remove_file(tree.join("pkg/guardlint.toml")).unwrap();
        let shared = elsewhere.path().join("shared.toml");
        symlink(shared, tree.join("pkg/guardlint.toml")).unwrap();
        check(tree);
    }
}

#[cfg(unix)]
#[test]
fn chosen_settings_have_their_record_when_the_agent_started_through_a_link() {
    let settings = format!("include = [\"../src\"]\n{BAN}");
    let folder = repository(&[
        ("p/tools/ci.toml", &settings),
        ("p/src/a.py", "getattr(1, 'a')\n"),
        ("links/readme.txt", ""),
    ]);
    let src = folder.path().join("p/src");
    let link = folder.path().join("links/src");
    std::os::unix::fs::symlink(&src, &link).unwrap();
    let options = ["--config", "../tools/ci.toml"];
    let recorded = super::run(
        &src,
        &[&["baseline", "--allow-more"][..], &options].concat(),
    );
    assert!(recorded.out.contains("recorded 1"), "{}", recorded.err);
    for file in [&src, &link] {
        let input = edit(&file.join("a.py"));
        assert_eq!(hook_with(&src, Some(&link), &input, &options), NOTHING);
    }
    fs::write(src.join("a.py"), "getattr(1, 'a')\ngetattr(1, 'b')\n").unwrap();
    let (code, err) = hook_with(&src, Some(&link), COMMAND, &options);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("1 problem in 1 file"), "{err}");
}

#[test]
fn a_repository_inside_the_project_is_known_by_its_history() {
    let folder = two_projects_with_python_rules();
    let (own, inner) = (folder.path().join("own"), folder.path().join("own/inner"));
    fs::rename(folder.path().join("other"), &inner).unwrap();
    let file = own.join("sub/a.py");
    let check = || {
        for (code, err) in both_ways_with("inner/guardlint.toml", &own, &file, "getattr(1, 'a')\n")
        {
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("local/dynamic"), "{err}");
            assert!(!err.contains("python/no-code"), "{err}");
            assert!(err.contains(LEFT_OUT), "{err}");
        }
    };
    git(&own, &["init", "-q"]);
    git(&inner, &["init", "-q"]);
    for setting in [["core.worktree", "../.."], ["core.bare", "true"]] {
        git(&inner, &["config", setting[0], setting[1]]);
        check();
        git(&inner, &["config", "--unset", setting[0]]);
    }
    // Also when the project itself is in no repository.
    fs::remove_dir_all(own.join(".git")).unwrap();
    git(&inner, &["config", "core.bare", "true"]);
    let options = ["--config", "inner/guardlint.toml"];
    let (_, err) = hook_with(&own, Some(&own), &edit(&file), &options);
    assert!(err.contains("local/dynamic"), "{err}");
    assert!(!err.contains("python/no-code"), "{err}");
    // A bare one has its files where others have `.git`.
    for name in ["HEAD", "objects", "refs", "config"] {
        fs::rename(inner.join(".git").join(name), inner.join(name)).unwrap();
    }
    fs::remove_dir_all(inner.join(".git")).unwrap();
    let (_, err) = hook_with(&own, Some(&own), &edit(&file), &options);
    assert!(err.contains("local/dynamic"), "{err}");
    assert!(!err.contains("python/no-code"), "{err}");
}

#[test]
fn chosen_settings_work_when_the_default_ones_have_a_mistake() {
    let bad = "getattr(1, 'a')\n";
    let chosen = chosen_settings("getattr");
    for (default, pyproject, config) in [
        (chosen.as_str(), "[tool.guardlint]\n", "guardlint.toml"),
        ("selct = []\n", "", "tools/../ci.toml"),
        ("not TOML", "", "ci.toml"),
    ] {
        let folder = repository(&[
            ("guardlint.toml", default),
            ("pyproject.toml", pyproject),
            ("ci.toml", &chosen),
            ("lint/rules.py", PYTHON_RULE),
            ("tools/b.py", ""),
            ("src/a.py", ""),
        ]);
        let main = folder.path();
        let from_tools = format!("../{config}");
        for (started_in, config) in [
            (main.to_path_buf(), config),
            (main.join("tools"), from_tools.as_str()),
        ] {
            for (code, err) in both_ways_with(config, &started_in, &main.join("src/a.py"), bad) {
                assert_eq!(code, 2, "{err}");
                assert!(err.contains("local/dynamic"), "{err}");
                assert!(err.contains("python/no-code"), "{err}");
            }
        }
    }
}

#[test]
fn a_worktree_has_its_own_copy_of_the_chosen_settings() {
    let folder = repository(&[
        ("guardlint.toml", BAN),
        ("tools/ci.toml", &chosen_settings("setattr")),
        ("tools/lint/rules.py", PYTHON_RULE),
        ("src/a.py", ""),
    ]);
    let main = folder.path();
    let elsewhere = project(&[]);
    let trees = [main.join(".trees/one"), elsewhere.path().join("two")];
    for (tree, branch) in trees.iter().zip(["one", "two"]) {
        let path = tree.to_str().unwrap();
        git(main, &["worktree", "add", "-q", path, "-b", branch]);
        fs::write(tree.join("tools/ci.toml"), chosen_settings("delattr")).unwrap();
        for (own, other, bad) in [
            (main, tree.as_path(), "delattr(1, 'a')\n"),
            (tree.as_path(), main, "setattr(1, 'a', 2)\n"),
        ] {
            for own in [own, &own.join("src")] {
                let config = if own.ends_with("src") {
                    "../tools/ci.toml"
                } else {
                    "tools/ci.toml"
                };
                for (code, err) in both_ways_with(config, own, &other.join("src/a.py"), bad) {
                    assert_eq!(code, 2, "{err}");
                    assert!(err.contains("local/dynamic"), "{err}");
                    assert!(err.contains("python/no-code"), "{err}");
                    assert!(err.contains("using the settings in"), "{err}");
                }
                fs::write(other.join("src/a.py"), "").unwrap();
            }
        }
        // As `guardlint check --config` there would.
        fs::remove_file(tree.join("tools/ci.toml")).unwrap();
        let answers = both_ways_with("tools/ci.toml", main, &tree.join("src/a.py"), "x = 1\n");
        for (code, err) in answers {
            assert_eq!(code, 1, "{err}");
            assert!(err.contains("ci.toml"), "{err}");
        }
    }
}

#[test]
fn a_clone_inside_the_project_does_not_get_its_python_rules_run() {
    let settings =
        format!("[python-plugins]\npaths = ['lint']\n{BAN}").replace("select = []\n", "");
    let files = [
        ("guardlint.toml", settings.as_str()),
        ("lint/rules.py", PYTHON_RULE),
        ("a.py", ""),
    ];
    let folder = repository(&files);
    let clone = folder.path().join(".claude/worktrees/clone");
    // Git still lists a worktree that was here before.
    git(
        folder.path(),
        &["worktree", "add", "-q", ".claude/worktrees/clone"],
    );
    fs::remove_dir_all(&clone).unwrap();
    for (name, text) in files {
        fs::create_dir_all(clone.join(name).parent().unwrap()).unwrap();
        fs::write(clone.join(name), text).unwrap();
    }
    commit(&clone);
    for (code, err) in both_ways(
        &clone,
        folder.path(),
        &clone.join("a.py"),
        "getattr(1, 'a')\n",
    ) {
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("\na.py:1:1: local/dynamic"), "{err}");
        assert!(!err.contains("python/no-code"), "{err}");
        assert!(err.contains(LEFT_OUT), "{err}");
    }
}

#[test]
fn a_hook_leaves_out_what_a_run_on_the_project_does() {
    let bad = "getattr(1, 'a')\n";
    let folder = repository(&[
        ("guardlint.toml", BAN),
        (".gitignore", "scratch\nkept.py\n"),
        (".github/tracked.py", "x = 1\n"),
        ("a.py", ""),
    ]);
    fs::write(folder.path().join("kept.py"), "x = 1\n").unwrap();
    git(folder.path(), &["add", "-f", "kept.py"]);
    let left_out = [
        "scratch/x.py",
        "scratch/[z].py",
        "src/scratch/y.py",
        ".tool/x.py",
        "src/.z.py",
    ];
    for name in left_out {
        let answers = both_ways(folder.path(), folder.path(), &folder.path().join(name), bad);
        assert_eq!(answers, [NOTHING, NOTHING], "{name}");
    }
    for name in [".github/tracked.py", "kept.py", "[new].py"] {
        for (code, err) in both_ways(folder.path(), folder.path(), &folder.path().join(name), bad) {
            assert_eq!(code, 2, "{name}: {err}");
            assert!(err.contains(&format!("{name}:1:1")), "{err}");
        }
    }
    let whole = super::run(folder.path(), &["check"]);
    assert!(whole.out.contains("3 problems in 4 files"), "{}", whole.out);

    // Once git tracks a hidden file, it is part of the project, although it did not change.
    git(folder.path(), &["add", ".tool/x.py"]);
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains(".tool/x.py:1:1"), "{err}");
}

/// Files of a project in `app`, whose rule in Python would run if the hook took it for its own.
fn app_with_python_rule() -> [(&'static str, String); 3] {
    let settings =
        format!("[python-plugins]\npaths = ['lint']\n{BAN}").replace("select = []\n", "");
    [
        ("app/guardlint.toml", settings),
        ("app/lint/rules.py", PYTHON_RULE.to_string()),
        ("app/a.py", "getattr(1, 'a')\n".to_string()),
    ]
}

#[test]
fn what_replaced_a_worktree_or_a_part_of_it_is_another_project() {
    let files = app_with_python_rule();
    let files = files.each_ref().map(|(name, text)| (*name, text.as_str()));
    let folder = repository(&files);
    let app = folder.path().join("app");
    let write = |tree: &Path| {
        for (name, text) in files {
            fs::create_dir_all(tree.join(name).parent().unwrap()).unwrap();
            fs::write(tree.join(name), text).unwrap();
        }
    };
    let add = |tree: &str| git(folder.path(), &["worktree", "add", "-q", tree]);

    // Files without a repository of their own, where git still lists a worktree.
    add(".trees/gone");
    let gone = folder.path().join(".trees/gone");
    fs::remove_dir_all(&gone).unwrap();
    write(&gone);
    // A repository in a worktree that is there, at the place of the project.
    add(".trees/one");
    let one = folder.path().join(".trees/one");
    fs::remove_dir_all(one.join("app")).unwrap();
    write(&one);
    commit(&one.join("app"));
    for tree in [gone, one] {
        let (code, err) = hook(&app, Some(&app), &edit(&tree.join("app/a.py")));
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("local/dynamic"), "{err}");
        assert!(!err.contains("python/no-code"), "{err}");
        assert!(err.contains(LEFT_OUT), "{err}");
    }
}

#[test]
fn a_hook_knows_a_worktree_when_the_agent_started_below_the_settings() {
    let settings = format!("include = [\"src\"]\n{BAN}");
    let folder = repository(&[("guardlint.toml", &settings), ("src/a.py", "x = 1\n")]);
    git(
        folder.path(),
        &["worktree", "add", "-q", ".claude/worktrees/one"],
    );
    let tree = folder.path().join(".claude/worktrees/one");
    let started_in = folder.path().join("src");
    for (code, err) in both_ways(
        &tree,
        &started_in,
        &tree.join("src/a.py"),
        "getattr(1, 'a')\n",
    ) {
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("\nsrc/a.py:1:1"), "{err}");
    }
}

#[test]
fn a_hook_checks_hidden_and_ignored_files_that_the_settings_include() {
    let settings = format!("include = [\"src\", \".github/scripts\", \"gen\"]\n{BAN}");
    let bad = "getattr(1, 'a')\n";
    let folder = repository(&[
        ("guardlint.toml", &settings),
        (".gitignore", "gen\nscratch\n"),
    ]);
    let names = [
        ".github/scripts/n.py",
        "gen/a.py",
        "src/scratch/a.py",
        "src/.x/a.py",
    ];
    for name in names {
        let file = folder.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, bad).unwrap();
    }
    // A folder is still ignored when one file in it is not.
    fs::write(folder.path().join("gen/.gitkeep"), "").unwrap();
    git(folder.path(), &["add", "-f", "gen/.gitkeep"]);
    let checked = super::run(folder.path(), &["check"]);
    for name in names {
        let file = folder.path().join(name);
        let is_checked = checked.out.contains(&format!("{name}:1:1"));
        assert_eq!(is_checked, !name.starts_with("src"), "{}", checked.out);
        let (code, err) = hook(folder.path(), None, &edit(&file));
        assert_eq!(code == 2, is_checked, "{name}: {err}");
    }
}

#[test]
fn a_project_that_the_repository_around_it_ignores_is_checked() {
    let folder = repository(&[(".gitignore", "sandbox/\n")]);
    let sandbox = folder.path().join("sandbox");
    fs::create_dir(&sandbox).unwrap();
    fs::write(sandbox.join("guardlint.toml"), BAN).unwrap();
    fs::write(sandbox.join("a.py"), "getattr(1, 'a')\n").unwrap();
    let (code, err) = hook(&sandbox, Some(&sandbox), &edit(&sandbox.join("a.py")));
    assert_eq!(code, 2, "{err}");
}

#[test]
fn a_hook_checks_an_edit_that_git_can_say_nothing_about() {
    let bad = "getattr(1, 'a')\n";
    let folder = repository(&[("guardlint.toml", BAN), (".github/a.py", bad)]);
    // The index is where git has the names of the files.
    fs::write(folder.path().join(".git/index"), "broken").unwrap();
    let (code, err) = hook(
        folder.path(),
        None,
        &edit(&folder.path().join(".github/a.py")),
    );
    assert_eq!(code, 2, "{err}");
    fs::write(folder.path().join(".git/HEAD"), "broken").unwrap();
    let (code, err) = hook(
        folder.path(),
        None,
        &edit(&folder.path().join(".github/a.py")),
    );
    assert_eq!(code, 2, "{err}");
}

#[test]
fn a_file_whose_name_git_has_in_other_letters_is_checked() {
    let folder = repository(&[("guardlint.toml", BAN), ("src/a.py", "x = 1\n")]);
    // As on Windows and most Macs.
    git(folder.path(), &["config", "core.ignorecase", "true"]);
    let src = folder.path().join("src");
    fs::rename(src.join("a.py"), src.join("A.py")).unwrap();
    fs::write(src.join("A.py"), "getattr(1, 'a')\n").unwrap();
    let (code, err) = hook(folder.path(), None, &edit(&src.join("A.py")));
    assert_eq!(code, 2, "{err}");
}

#[test]
fn a_hook_leaves_hidden_files_out_outside_git() {
    let bad = "getattr(1, 'a')\n";
    let folder = project(&[
        ("guardlint.toml", BAN),
        (".tool/x.py", bad),
        (".own/guardlint.toml", BAN),
        (".own/y.py", bad),
    ]);
    let input = edit(&folder.path().join(".tool/x.py"));
    assert_eq!(hook(folder.path(), None, &input), NOTHING);
    // Not hidden for the project that it is in.
    let own = folder.path().join(".own");
    assert_eq!(hook(&own, Some(&own), &edit(&own.join("y.py"))).0, 2);
}

#[test]
fn a_command_may_change_files_with_different_settings() {
    let folder = repository(&[
        ("one/guardlint.toml", BAN),
        (
            "two/guardlint.toml",
            &BAN.replace("getattr", "setattr").replace("dynamic", "set"),
        ),
    ]);
    fs::write(folder.path().join("one/a.py"), "getattr(1, 'a')\n").unwrap();
    fs::write(folder.path().join("two/a.py"), "setattr(1, 'a', 1)\n").unwrap();
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("local/dynamic: "), "{err}");
    assert!(err.contains("local/set: "), "{err}");
    assert!(err.starts_with("2 problems in 2 projects"), "{err}");
    // Both files are called `a.py`, so each needs its project next to it.
    let err = err.replace('\\', "/");
    let parts = [
        "one/guardlint.toml",
        "local/dynamic: ",
        "two/guardlint.toml",
        "local/set: ",
    ];
    let places: Vec<_> = parts.iter().map(|part| err.find(part).unwrap()).collect();
    assert!(places.is_sorted(), "{err}");

    // Its own project needs no name, so that must not come after another one's.
    fs::write(folder.path().join("one/a.py"), "getattr(1, 'b')\n").unwrap();
    fs::write(folder.path().join("two/a.py"), "setattr(1, 'b', 1)\n").unwrap();
    let (_, err) = hook(&folder.path().join("two"), None, COMMAND);
    let err = err.replace('\\', "/");
    let parts = ["local/set: ", "one/guardlint.toml", "local/dynamic: "];
    let places: Vec<_> = parts.iter().map(|part| err.find(part).unwrap()).collect();
    assert!(places.is_sorted(), "{err}");
}

#[test]
fn a_problem_in_one_repository_does_not_hide_what_is_in_the_other() {
    let folder = repository(&[("guardlint.toml", BAN)]);
    let broken = repository(&[("guardlint.toml", "\"se\\u001blct\" = []\n")]);
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\n").unwrap();
    fs::write(broken.path().join("a.py"), "x = 1\n").unwrap();
    let (code, err) = hook(broken.path(), Some(folder.path()), COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("a.py:1:1: local/dynamic"), "{err}");
    assert!(
        err.contains("had a problem with the changed files"),
        "{err}"
    );
    assert!(err.contains("se\\u{1b}lct"), "{err}");
    assert!(!err.contains('\u{1b}'), "{err}");
}

#[test]
fn a_problem_in_one_project_does_not_hide_what_is_in_the_other() {
    let folder = repository(&[
        ("one/guardlint.toml", BAN),
        ("bad/guardlint.toml", "selct = []\n"),
    ]);
    let at = |name: &str| folder.path().join(name);
    fs::write(at("one/a.py"), "getattr(1, 'a')\n").unwrap();
    fs::write(at("bad/b.py"), "getattr(1, 'b')\n").unwrap();
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("a.py:1:1"), "{err}");
    assert!(
        err.starts_with("warning: guardlint had a problem with the changed files"),
        "{err}"
    );
    // The other one was not checked yet, and the first one is not said again.
    assert_eq!(hook(folder.path(), None, COMMAND).0, 1);
    fs::write(at("bad/guardlint.toml"), BAN).unwrap();
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("b.py:1:1"), "{err}");
    assert!(!err.contains("a.py"), "{err}");
}

#[test]
fn a_hook_starts_no_filter_of_a_project_that_is_not_trusted() {
    let own = repository(&[("guardlint.toml", BAN)]);
    let other = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(0, 'a')\n")]);
    let file = other.path().join("a.py");
    fs::write(&file, "getattr(1, 'a')\n").unwrap();
    let ran = super::add_filter(other.path());
    for (number, (project, options)) in [
        (own.path(), &[][..]),
        (other.path(), &["--no-python-plugins"]),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(&file, format!("getattr({}, 'a')\n", number + 2)).unwrap();
        let (code, err) = hook_with(other.path(), Some(project), COMMAND, options);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("a.py:1:1"), "{err}");
        assert!(ran.iter().all(|ran| !ran.exists()));
    }
    // The agent's own project keeps its filters.
    fs::write(&file, "getattr(9, 'a')\n").unwrap();
    let (code, err) = hook_with(other.path(), Some(other.path()), COMMAND, &[]);
    assert_eq!(code, 2, "{err}");
    assert!(ran.iter().all(|ran| ran.exists()));
}

#[test]
fn a_hook_can_start_in_a_folder_that_git_has_no_files_in() {
    let folder = repository(&[("guardlint.toml", BAN)]);
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\n").unwrap();
    let inside = folder.path().join(".git");
    assert_eq!(hook(&inside, Some(&inside), COMMAND), NOTHING);
    assert_eq!(hook(&inside, Some(folder.path()), COMMAND).0, 2);
}

#[test]
fn a_hook_does_not_count_a_file_that_it_skipped_as_checked() {
    let folder = repository(&[("one/guardlint.toml", BAN)]);
    let two = folder.path().join("two");
    fs::create_dir(&two).unwrap();
    fs::write(two.join("a.py"), "getattr(1, 'a')\n").unwrap();
    let one = folder.path().join("one");
    assert_eq!(hook(&one, Some(&one), COMMAND), NOTHING);
    let input = edit(&two.join("a.py"));
    assert_eq!(hook(&one, Some(&one), &input), NOTHING);
    fs::write(folder.path().join("guardlint.toml"), BAN).unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND).0, 2);
}

#[test]
fn a_hook_says_nothing_about_files_that_are_not_included() {
    let settings = format!("include = [\"src\"]\n{BAN}");
    let folder = repository(&[("guardlint.toml", &settings), ("src/x.py", "")]);
    let file = folder.path().join("a.py");
    fs::write(&file, "getattr(1, 'a')\n").unwrap();
    assert_eq!(hook(folder.path(), None, &edit(&file)), NOTHING);
    fs::write(&file, "getattr(1, 'b')\n").unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);
}

#[test]
fn a_hook_tells_the_person_when_include_leads_nowhere() {
    let bad = "getattr(1, 'a')\n";
    for (include, name) in [
        ("src/**", "src/a.py"),
        ("scr", "src/a.py"),
        (".github/script", ".github/scripts/a.py"),
    ] {
        let settings = format!("include = [\"{include}\"]\n{BAN}");
        let folder = repository(&[("guardlint.toml", &settings)]);
        let file = folder.path().join(name);
        for (code, err) in both_ways(folder.path(), folder.path(), &file, bad) {
            assert_eq!(code, 1, "{include}: {err}");
            assert!(err.contains("`include` names"), "{err}");
        }
        // The file was not checked yet, so it is once the settings are right.
        let right = settings.replace(include, name.rsplit_once('/').unwrap().0);
        fs::write(folder.path().join("guardlint.toml"), right).unwrap();
        let (code, err) = hook(folder.path(), None, COMMAND);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains(&format!("{name}:1:1")), "{err}");
    }
}

#[test]
fn an_include_that_leads_nowhere_does_not_matter_for_what_is_left_out_anyway() {
    let settings = format!("include = [\"src\", \"generated\"]\nexclude = [\"tests\"]\n{BAN}");
    let bad = "getattr(1, 'a')\n";
    let folder = repository(&[
        ("guardlint.toml", &settings),
        (".gitignore", "scratch\nsandbox\n"),
        ("src/a.py", ""),
    ]);
    let at = |name: &str| folder.path().join(name);
    for name in ["tests/t.py", "scratch/x.py"] {
        let answers = both_ways(folder.path(), folder.path(), &at(name), bad);
        assert_eq!(answers, [NOTHING, NOTHING], "{name}");
    }
    // Here, git ignores the project itself, and a run on it checks the file.
    fs::create_dir(at("sandbox")).unwrap();
    fs::write(at("sandbox/guardlint.toml"), &settings).unwrap();
    fs::write(at("sandbox/a.py"), bad).unwrap();
    let (code, err) = hook(&at("sandbox"), None, &edit(&at("sandbox/a.py")));
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("`include` names"), "{err}");
}

#[test]
fn an_include_that_leads_nowhere_does_not_hide_what_is_in_the_others() {
    let settings = format!("include = [\"src\", \"tset\"]\n{BAN}");
    let bad = "getattr(1, 'a')\n";
    let folder = repository(&[("guardlint.toml", &settings), ("src/a.py", "")]);
    let at = |name: &str| folder.path().join(name);
    // This file is checked whatever the other folder is called.
    for (code, err) in both_ways(folder.path(), folder.path(), &at("src/a.py"), bad) {
        assert_eq!(code, 2, "{err}");
        assert!(!err.contains("`include` names"), "{err}");
    }
    fs::write(at("src/a.py"), "getattr(1, 'b')\n").unwrap();
    fs::create_dir(at("test")).unwrap();
    fs::write(at("test/b.py"), bad).unwrap();
    let (code, err) = hook(folder.path(), None, COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("src/a.py:1:1"), "{err}");
    assert!(
        err.contains("warning: ") && err.contains("`include` names"),
        "{err}"
    );
}

#[test]
fn a_hook_leaves_recorded_violations_out_after_a_command() {
    let folder = repository(&[("guardlint.toml", BAN), ("a.py", "getattr(1, 'a')\n")]);
    let outcome = super::run(folder.path(), &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\nx = 1\n").unwrap();
    assert_eq!(hook(folder.path(), None, COMMAND), NOTHING);
}

#[cfg(unix)]
#[test]
fn a_hook_finds_what_a_command_changed_through_a_link() {
    let folder = repository(&[("real/guardlint.toml", BAN), ("real/a.py", "")]);
    let elsewhere = project(&[]);
    let link = elsewhere.path().join("link");
    let real = folder.path().join("real");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    // A link is not a file of its own.
    std::os::unix::fs::symlink("a.py", real.join("b.py")).unwrap();
    for (number, (here, project)) in [(&link, &link), (&real, &link), (&link, &real)]
        .into_iter()
        .enumerate()
    {
        let text = format!("getattr(1, 'a{number}')\n");
        fs::write(real.join("a.py"), text).unwrap();
        let (code, err) = hook(here, Some(project), COMMAND);
        assert_eq!(code, 2, "{number}: {err}");
        assert!(err.starts_with("1 problem in 1 file\n"), "{number}: {err}");
    }
    // The edit goes by another name.
    fs::write(real.join("a.py"), "getattr(1, 'b')\n").unwrap();
    assert_eq!(hook(&real, Some(&real), &edit(&link.join("a.py"))).0, 2);
    assert_eq!(hook(&real, Some(&real), COMMAND), NOTHING);
}
