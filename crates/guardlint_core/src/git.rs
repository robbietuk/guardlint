//! Asks git about the project's repository.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// git, to be run in `folder`.
///
/// This does not make git safe to run in a repository that is not trusted. To compare files, git may
/// still start the filters that its settings name, and fetch what a partial clone lacks, as `git diff` does.
pub(crate) fn command(folder: &Path) -> Command {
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
        // Patterns for paths would mean something else.
        .env_remove("GIT_LITERAL_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS")
        .stdin(Stdio::null());
    git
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
