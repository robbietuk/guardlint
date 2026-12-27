//! `guardlint hook`, which coding agents run after an edit.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use tempfile::TempDir;

use super::{BAN, git, project};

/// The exit code, and what is on standard error. Nothing may be on standard output.
fn hook(folder: &Path, project: Option<&Path>, input: &str) -> (i32, String) {
    hook_with(folder, project, input, &[])
}

fn hook_with(
    folder: &Path,
    project: Option<&Path>,
    input: &str,
    options: &[&str],
) -> (i32, String) {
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
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.stdout, b"");
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn edit(path: &Path) -> String {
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
    assert!(err.starts_with("a.py:1:1: local/dynamic"), "{err}");
    assert!(err.contains("Use the attribute."), "{err}");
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
}

/// What a hook gets after a shell command, which does not say what the command changed.
const COMMAND: &str = r#"{"tool_name": "Bash", "tool_input": {"command": "\ud83d ..."}}"#;
const NOTHING: (i32, String) = (0, String::new());

/// A project with everything committed.
fn repository(files: &[(&str, &str)]) -> TempDir {
    let folder = project(files);
    commit(folder.path());
    folder
}

fn commit(folder: &Path) {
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
    assert!(err.ends_with("1 problem in 1 file\n"), "{err}");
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
    let broken = repository(&[("guardlint.toml", "selct = []\n")]);
    fs::write(folder.path().join("a.py"), "getattr(1, 'a')\n").unwrap();
    fs::write(broken.path().join("a.py"), "x = 1\n").unwrap();
    let (code, err) = hook(broken.path(), Some(folder.path()), COMMAND);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("a.py:1:1: local/dynamic"), "{err}");
    assert!(
        err.contains("had a problem with the changed files"),
        "{err}"
    );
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
        err.contains("had a problem with the changed files"),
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
        assert!(err.ends_with("1 problem in 1 file\n"), "{number}: {err}");
    }
    // The edit goes by another name.
    fs::write(real.join("a.py"), "getattr(1, 'b')\n").unwrap();
    assert_eq!(hook(&real, Some(&real), &edit(&link.join("a.py"))).0, 2);
    assert_eq!(hook(&real, Some(&real), COMMAND), NOTHING);
}
