//! `guardlint hook`, which tells a coding agent about the file that it has just edited.
//!
//! The codes and streams are those of <https://code.claude.com/docs/en/hooks>: with exit code 2, the
//! agent sees what is on standard error. With any other code, only the person does.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use guardlint_core::is_python;
use serde_json::Value;

use crate::output::{self, Format};
use crate::{Shared, compare};

/// The agent should look at this.
const TELL_AGENT: u8 = 2;
/// guardlint could not run. That is for the person to fix, so the agent carries on.
const TELL_PERSON: u8 = 1;

pub(crate) fn run(here: &Path) -> ExitCode {
    match check(here) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(TELL_AGENT),
        Err(error) => {
            eprintln!("error: guardlint could not check the edited file: {error:#}");
            ExitCode::from(TELL_PERSON)
        }
    }
}

/// Whether there is nothing to tell.
fn check(here: &Path) -> Result<bool> {
    let input: Value = serde_json::from_reader(std::io::stdin().lock())
        .context("expected JSON about a tool call on standard input, as a hook gets it")?;
    // The agent may have moved to another folder since it started.
    let project = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir())
        .unwrap_or_else(|| here.to_path_buf());
    let edited = ["file_path", "notebook_path"]
        .iter()
        .find_map(|key| input["tool_input"][key].as_str());
    let Some(edited) = edited.map(|path| here.join(path)) else {
        return Ok(true);
    };
    let is_notebook = edited.extension().is_some_and(|kind| kind == "ipynb");
    if !edited.is_file() || !(is_notebook || is_python(&edited)) {
        return Ok(true);
    }
    let paths = [edited];
    let shared = Shared {
        config: None,
        select: Vec::new(),
    };
    let engine = shared.engine(&project, &paths, Format::Text)?;
    // Scratch files elsewhere have not agreed to anything.
    if !paths[0]
        .canonicalize()?
        .starts_with(engine.root().canonicalize()?)
    {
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
