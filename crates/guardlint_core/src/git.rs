//! Asks git about the project's repository.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// Whether git may start the programs that a repository's own settings name, as it does for the person
/// who works in it. Those include filters, hooks and what fetches missing files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    #[default]
    Untrusted,
}

/// git, to be run in `folder`. For a command that reads the files on disk, use [`comparing`].
pub(crate) fn command(folder: &Path, trust: Trust) -> Command {
    let mut git = Command::new("git");
    // This could start a program that the repository's own git settings name.
    git.args(["-c", "core.fsmonitor=false"])
        .current_dir(folder)
        // Looking must not change the index, which another git may be using.
        .env("GIT_OPTIONAL_LOCKS", "0")
        // Set inside a git hook, and relative to another folder.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_PREFIX")
        .stdin(Stdio::null());
    if trust == Trust::Untrusted {
        git.args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "safe.bareRepository=explicit"])
            // The second is for versions of git that do not know the first. No protocol has this name.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "none");
    }
    git
}

/// git for a command that compares the files on disk, which would go through the repository's filters.
pub(crate) fn comparing(folder: &Path, trust: Trust) -> Result<Command> {
    let mut git = command(folder, trust);
    if trust == Trust::Trusted {
        return Ok(git);
    }
    let asked = ["config", "-z", "--name-only", "--get-regexp", r"^filter\."];
    let listed = command(folder, trust)
        .args(asked)
        .output()
        .context("could not run git")?;
    // 1 is for none.
    if !matches!(listed.status.code(), Some(0 | 1)) {
        bail!("could not read git's settings");
    }
    let settings: Vec<&str> = listed
        .stdout
        .split(|&byte| byte == 0)
        .map(std::str::from_utf8)
        .collect::<Result<_, _>>()
        .context("could not read the names of git's filters")?;
    let filters: BTreeSet<&str> = settings
        .iter()
        .filter_map(|name| Some(name.strip_prefix("filter.")?.rsplit_once('.')?.0))
        .collect();
    for filter in filters {
        // git would take what follows for the value.
        if filter.contains('=') {
            bail!("git's settings have a filter with `=` in its name, which can't be switched off");
        }
        for setting in ["clean=", "smudge=", "process=", "required=false"] {
            git.arg("-c").arg(format!("filter.{filter}.{setting}"));
        }
    }
    Ok(git)
}

/// What git prints, or the first line of why it failed.
pub(crate) fn output(command: &mut Command) -> Result<Vec<u8>> {
    output_and_warnings(command).map(|(output, _)| output)
}

pub(crate) fn output_and_warnings(command: &mut Command) -> Result<(Vec<u8>, String)> {
    let output = command.output().context("could not run git")?;
    let problem = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        bail!("{}", problem.lines().next().unwrap_or("it gave no reason"));
    }
    Ok((output.stdout, problem.into_owned()))
}

/// The names in a list that ends each with a zero.
pub(crate) fn names(output: &[u8]) -> impl Iterator<Item = String> {
    output
        .split(|&byte| byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
}
