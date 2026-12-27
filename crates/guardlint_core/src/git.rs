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
        // Patterns for paths would mean something else.
        .env_remove("GIT_LITERAL_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS")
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

/// git for a command that compares the files on disk. That goes through the repository's filters, and
/// updates the index in some versions, which starts hooks that the settings define by name.
pub(crate) fn comparing(folder: &Path, trust: Trust) -> Result<Command> {
    let mut git = command(folder, trust);
    if trust == Trust::Trusted {
        return Ok(git);
    }
    let asked = ["config", "-z", "--name-only", "--get-regexp"];
    let listed = command(folder, trust)
        .args(asked)
        .arg(r"^(filter|hook)\.")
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
        .context("could not read the names of git's filters and hooks")?;
    // As in `filter.lfs` of `filter.lfs.clean`. Some versions of git also start a `hook` without a name.
    let programs: BTreeSet<&str> = settings
        .iter()
        .filter_map(|setting| Some(setting.rsplit_once('.')?.0))
        .filter(|program| *program != "filter")
        .chain(["hook"])
        .collect();
    for program in programs {
        // git would take what follows for the value.
        if program.contains('=') {
            bail!("git's settings name a filter or hook with `=`, which can't be switched off");
        }
        let off: &[&str] = if program == "hook" || program.starts_with("hook.") {
            &["enabled=false"]
        } else {
            &["clean=", "smudge=", "process=", "required=false"]
        };
        for setting in off {
            git.arg("-c").arg(format!("{program}.{setting}"));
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
