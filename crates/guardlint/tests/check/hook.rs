//! `guardlint hook`, which coding agents run after an edit.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{BAN, project};

/// The exit code, and what is on standard error. Nothing may be on standard output.
fn hook(folder: &Path, project: Option<&Path>, input: &str) -> (i32, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_guardlint"));
    command
        .arg("hook")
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
