//! `guardlint hook`, which tells a coding agent about the file that it has just edited.
//!
//! The codes and streams are those of <https://code.claude.com/docs/en/hooks>: with exit code 2, the
//! agent sees what is on standard error. With any other code, only the person does.

use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use guardlint_core::is_python;
use serde::Deserialize;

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
}

pub(crate) fn run(here: &Path, no_python_plugins: bool) -> ExitCode {
    match check(here, no_python_plugins) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(TELL_AGENT),
        Err(error) => {
            eprintln!("error: guardlint could not check the edited file: {error:#}");
            ExitCode::from(TELL_PERSON)
        }
    }
}

/// Whether there is nothing to tell.
fn check(here: &Path, no_python_plugins: bool) -> Result<bool> {
    let Input { tool_input } = serde_json::from_reader(std::io::stdin().lock())
        .context("expected JSON about a tool call on standard input, as a hook gets it")?;
    // The agent may have moved to another folder since it started.
    let mut project = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir())
        .unwrap_or_else(|| here.to_path_buf());
    let Some(edited) = tool_input.file_path.or(tool_input.notebook_path) else {
        return Ok(true);
    };
    let mut edited = here.join(edited);
    let is_notebook = edited.extension().is_some_and(|kind| kind == "ipynb");
    if !edited.is_file() || !(is_notebook || is_python(&edited)) {
        return Ok(true);
    }
    let goes_up = edited.components().any(|part| part == Component::ParentDir);
    if goes_up || !edited.starts_with(&project) {
        // One of them may go through a link.
        edited = edited.canonicalize()?;
        project = project.canonicalize()?;
    }
    let paths = [edited];
    let shared = Shared {
        config: None,
        select: Vec::new(),
        no_python_plugins,
    };
    let engine = shared.engine(&project, &paths, Format::Text)?;
    // Scratch files elsewhere have not agreed to anything.
    if !paths[0].starts_with(engine.root()) {
        return Ok(true);
    }
    let report = engine.check(&paths)?;
    output::warn(Format::Text, &report.notes);
    let files = report.paths.len();
    let compared = compare(&engine, report)?;
    if compared.new.is_empty() {
        return Ok(true);
    }
    let mut out = std::io::stderr().lock();
    output::print(&mut out, Format::Text, &compared, files, engine.root())?;
    Ok(false)
}
