//! `guardlint hook`, which tells a coding agent about the files that it has just changed.
//!
//! The codes and streams are those of <https://code.claude.com/docs/en/hooks>: with exit code 2, the
//! agent sees what is on standard error. With any other code, only the person does.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Error, Result};
use guardlint_core::{Compared, Config, Engine, Repository, Trust, content, is_python};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::output::{self, Format};
use crate::{Shared, because_of_option, compare};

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
    let started_in = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir());
    let engines = Engines {
        own_roots: own_roots(started_in.as_deref()),
        project: started_in.unwrap_or_else(|| here.to_path_buf()),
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
    /// Where the project that the agent was started in has its settings.
    own_roots: Vec<PathBuf>,
}

/// Empty when that is not known. The folder where the agent is now says nothing about it.
///
/// There are two when the agent was started through a link into another project.
fn own_roots(started_in: Option<&Path>) -> Vec<PathBuf> {
    let Some(folder) = started_in.filter(|folder| folder.is_absolute()) else {
        return Vec::new();
    };
    let real = folder.canonicalize().ok();
    [Some(folder), real.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(|folder| Config::discover(folder).ok()?.root.canonicalize().ok())
        .collect()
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
        let outcome = self.check(&project, std::slice::from_ref(&edited));
        if outcome.unchecked.is_empty() {
            // The agent has to hear what was found, whatever goes wrong here. After a command, the
            // same problem is an error.
            let folder = edited.parent().unwrap_or(&project);
            if let Ok(Some(repository)) = Repository::around(folder, Trust::Untrusted) {
                let _ = repository.remember(&edited, had);
            }
        }
        outcome.tell()
    }

    /// The command may have changed any file. Those that git knows about in the project, and where the
    /// agent is now, are looked at once after each change.
    fn check_changed(&self, here: &Path) -> Result<bool> {
        let mut outcome = Outcome::default();
        let mut repositories: Vec<Repository> = Vec::new();
        // The same as for its rules in Python.
        let own = if self.no_python_plugins || self.own_roots.is_empty() {
            Trust::Untrusted
        } else {
            Trust::Trusted
        };
        for (folder, trust) in [(&*self.project, own), (here, Trust::Untrusted)] {
            match Repository::around(folder, trust) {
                Ok(Some(new)) if !repositories.iter().any(|known| known.is(&new)) => {
                    repositories.push(new);
                }
                Ok(_) => {}
                Err(error) => outcome.problem = Some(error),
            }
        }
        for repository in repositories {
            if let Err(error) = self.check_repository(&repository, &mut outcome) {
                outcome.problem = Some(error);
            }
        }
        outcome.tell()
    }

    fn check_repository(&self, repository: &Repository, outcome: &mut Outcome) -> Result<()> {
        let changes = repository.changes()?;
        let new = self.check(&self.project, &changes.paths);
        outcome.found.extend(new.found);
        if new.problem.is_some() {
            outcome.problem = new.problem;
        }
        changes.remember(&new.unchecked)
    }

    /// Why the rules in Python of the project in `root` are left out. They are code, and nobody has chosen
    /// to run that of another project by editing a file there.
    fn why_no_python(&self, root: &Path) -> Option<String> {
        let why = because_of_option(self.no_python_plugins);
        if why.is_some() {
            return why;
        }
        if self.own_roots.is_empty() {
            return Some(
                "`CLAUDE_PROJECT_DIR` has to name the folder that the agent was started in, and \
                 that folder needs settings that can be read"
                    .to_string(),
            );
        }
        let is_own = root
            .canonicalize()
            .is_ok_and(|root| self.own_roots.contains(&root));
        (!is_own).then(|| {
            format!(
                "the hook runs them only for the project that the agent was started in, and not \
                 for the one in {}",
                root.display()
            )
        })
    }

    fn check(&self, project: &Path, paths: &[PathBuf]) -> Outcome {
        let mut outcome = Outcome::default();
        let mut projects: BTreeMap<PathBuf, (Config, BTreeSet<String>, Vec<PathBuf>)> =
            BTreeMap::new();
        for path in paths {
            match Config::discover_for(project, std::slice::from_ref(path)) {
                Ok(mut found) if path.starts_with(&found.config.root) => {
                    found.config.no_python_plugins = self.why_no_python(&found.config.root);
                    let group = projects.entry(found.config.root.clone());
                    let group =
                        group.or_insert_with(|| (found.config, BTreeSet::new(), Vec::new()));
                    group.1.extend(found.notes);
                    group.2.push(path.clone());
                }
                // Scratch files elsewhere have not agreed to anything.
                Ok(_) => outcome.unchecked.push(path.clone()),
                Err(error) => {
                    outcome.unchecked.push(path.clone());
                    outcome.problem = Some(error);
                }
            }
        }
        for (config, notes, paths) in projects.into_values() {
            match Found::of(config, notes, &paths) {
                Ok(found) if found.compared.new.is_empty() => {}
                Ok(found) => outcome.found.push(found),
                Err(error) => {
                    outcome.unchecked.extend(paths);
                    outcome.problem = Some(error);
                }
            }
        }
        outcome
    }
}

/// What is wrong in one project.
struct Found {
    /// About which settings were used.
    notes: BTreeSet<String>,
    compared: Compared,
    files: usize,
    engine: Engine,
}

impl Found {
    fn of(config: Config, notes: BTreeSet<String>, paths: &[PathBuf]) -> Result<Self> {
        let engine = Shared::default().engine_for(config, Format::Text)?;
        // For single files, its notes only say that `include` leaves some out. Nobody named them here.
        let report = engine.check(paths)?;
        Ok(Self {
            notes,
            files: report.paths.len(),
            compared: compare(&engine, report)?,
            engine,
        })
    }
}

#[derive(Default)]
struct Outcome {
    found: Vec<Found>,
    /// Those that have no settings, or had a problem.
    unchecked: Vec<PathBuf>,
    /// The last one. A problem with some files must not hide what is wrong in others.
    problem: Option<Error>,
}

impl Outcome {
    /// Prints what was found, and says whether that is nothing.
    fn tell(mut self) -> Result<bool> {
        if self.found.is_empty() {
            return self.problem.map_or(Ok(true), Err);
        }
        // The agent's own project has no note, and must not look like a part of another one.
        self.found.sort_by_key(|found| !found.notes.is_empty());
        let mut out = std::io::stderr().lock();
        for found in &self.found {
            // Paths are relative to each project, so this has to be next to them.
            for note in &found.notes {
                writeln!(out, "note: {note}")?;
            }
            let root = found.engine.root();
            output::print(&mut out, Format::Text, &found.compared, found.files, root)?;
        }
        if let Some(error) = self.problem {
            writeln!(
                out,
                "warning: guardlint had a problem with the changed files: {error:#}"
            )?;
        }
        Ok(false)
    }
}
