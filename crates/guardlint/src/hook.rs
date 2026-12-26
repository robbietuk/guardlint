//! `guardlint hook`, which tells a coding agent about the files that it has just changed.
//!
//! The codes and streams are those of <https://code.claude.com/docs/en/hooks>: with exit code 2, the
//! agent sees what is on standard error. With any other code, only the person does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use guardlint_core::{Config, Discovered, Repository, content, is_python};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::output::{self, Format};
use crate::{Shared, compare};

/// The agent should look at this.
const TELL_AGENT: u8 = 2;
/// guardlint could not run. That is for the person to fix, so the agent carries on.
const TELL_PERSON: u8 = 1;

/// Only what is needed here, so that nothing else in the input matters.
#[derive(Deserialize)]
struct Input {
    #[serde(default)]
    tool_input: ToolInput,
}

#[derive(Deserialize, Default)]
struct ToolInput {
    file_path: Option<PathBuf>,
    notebook_path: Option<PathBuf>,
    /// For a shell. What it says does not matter, because no one could tell what it changes.
    command: Option<IgnoredAny>,
}

pub(crate) fn run(here: &Path, no_python_plugins: bool) -> ExitCode {
    match check(here, no_python_plugins) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(TELL_AGENT),
        Err(error) => {
            eprintln!("error: guardlint could not check the edited files: {error:#}");
            ExitCode::from(TELL_PERSON)
        }
    }
}

/// Whether there is nothing to tell.
fn check(here: &Path, no_python_plugins: bool) -> Result<bool> {
    let Input { tool_input } = serde_json::from_reader(std::io::stdin().lock())
        .context("expected JSON about a tool call on standard input, as a hook gets it")?;
    // The agent may have moved to another folder since it started.
    let project = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir())
        .unwrap_or_else(|| here.to_path_buf());
    let engines = Engines {
        project,
        no_python_plugins,
    };
    if let Some(edited) = tool_input.file_path.or(tool_input.notebook_path) {
        engines.check_edited(here.join(edited))
    } else if tool_input.command.is_some() {
        engines.check_changed(here)
    } else {
        Ok(true)
    }
}

struct Engines {
    project: PathBuf,
    no_python_plugins: bool,
}

impl Engines {
    fn check_edited(&self, mut edited: PathBuf) -> Result<bool> {
        let is_notebook = edited.extension().is_some_and(|kind| kind == "ipynb");
        if !edited.is_file() || !(is_notebook || is_python(&edited)) {
            return Ok(true);
        }
        let mut project = self.project.clone();
        let goes_up = edited.components().any(|part| part == Component::ParentDir);
        if goes_up || !edited.starts_with(&project) {
            // One of them may go through a link.
            edited = edited.canonicalize()?;
            project = project.canonicalize()?;
        }
        let had = content(&edited);
        let is_clean = self.check(&project, std::slice::from_ref(&edited))?;
        // The agent has to hear what was found, whatever goes wrong here. After a command, the same
        // problem is an error.
        let folder = edited.parent().unwrap_or(&project);
        if let Ok(Some(repository)) = Repository::around(folder) {
            let _ = repository.remember(&edited, had);
        }
        Ok(is_clean)
    }

    /// The command may have changed any file. Those that git knows about in the project, and where the
    /// agent is now, are looked at once after each change.
    fn check_changed(&self, here: &Path) -> Result<bool> {
        let project = Repository::around(&self.project)?;
        let other = Repository::around(here)?
            .filter(|other| !project.as_ref().is_some_and(|project| project.is(other)));
        let mut is_clean = true;
        let mut problem = None;
        for repository in project.iter().chain(&other) {
            match self.check_repository(repository) {
                Ok(nothing) => is_clean &= nothing,
                Err(error) => problem = Some(error),
            }
        }
        match problem {
            Some(error) if is_clean => Err(error),
            // What was found in the other one is not said again, so it has to get to the agent now.
            Some(error) => {
                eprintln!("warning: not all changed files were checked: {error:#}");
                Ok(false)
            }
            None => Ok(is_clean),
        }
    }

    fn check_repository(&self, repository: &Repository) -> Result<bool> {
        let changes = repository.changes()?;
        let is_clean = self.check(&self.project, &changes.paths)?;
        changes.remember()?;
        Ok(is_clean)
    }

    /// Prints what is wrong in `paths`, and says whether that is nothing.
    fn check(&self, project: &Path, paths: &[PathBuf]) -> Result<bool> {
        let mut projects: BTreeMap<PathBuf, (Config, Vec<PathBuf>)> = BTreeMap::new();
        let mut notes = BTreeSet::new();
        for path in paths {
            let Discovered {
                mut config,
                notes: about,
            } = Config::discover_for(project, std::slice::from_ref(path))?;
            // Scratch files elsewhere have not agreed to anything.
            if path.starts_with(&config.root) {
                notes.extend(about);
                config.no_python_plugins = self.no_python_plugins;
                let group = projects.entry(config.root.clone());
                let group = group.or_insert_with(|| (config, Vec::new()));
                group.1.push(path.clone());
            }
        }
        for note in notes {
            eprintln!("note: {note}");
        }
        let mut found = Vec::new();
        for (config, paths) in projects.into_values() {
            let engine = Shared::default().engine_for(config, Format::Text)?;
            let report = engine.check(&paths)?;
            output::warn(Format::Text, &report.notes);
            let files = report.paths.len();
            let compared = compare(&engine, report)?;
            if !compared.new.is_empty() {
                found.push((compared, files, engine));
            }
        }
        // Not before all of them are done, because an error means that they are checked again.
        let mut out = std::io::stderr().lock();
        for (compared, files, engine) in &found {
            output::print(&mut out, Format::Text, compared, *files, engine.root())?;
        }
        Ok(found.is_empty())
    }
}
