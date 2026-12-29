//! Runs the real command on small projects. Each module holds the tests for one part of
//! guardlint, and this file holds what several of them use.
#![allow(clippy::unwrap_used, reason = "a broken test should stop at once")]

mod bans;
mod baseline;
mod built_in_rules;
mod cases;
mod configuration;
mod exceptions;
mod files;
mod hook;
mod output;
mod patterns;
mod python_plugins;
mod quoted_types;
mod real_projects;
mod requirements;
mod setup;
mod since;
mod systems;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

/// A temporary project. The first file is the configuration.
fn project(files: &[(&str, &str)]) -> TempDir {
    let folder = TempDir::new().unwrap();
    for (path, text) in files {
        let path = folder.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    folder
}

fn run(folder: &Path, arguments: &[&str]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .args(arguments)
        .current_dir(folder)
        .env_remove("VIRTUAL_ENV")
        .env_remove("CONDA_PREFIX")
        .output()
        .unwrap();
    Outcome {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

/// git without the settings of the person or machine that runs the tests, or of a git hook that does.
fn git_command(folder: &Path) -> Command {
    let mut git = Command::new("git");
    git.current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", folder.join("none"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_PREFIX");
    git
}

fn git(folder: &Path, arguments: &[&str]) {
    let output = git_command(folder).args(arguments).output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// Gives a repository a filter for Python files, which git's settings name and which leaves a file
/// behind. A file has to differ from the last commit but be as long, or git needs no filter.
///
/// `None` when git starts no such program here, as in some sandboxes. In CI it must.
fn add_filter(folder: &Path) -> Option<PathBuf> {
    git(
        folder,
        &["config", "filter.f.clean", "echo > .git/ran; cat"],
    );
    git(folder, &["config", "filter.f.required", "true"]);
    fs::write(folder.join(".git/info/attributes"), "*.py filter=f\n").unwrap();
    let ran = folder.join(".git/ran");
    git(folder, &["status"]);
    if !ran.exists() {
        assert!(std::env::var_os("CI").is_none(), "git ran no filter");
        return None;
    }
    fs::remove_file(&ran).unwrap();
    Some(ran)
}

/// `line rule` for each finding.
fn findings(files: &[(&str, &str)]) -> Vec<String> {
    let folder = project(files);
    let outcome = run(folder.path(), &["check"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| {
            let mut parts = line.splitn(4, ':');
            let (_, line, _) = (parts.next()?, parts.next()?, parts.next()?);
            let rule = parts.next()?.trim().split(':').next()?;
            Some(format!("{line} {rule}"))
        })
        .collect()
}

const BAN: &str = r#"
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
"#;

/// Findings from the built-in rules in one file, selected by plugin or rule.
fn built_in(select: &str, source: &str) -> Vec<String> {
    let config = format!("select = [\"{select}\"]\n");
    findings(&[("guardlint.toml", &config), ("a.py", source)])
}

const PLUGIN: &str = r#"
from guardlint import file_rule
@file_rule(help="Do not.")
def noisy(file):
    "Bans nothing."
    CODE
"#;

fn run_plugin_on(source: &str, code: &str) -> Outcome {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[python-plugins]\npaths = [\"rules.py\"]\n",
        ),
        ("rules.py", &PLUGIN.replace("CODE", code)),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert!(!folder.path().join("__pycache__").exists());
    outcome
}

/// A ban on each of `names`, one after the other, with the ids `ban0`, `ban1` and so on.
fn bans(names: &[&str]) -> String {
    let mut config = "select = []\n".to_string();
    for (index, name) in names.iter().enumerate() {
        config += &format!("[[ban]]\nid = 'ban{index}'\nnames = ['{name}']\nmessage = 'No.'\n");
    }
    config
}

/// The lines of `source` that end in `# bad`, or in `# possible`.
fn marked_lines(source: &str) -> Vec<String> {
    source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let line_number = index + 1;
            if line.ends_with("# bad") {
                Some(line_number.to_string())
            } else if line.ends_with("# possible") {
                Some(format!("{line_number} possible"))
            } else {
                None
            }
        })
        .collect()
}

fn check_marks_among(name: &str, others: &[(&str, &str)], source: &str) {
    let config = bans(&[name]);
    let mut files = vec![("guardlint.toml", config.as_str()), ("a.py", source)];
    files.extend(others);
    let folder = project(&files);
    let outcome = run(folder.path(), &["check", "a.py"]);
    assert_ne!(outcome.code, 2, "{name}\n{}", outcome.err);
    let found: Vec<String> = outcome
        .out
        .lines()
        .filter_map(|line| {
            let line_number = line.strip_prefix("a.py:")?.split(':').next()?;
            let possible = line.contains("this may be");
            Some(format!(
                "{line_number}{}",
                if possible { " possible" } else { "" }
            ))
        })
        .collect();
    assert_eq!(
        found,
        marked_lines(source),
        "{name}\n{source}\n{}",
        outcome.err
    );
}
