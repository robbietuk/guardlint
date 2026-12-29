//! `guardlint setup`, which puts `guardlint hook` into the settings of a coding agent and shows whether it runs.
//!
//! The settings are those of <https://code.claude.com/docs/en/hooks>. Changes are made in the text of the file, so
//! that everything else in it stays as it was written.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use clap::Parser;
use guardlint_core::{Config, Engine, Repository, replace};
use regex::Regex;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::output::{count, visible};
use crate::{Cli, Command, because_of_option};

/// When the hook has to run, and after which tools.
const EVENTS: [(&str, &[&str]); 4] = [
    (
        "PostToolUse",
        &["Edit", "Write", "NotebookEdit", "Bash", "PowerShell"],
    ),
    ("PostToolUseFailure", &["Bash", "PowerShell"]),
    (AT_END, &[ALWAYS]),
    ("SubagentStop", &[ALWAYS]),
];

/// When the agent wants to stop.
const AT_END: &str = "Stop";
/// In place of a tool, at events that have to do with none.
const ALWAYS: &str = "always";

const PLAIN: &str = r#"{ "type": "command", "command": "guardlint hook" }"#;
/// Without a shell, so that it is the same on Windows. Claude Code fills in the folder.
const WITH_UV: &str = r#"{ "type": "command", "command": "uv", "args": ["run", "--project", "${CLAUDE_PROJECT_DIR}", "guardlint", "hook"] }"#;

/// Which change to make to the settings.
#[derive(Clone, Copy)]
pub(crate) enum Change {
    Add { with_uv: bool },
    Remove,
}

/// What a hook starts, with the folders filled in.
#[derive(Clone, PartialEq, Eq)]
struct Started {
    /// The command as it stands in the settings.
    shown: String,
    program: String,
    /// What the program gets, up to the end of the options of `guardlint hook`.
    arguments: Vec<String>,
    /// How uv comes to a guardlint, if the program is not guardlint itself.
    uv: Option<Uv>,
    /// The settings that it names with `--config`.
    config: Option<PathBuf>,
    /// Whether no shell reads the command, which is so when the settings have its arguments apart.
    is_direct: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Uv {
    /// `uvx`, with what it installs, as in `guardlint@latest`.
    Tool(String),
    /// `uv run`, with its `--project`.
    Project(Option<String>),
}

/// The hooks that have to do with guardlint.
#[derive(Default)]
struct Hooks<'a> {
    found: Vec<Found<'a>>,
    /// About those that are not of a known form, so that no one can tell whether they work. They are never changed.
    unknown: Vec<String>,
}

/// `guardlint hook` as it stands in the settings.
struct Found<'a> {
    event: &'static str,
    /// Those after which it always runs.
    tools: Vec<&'static str>,
    /// The `if` that keeps it from some calls.
    limit: Option<String>,
    /// The list of the event, and where in it the group is that holds the hook.
    groups: Vec<&'a str>,
    group: usize,
    /// The list in that group, and where in it the hook is.
    hooks: Vec<&'a str>,
    hook: usize,
    is_alone: bool,
    started: Started,
}

/// Changes the settings of the project in `here`, or only prints how they would be.
pub(crate) fn change(
    out: &mut impl Write,
    here: &Path,
    change: Change,
    is_dry_run: bool,
) -> Result<()> {
    let path = here.join(".claude").join("settings.json");
    if matches!(change, Change::Add { with_uv: true }) && !here.join("pyproject.toml").is_file() {
        bail!(
            "`--uv` needs a `pyproject.toml` in {}, or uv would go by the folder where the agent is at \
             that moment",
            here.display()
        );
    }
    let old = read(&path)?;
    let text = old.as_deref().unwrap_or("{}\n");
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mark = &text[..text.len() - body.len()];
    let (new, done) = match change {
        Change::Add { with_uv } => added(body, here, if with_uv { WITH_UV } else { PLAIN }),
        Change::Remove => removed(body, here),
    }
    .with_context(|| format!("{} was left as it is", path.display()))?;
    if is_dry_run {
        write!(out, "{mark}{new}")?;
        return Ok(());
    }
    let unknown = match change {
        Change::Remove => found(&new, here)?.unknown,
        // `check` follows, and shows them.
        Change::Add { .. } => Vec::new(),
    };
    for line in unknown {
        writeln!(out, "left as it is: {line}")?;
    }
    if done.is_empty() {
        writeln!(out, "nothing to change in {}", path.display())?;
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("could not create {}", folder.display()))?;
    }
    replace(&path, &format!("{mark}{new}"))
        .with_context(|| format!("could not write {}", path.display()))?;
    writeln!(out, "changed {}:", path.display())?;
    for line in done {
        writeln!(out, "  {line}")?;
    }
    Ok(())
}

/// Shows whether the hook runs for an agent that is started in `here`, and returns whether nothing stands in the way.
pub(crate) fn check(out: &mut impl Write, here: &Path) -> Result<bool> {
    let mut is_fine = true;
    let mut missing = EVENTS.map(|(event, tools)| (event, tools.to_vec()));
    let mut commands: Vec<Started> = Vec::new();
    let mut is_off = None;
    // The first that says whether hooks are off decides.
    for path in settings_files(here) {
        let look = || -> Result<_> {
            let Some(text) = read(&path)? else {
                return Ok(None);
            };
            let body = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let is_off = member(body, "disableAllHooks")?.map(|value| value == "true");
            let Hooks { found, unknown } = found(body, here)?;
            let found: Vec<_> = found
                .into_iter()
                .map(|found| (found.line(), found.event, found.tools, found.started))
                .collect();
            Ok(Some((is_off, found, unknown)))
        };
        let (off_here, found, unknown) = match look() {
            Ok(Some(settings)) => settings,
            Ok(None) => continue,
            Err(error) => {
                is_fine = false;
                writeln!(out, "problem: {}: {}", path.display(), reason(&error))?;
                continue;
            }
        };
        is_off = is_off.or(off_here.map(|is_off| (is_off, path.clone())));
        for line in unknown {
            writeln!(out, "not checked: {line} in {}", path.display())?;
        }
        for (line, event, tools, started) in found {
            writeln!(out, "hook: {line} in {}", path.display())?;
            for (other, missing) in &mut missing {
                missing.retain(|tool| *other != event || !tools.contains(tool));
            }
            if !commands.contains(&started) {
                commands.push(started);
            }
        }
    }
    for (event, tools) in missing.iter().filter(|(_, tools)| !tools.is_empty()) {
        if *tools == [ALWAYS] {
            // The hook does the rest without it, and older settings don't have it.
            writeln!(
                out,
                "not set up: a last check at {event}, when the agent wants to stop. `guardlint setup claude` adds it"
            )?;
            continue;
        }
        is_fine = false;
        writeln!(
            out,
            "problem: no hook at {event} for {}. `guardlint setup claude` adds it",
            tools.join(", ")
        )?;
    }
    if let Some((true, path)) = is_off {
        is_fine = false;
        writeln!(
            out,
            "problem: `disableAllHooks` in {} switches all hooks off",
            path.display()
        )?;
    }
    for started in &commands {
        is_fine &= show_program(out, here, started)?;
        is_fine &= show_settings(out, here, started)?;
    }
    match Repository::last_hook(here) {
        Ok(Some(time)) => writeln!(out, "last run: {}", ago(time))?,
        Ok(None) => writeln!(
            out,
            "last run: never in this checkout. Look again after the agent's next edit or command. `/hooks` in \
             Claude Code lists the hooks that it uses"
        )?,
        Err(error) => writeln!(out, "last run: not known, because {error:#}")?,
    }
    Ok(is_fine)
}

/// Says whether the program of a hook is there, and returns whether nothing is known to be wrong with it.
fn show_program(out: &mut impl Write, here: &Path, started: &Started) -> Result<bool> {
    let program = &started.program;
    let path = match on_path(here, program, started.is_direct) {
        Program::Runs(path) => path,
        Program::OnlyWithUv => {
            writeln!(
                out,
                "problem: `{program}` is on the PATH only because uv started this command, so the hook would not \
                 find it. `uv tool install guardlint` puts it there"
            )?;
            return Ok(false);
        }
        Program::Missing => {
            let place = if program.contains(['/', '\\']) {
                ""
            } else {
                " on the PATH"
            };
            writeln!(out, "problem: `{}` was not found{place}", visible(program))?;
            return Ok(false);
        }
    };
    writeln!(out, "program: {}", path.display())?;
    let uv_folder = match &started.uv {
        Some(Uv::Project(folder)) => folder.as_deref(),
        _ => None,
    };
    let has_folder = program.contains(['/', '\\']);
    let relative = [
        (has_folder || path.is_relative()).then_some(program.as_str()),
        uv_folder,
    ];
    for relative in relative.into_iter().flatten() {
        // Not `is_absolute`, since Git Bash on Windows writes `/c/tools`.
        if !Path::new(relative).has_root() {
            writeln!(
                out,
                "problem: `{}` is found only while the agent is in the folder where it was started. Write its \
                 whole path, for example with `$CLAUDE_PROJECT_DIR`",
                visible(relative)
            )?;
            return Ok(false);
        }
    }
    match &started.uv {
        Some(Uv::Tool(tool)) => writeln!(
            out,
            "not checked: whether uv can start it. `uvx {} hook --help` shows that",
            visible(tool)
        )?,
        Some(Uv::Project(folder)) => {
            if folder.is_none() {
                writeln!(
                    out,
                    "not checked: other folders. Without `--project`, uv goes by the folder where the agent is at \
                     that moment"
                )?;
            }
            writeln!(
                out,
                "not checked: whether uv has a guardlint for {}. `uv run guardlint hook --help` there shows that, and \
                 `uv add --dev guardlint` adds it",
                folder
                    .as_ref()
                    .map_or_else(|| here.to_path_buf(), |folder| here.join(folder))
                    .display()
            )?;
        }
        None if is_this_program(&path) => {}
        // The settings can come from someone else, and with them the program that they name.
        None if has_folder => writeln!(
            out,
            "not checked: whether that program knows the hook. With `hook --help` after its name, it shows that"
        )?,
        None => return try_program(out, here, &path, started),
    }
    Ok(true)
}

fn is_this_program(path: &Path) -> bool {
    let own = std::env::current_exe().and_then(|own| own.canonicalize());
    own.is_ok_and(|own| path.canonicalize().is_ok_and(|path| path == own))
}

/// Starts the guardlint of the `PATH`, which can be another one than this, and returns whether it knows the hook and its
/// options. With `--help` it only prints, so that this does not count as a run of the hook.
fn try_program(out: &mut impl Write, here: &Path, path: &Path, started: &Started) -> Result<bool> {
    let output = Process::new(path)
        .args(&started.arguments)
        .arg("--help")
        .current_dir(here)
        .stdin(Stdio::null())
        .output();
    let why = match output {
        Ok(output) if output.status.success() => return Ok(true),
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stderr);
            let line = text.lines().find(|line| !line.trim().is_empty());
            line.map_or_else(|| output.status.to_string(), visible)
        }
        Err(error) => error.to_string(),
    };
    writeln!(
        out,
        "problem: that program can't run the hook, perhaps because it is too old: {why}"
    )?;
    Ok(false)
}

/// Says which settings the hook would use, and returns whether they can be used.
fn show_settings(out: &mut impl Write, here: &Path, started: &Started) -> Result<bool> {
    let config = match &started.config {
        Some(file) => Config::from_file(&here.join(file), &guardlint_plugins::sections()),
        None => Config::discover(here, &guardlint_plugins::sections()),
    };
    let checked = config.and_then(|mut config| {
        let file = config.file.clone();
        // Looking must not run the project's code, so this is all that is known of its rules.
        let plugins = config.sections.get("python-plugins");
        let paths = plugins.and_then(|section| section.get("paths")?.as_array());
        for path in paths.into_iter().flatten() {
            let Some(path) = path.as_str() else {
                continue;
            };
            let path = config.root.join(path);
            if !path.exists() {
                bail!(
                    "`python-plugins` names {}, which does not exist",
                    path.display()
                );
            }
        }
        config.no_python_plugins = because_of_option(true);
        Engine::new(config, &guardlint_plugins::all(), &[])?;
        Ok(file)
    });
    match checked {
        Ok(Some(file)) => writeln!(out, "settings: {}", file.display())?,
        Ok(None) => writeln!(out, "settings: none, so the default rules run")?,
        Err(error) => {
            writeln!(out, "problem: {}", reason(&error))?;
            return Ok(false);
        }
    }
    Ok(true)
}

/// Those that Claude Code reads hooks from, the strongest first. An organisation's and those of plugins are left out.
fn settings_files(here: &Path) -> Vec<PathBuf> {
    let own = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".claude")));
    let project = here.join(".claude");
    let mut files = Vec::new();
    if let Some(root) = local_root(here) {
        files.push(root.join(".claude").join("settings.local.json"));
    }
    // Next to one at the root, this one still counts.
    files.push(project.join("settings.local.json"));
    files.push(project.join("settings.json"));
    files.extend(own.map(|folder| folder.join("settings.json")));
    // In the home folder, two of them are the same.
    files.dedup();
    files
}

/// The other folder where Claude Code keeps the local settings: the root of the repository, or of its main checkout
/// in a linked worktree. On Windows and for a repository in the home folder, it does not go there.
fn local_root(here: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    // git also refuses a repository that belongs to someone else, as Claude Code does here.
    let (top, history) = Repository::top_and_history(here).ok()?;
    // The history of a submodule is elsewhere.
    let root = match history.parent() {
        Some(main) if history.ends_with(".git") => main.to_path_buf(),
        _ => top,
    };
    let is_root = |folder: &Path| folder.canonicalize().is_ok_and(|folder| folder == root);
    let is_home = std::env::home_dir().is_some_and(|home| is_root(&home));
    (!is_home && !is_root(here)).then_some(root)
}

/// Why something failed, with what a terminal would act on spelled out. Further lines are set in.
fn reason(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let lines: Vec<String> = text.trim_end().lines().map(visible).collect();
    lines.join("\n  ")
}

/// `None` when there is no such file.
fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
    }
}

/// The settings with the hook wherever it is missing, and what was added.
fn added(text: &str, here: &Path, hook: &str) -> Result<(String, Vec<String>)> {
    let before = found(text, here)?.found;
    // What is set up already may have options that the rest needs too.
    let hook = match before.first() {
        Some(found) => copy(text, found.hooks[found.hook])?,
        None => hook.to_string(),
    };
    let shown = shown(&serde_json::from_str(&hook)?);
    let mut new = text.to_string();
    let mut done = Vec::new();
    for (event, tools) in EVENTS {
        let is_missing = |tool: &&str| {
            !before
                .iter()
                .any(|found| found.event == event && found.tools.contains(tool))
        };
        let missing: Vec<&str> = tools.iter().copied().filter(is_missing).collect();
        if missing.is_empty() {
            continue;
        }
        if member(&new, "hooks")?.is_none() {
            new = insert(&new, &new, r#""hooks": {}"#);
        }
        let hooks = member(&new, "hooks")?.unwrap_or_default();
        if member(hooks, event)?.is_none() {
            new = insert(&new, hooks, &format!("\"{event}\": []"));
        }
        let hooks = member(&new, "hooks")?.unwrap_or_default();
        let groups = member(hooks, event)?.unwrap_or_default();
        let unit = unit(&new);
        let matcher = if missing == [ALWAYS] {
            String::new()
        } else {
            format!("{unit}\"matcher\": \"{}\",\n", missing.join("|"))
        };
        let group = format!(
            "{{\n{matcher}{unit}\"hooks\": [{}]\n}}",
            hook.replace('\n', &format!("\n{unit}"))
        );
        new = insert(&new, groups, &group);
        done.push(format!(
            "added {}",
            describe(event, &missing.join(", "), &shown)
        ));
    }
    Ok((new, done))
}

/// The settings without the hook, and what was removed. An empty list may stay behind.
fn removed(text: &str, here: &Path) -> Result<(String, Vec<String>)> {
    let mut new = text.to_string();
    let mut done = Vec::new();
    loop {
        let all = found(&new, here)?.found;
        let Some(found) = all.first() else {
            break;
        };
        done.push(format!("removed {}", found.line()));
        let next = if found.is_alone {
            cut(&new, &found.groups, found.group)
        } else {
            cut(&new, &found.hooks, found.hook)
        };
        new = next;
    }
    Ok((new, done))
}

/// Every place where the settings have the hook.
fn found<'a>(text: &'a str, here: &Path) -> Result<Hooks<'a>> {
    let mut all = Hooks::default();
    let Some(events) = member(text, "hooks")? else {
        return Ok(all);
    };
    for (event, tools) in EVENTS {
        let Some(groups) = member(events, event)? else {
            continue;
        };
        let groups = elements(groups)?;
        for (group, raw) in groups.iter().enumerate() {
            let Some(hooks) = member(raw, "hooks")? else {
                continue;
            };
            let hooks = elements(hooks)?;
            for hook in 0..hooks.len() {
                let value: Value = serde_json::from_str(hooks[hook])?;
                let shown = shown(&value);
                if !shown.to_ascii_lowercase().contains("guardlint") {
                    continue;
                }
                let started = match started(&value, here) {
                    Ok(started) => started,
                    Err(why) => {
                        let line = format!("`{}` at {event}, because {why},", visible(&shown));
                        all.unknown.push(line);
                        continue;
                    }
                };
                let matcher = member(raw, "matcher")?
                    .map(serde_json::from_str::<String>)
                    .transpose()
                    .context("a `matcher` is not a text")?;
                // Claude Code looks at no matcher there.
                let matcher = matcher.filter(|_| event != AT_END).unwrap_or_default();
                let mut tools = if tools != [ALWAYS] {
                    matched(&matcher, tools)?
                } else if matched(&matcher, &[""])?.is_empty() {
                    // The matcher names kinds of agents.
                    Vec::new()
                } else {
                    tools.to_vec()
                };
                let limit = member(hooks[hook], "if")?
                    .map(|limit| serde_json::from_str(limit).unwrap_or_else(|_| limit.to_string()));
                if let Some(limit) = &limit {
                    // As in `Bash`, which is for all of its calls, and not `Bash(git *)`.
                    tools.retain(|tool| limit.strip_suffix("(*)").unwrap_or(limit) == *tool);
                }
                all.found.push(Found {
                    event,
                    limit: limit.filter(|_| tools.is_empty()),
                    tools,
                    groups: groups.clone(),
                    group,
                    hooks: hooks.clone(),
                    hook,
                    is_alone: hooks.len() == 1,
                    started,
                });
            }
        }
    }
    Ok(all)
}

/// Those of `tools` that a matcher is for, read as Claude Code does.
fn matched(matcher: &str, tools: &[&'static str]) -> Result<Vec<&'static str>> {
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "_- ,|".contains(letter);
    let pattern = if matcher.chars().all(is_plain) {
        None
    } else if matcher == "*" {
        return Ok(tools.to_vec());
    } else {
        let pattern = Regex::new(matcher);
        Some(pattern.with_context(|| {
            format!("could not read the `matcher` of guardlint's hook, `{matcher}`")
        })?)
    };
    let is_matched = |tool: &&str| match &pattern {
        Some(pattern) => pattern.is_match(tool),
        None => {
            matcher.is_empty()
                || matcher
                    .split(['|', ','])
                    .any(|name| name.trim_matches(' ') == *tool)
        }
    };
    Ok(tools.iter().copied().filter(is_matched).collect())
}

impl Found<'_> {
    /// What it runs and when, for a person.
    fn line(&self) -> String {
        let is_about_tools = self.event.starts_with("PostToolUse");
        let tools = match &self.limit {
            Some(limit) if !is_about_tools => {
                format!("nothing, because of its `if`: `{}`", visible(limit))
            }
            None if self.tools.is_empty() && !is_about_tools => "only some agents".to_string(),
            Some(limit) => format!("only some calls, by its `if`: `{}`", visible(limit)),
            None if self.tools.is_empty() => "no tool that changes files".to_string(),
            None => self.tools.join(", "),
        };
        describe(self.event, &tools, &self.started.shown)
    }
}

/// The command of a hook as it stands in the settings, with its arguments.
fn shown(hook: &Value) -> String {
    let arguments = hook.get("args").and_then(Value::as_array);
    let words = hook.get("command").into_iter();
    let words = words.chain(arguments.into_iter().flatten());
    let words: Vec<&str> = words.filter_map(Value::as_str).collect();
    words.join(" ")
}

/// What a hook starts, or why no one can tell whether it works. Only plain forms are known, since anything more would
/// need to understand all that a shell does.
fn started(hook: &Value, here: &Path) -> Result<Started, &'static str> {
    const NOT_PLAIN: &str = "it is more than a plain `guardlint hook`";
    let text = |key| hook.get(key).and_then(Value::as_str);
    let is_on = |key| hook.get(key).and_then(Value::as_bool) == Some(true);
    if text("type") != Some("command") {
        return Err("its `type` is not `command`");
    }
    if is_on("async") && !is_on("asyncRewake") {
        return Err("the agent does not hear of findings with `async`");
    }
    let timeout = hook.get("timeout").and_then(Value::as_f64);
    if timeout.is_some_and(|seconds| seconds <= 0.0) {
        return Err("its `timeout` leaves it no time");
    }
    let command = text("command").unwrap_or_default();
    let arguments = hook.get("args");
    let words = match arguments {
        Some(arguments) => direct_words(command, arguments, here),
        None => shell_words(command, text("shell"), here),
    };
    let words = words.ok_or(NOT_PLAIN)?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (uv, options) = match words.as_slice() {
        [guardlint, "hook", options @ ..] if name(guardlint) == "guardlint" => (None, options),
        [uvx, guardlint, "hook", options @ ..]
            if name(uvx) == "uvx" && guardlint.split('@').next() == Some("guardlint") =>
        {
            (Some(Uv::Tool(guardlint.to_string())), options)
        }
        [uv, "run", "guardlint", "hook", options @ ..] if name(uv) == "uv" => {
            (Some(Uv::Project(None)), options)
        }
        [
            uv,
            "run",
            "--project",
            folder,
            "guardlint",
            "hook",
            options @ ..,
        ] if name(uv) == "uv" => (Some(Uv::Project(Some(folder.to_string()))), options),
        _ => return Err(NOT_PLAIN),
    };
    let options = ["guardlint", "hook"].iter().chain(options);
    let Ok(Cli {
        command: Command::Hook { config, .. },
    }) = Cli::try_parse_from(options)
    else {
        return Err("`guardlint hook` does not know its options");
    };
    Ok(Started {
        shown: shown(hook),
        program: words[0].to_string(),
        arguments: words[1..].iter().map(ToString::to_string).collect(),
        uv,
        config,
        is_direct: arguments.is_some(),
    })
}

/// The words of a command that no shell reads. Claude Code fills in the folder. `None` when an argument is not a text.
fn direct_words(command: &str, arguments: &Value, here: &Path) -> Option<Vec<String>> {
    let here = here.to_string_lossy();
    let words = std::iter::once(Some(command));
    words
        .chain(arguments.as_array()?.iter().map(Value::as_str))
        .map(|word| Some(word?.replace("${CLAUDE_PROJECT_DIR}", &here)))
        .collect()
}

/// The words of a command for a shell. `None` when it has anything that is not sure to be plain words for that shell.
fn shell_words(command: &str, shell: Option<&str>, here: &Path) -> Option<Vec<String>> {
    let is_powershell = match shell {
        Some("powershell") => true,
        Some("bash") => false,
        // It is what Claude Code falls back to on Windows.
        None => cfg!(windows) && command.contains("$env:"),
        Some(_) => return None,
    };
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut rest = command.trim();
    while let Some(letter) = rest.chars().next() {
        let after = &rest[letter.len_utf8()..];
        let is_plain = letter.is_alphanumeric() || "/._-:=+@%~".contains(letter);
        // PowerShell takes a line that starts so for a value, and not for a command.
        if is_powershell && words.is_empty() && "\"'$".contains(letter) {
            return None;
        }
        match quote {
            Some(open) if open == letter => quote = None,
            // Whether it stands for itself there depends on who reads it first.
            Some('\'') if letter == '$' => return None,
            Some('\'') => word.get_or_insert_default().push(letter),
            _ if letter == '$' => {
                let (value, after) = variable(after, here, is_powershell)?;
                if quote.is_none() && !is_powershell && value.contains(char::is_whitespace) {
                    return None;
                }
                word.get_or_insert_default().push_str(&value);
                rest = after;
                continue;
            }
            Some(_) => {
                let is_escape = letter == '\\'
                    && !is_powershell
                    && after.starts_with(['"', '$', '\\', '`', '\n']);
                if letter == '`' || is_escape {
                    return None;
                }
                word.get_or_insert_default().push(letter);
            }
            None if letter == ' ' || letter == '\t' => words.extend(word.take()),
            None if letter == '"' || letter == '\'' => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            None if letter == '~' && word.is_none() => {
                if is_powershell || !after.starts_with('/') {
                    return None;
                }
                word = Some(std::env::home_dir()?.to_str()?.to_string());
            }
            None if is_plain || (letter == '\\' && is_powershell) => {
                word.get_or_insert_default().push(letter);
            }
            None => return None,
        }
        rest = after;
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

/// The value of the variable that `text` starts with, after its `$`, and what follows it. `None` for all but the few
/// that are known.
fn variable<'a>(text: &'a str, here: &Path, is_powershell: bool) -> Option<(String, &'a str)> {
    let project = here.to_string_lossy().into_owned();
    let home = std::env::home_dir()?.to_string_lossy().into_owned();
    for (name, value) in [("CLAUDE_PROJECT_DIR", project), ("HOME", home)] {
        if let Some(after) = text.strip_prefix(&format!("{{{name}}}")) {
            return Some((value, after));
        }
        let text = match (is_powershell, name) {
            (true, "CLAUDE_PROJECT_DIR") => text.strip_prefix("env:"),
            _ => Some(text),
        };
        let after = text.and_then(|text| text.strip_prefix(name));
        let goes_on = |letter: char| letter.is_alphanumeric() || letter == '_';
        if let Some(after) = after.filter(|after| !after.starts_with(goes_on)) {
            return Some((value, after));
        }
    }
    None
}

/// The name of a program without its folder and in lower case, as in `C:\tools\Guardlint.EXE`.
fn name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(name)
}

enum Program {
    Runs(PathBuf),
    /// In the terminal, and so for the agent, it is not on the PATH.
    OnlyWithUv,
    Missing,
}

/// Where a program is, going by the PATH of this command. Without a shell, Windows starts no scripts.
fn on_path(here: &Path, program: &str, is_direct: bool) -> Program {
    let endings: &[&str] = match (cfg!(windows), is_direct) {
        (true, true) => &["", ".exe"],
        (true, false) => &["", ".exe", ".cmd", ".bat"],
        (false, _) => &[""],
    };
    let look_in = |program: &str, folders: &[PathBuf]| {
        let mut paths = folders.iter().flat_map(|folder| {
            endings
                .iter()
                .map(move |ending| folder.join(format!("{program}{ending}")))
        });
        paths.find(|path| is_program(path))
    };
    if program.contains(['/', '\\']) {
        // Git Bash writes `C:/tools` as `/c/tools`.
        let drive = program
            .strip_prefix('/')
            .and_then(|rest| rest.split_once('/'))
            .filter(|(drive, _)| cfg!(windows) && !is_direct && drive.len() == 1);
        let folder = match drive {
            Some((drive, _)) => PathBuf::from(format!("{drive}:/")),
            None => here.to_path_buf(),
        };
        let program = drive.map_or(program, |(_, rest)| rest);
        return look_in(program, &[folder]).map_or(Program::Missing, Program::Runs);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let (from_uv, own) = folders.split_at(added_by_uv(&folders));
    match look_in(program, own) {
        Some(path) => Program::Runs(path),
        None if look_in(program, from_uv).is_some() => Program::OnlyWithUv,
        None => Program::Missing,
    }
}

/// How many folders at the start of the PATH are there only because `uv run` or `uvx` started this program: up to the
/// one with this program.
fn added_by_uv(folders: &[PathBuf]) -> usize {
    let own = std::env::current_exe().and_then(|program| program.canonicalize());
    let Some(own) = own
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    else {
        return 0;
    };
    // The variable is also there for a guardlint of the terminal, when uv started that. Then it is in no environment.
    let is_in_environment = own.with_file_name("pyvenv.cfg").is_file();
    if std::env::var_os("UV").is_none() || !is_in_environment {
        return 0;
    }
    let is_own = |folder: &PathBuf| folder.canonicalize().is_ok_and(|folder| folder == own);
    folders.iter().position(is_own).map_or(0, |index| index + 1)
}

fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    let may_run = |about: &std::fs::Metadata| about.permissions().mode() & 0o111 != 0;
    #[cfg(not(unix))]
    let may_run = |_: &std::fs::Metadata| true;
    path.metadata()
        .is_ok_and(|about| about.is_file() && may_run(&about))
}

fn describe(event: &str, tools: &str, shown: &str) -> String {
    let tools = if tools == ALWAYS {
        String::new()
    } else {
        format!(" for {tools}")
    };
    format!("`{}` at {event}{tools}", visible(shown))
}

fn ago(time: SystemTime) -> String {
    // A clock that was set back makes it seem to be in the future.
    let seconds = time.elapsed().unwrap_or_default().as_secs();
    let (number, unit) = match seconds {
        0..60 => (seconds, "second"),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    let number = usize::try_from(number).unwrap_or(usize::MAX);
    format!("{} ago", count(number, unit))
}

/// The value of a key, as it is written in `object`. Of a key that is there twice, the last counts, as in
/// JavaScript.
fn member<'a>(object: &'a str, key: &str) -> Result<Option<&'a str>> {
    let members: BTreeMap<String, &'a RawValue> = serde_json::from_str(object)
        .with_context(|| format!("could not look for `{key}` in the settings"))?;
    Ok(members.get(key).map(|value| value.get()))
}

/// What is in a list, as it is written there.
fn elements(list: &str) -> Result<Vec<&str>> {
    let elements: Vec<&RawValue> =
        serde_json::from_str(list).context("the settings for hooks are not as expected")?;
    Ok(elements.into_iter().map(RawValue::get).collect())
}

/// Where `part` starts, which has to be a part of `text` itself.
fn start_of(text: &str, part: &str) -> usize {
    part.as_ptr() as usize - text.as_ptr() as usize
}

/// The white space that the line with this place starts with.
fn indent_at(text: &str, place: usize) -> &str {
    let start = text[..place].rfind('\n').map_or(0, |end| end + 1);
    let line = &text[start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// The white space for one level, which the first line inside has.
fn unit(text: &str) -> &str {
    text.lines()
        .map(|line| &line[..line.len() - line.trim_start_matches([' ', '\t']).len()])
        .find(|indent| !indent.is_empty())
        .unwrap_or("  ")
}

/// A hook as it is written, but starting at the edge, and without what limits it to some calls of other tools.
fn copy(text: &str, hook: &str) -> Result<String> {
    let mut value: Value = serde_json::from_str(hook)?;
    if let Some(fields) = value.as_object_mut()
        && fields.remove("if").is_some()
    {
        return Ok(value.to_string());
    }
    let indent = indent_at(text, start_of(text, hook));
    let lines: Vec<&str> = hook
        .lines()
        .map(|line| line.strip_prefix(indent).unwrap_or(line))
        .collect();
    Ok(lines.join("\n"))
}

/// `text` with one more item at the end of `container`, an object or a list that is a part of it.
fn insert(text: &str, container: &str, item: &str) -> String {
    let container = container.trim();
    let start = start_of(text, container);
    let close = start + container.len() - 1;
    let end = text[..close].trim_end().len();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let base = indent_at(text, close);
    let inner = format!("{newline}{base}{}", unit(text));
    let comma = if end == start + 1 { "" } else { "," };
    let item = item.replace('\n', &inner);
    let rest = &text[end..];
    let is_open = text[end..close].contains('\n');
    let last = if is_open {
        String::new()
    } else {
        format!("{newline}{base}")
    };
    let rest = if is_open { rest } else { &text[close..] };
    format!("{}{comma}{inner}{item}{last}{rest}", &text[..end])
}

/// `text` without one of the items of a list in it.
fn cut(text: &str, items: &[&str], index: usize) -> String {
    let start = |index: usize| start_of(text, items[index]);
    let end = |index: usize| start(index) + items[index].len();
    let (from, to) = if index > 0 {
        (end(index - 1), end(index))
    } else if items.len() > 1 {
        (start(0), start(1))
    } else {
        // With the white space around it, so that `[]` is left.
        let after = &text[end(0)..];
        (
            text[..start(0)].trim_end().len(),
            text.len() - after.trim_start().len(),
        )
    };
    format!("{}{}", &text[..from], &text[to..])
}
