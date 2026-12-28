//! `guardlint setup`, which puts `guardlint hook` into the settings of a coding agent and shows whether it runs.
//!
//! The settings are those of <https://code.claude.com/docs/en/hooks>. Changes are made in the text of the file, so
//! that everything else in it stays as it was written.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use guardlint_core::{Config, Engine, Repository};
use regex::Regex;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::because_of_option;
use crate::output::{count, visible};

/// When the hook has to run, and after which tools.
const EVENTS: [(&str, &[&str]); 2] = [
    (
        "PostToolUse",
        &["Edit", "Write", "NotebookEdit", "Bash", "PowerShell"],
    ),
    ("PostToolUseFailure", &["Bash", "PowerShell"]),
];

const PLAIN: &str = r#"{ "type": "command", "command": "guardlint hook" }"#;
/// Without a shell, so that it is the same on Windows. Claude Code fills in the folder.
const WITH_UV: &str = r#"{ "type": "command", "command": "uv", "args": ["run", "--project", "${CLAUDE_PROJECT_DIR}", "guardlint", "hook"] }"#;

/// Which change to make to the settings.
#[derive(Clone, Copy)]
pub(crate) enum Change {
    Add { with_uv: bool },
    Remove,
}

/// `guardlint hook` as it stands in the settings.
struct Found<'a> {
    event: &'static str,
    tools: Vec<&'static str>,
    /// The list of the event, and where in it the group is that holds the hook.
    groups: Vec<&'a str>,
    group: usize,
    /// The list in that group, and where in it the hook is.
    hooks: Vec<&'a str>,
    hook: usize,
    is_alone: bool,
    words: Vec<String>,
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
        Change::Add { with_uv } => added(body, if with_uv { WITH_UV } else { PLAIN }),
        Change::Remove => removed(body),
    }
    .with_context(|| format!("{} was left as it is", path.display()))?;
    if is_dry_run {
        write!(out, "{mark}{new}")?;
        return Ok(());
    }
    if done.is_empty() {
        writeln!(out, "nothing to change in {}", path.display())?;
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("could not create {}", folder.display()))?;
    }
    std::fs::write(&path, format!("{mark}{new}"))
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
    let mut commands: Vec<Vec<String>> = Vec::new();
    let mut is_off = None;
    // The first that says whether hooks are off decides.
    for path in settings_files(here) {
        let look = || -> Result<_> {
            let Some(text) = read(&path)? else {
                return Ok(None);
            };
            let body = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let is_off = member(body, "disableAllHooks")?.map(|value| value == "true");
            let found: Vec<_> = found(body)?
                .into_iter()
                .map(|found| (found.event, found.tools, found.words))
                .collect();
            Ok(Some((is_off, found)))
        };
        let (off_here, found) = match look() {
            Ok(Some(settings)) => settings,
            Ok(None) => continue,
            Err(error) => {
                is_fine = false;
                writeln!(
                    out,
                    "problem: {}: {}",
                    path.display(),
                    visible(&format!("{error:#}"))
                )?;
                continue;
            }
        };
        is_off = is_off.or(off_here.map(|is_off| (is_off, path.clone())));
        for (event, tools, words) in found {
            writeln!(
                out,
                "hook: {} in {}",
                describe(event, &tools, &words),
                path.display()
            )?;
            for (other, missing) in &mut missing {
                missing.retain(|tool| *other != event || !tools.contains(tool));
            }
            if !commands.contains(&words) {
                commands.push(words);
            }
        }
    }
    for (event, tools) in missing.iter().filter(|(_, tools)| !tools.is_empty()) {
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
    for words in &commands {
        if let Some(program) = words.first().filter(|word| is_known(word)) {
            let shown = visible(program);
            if let Some(path) = on_path(here, program) {
                writeln!(out, "program: {}", path.display())?;
            } else {
                is_fine = false;
                writeln!(out, "problem: `{shown}` was not found on the PATH")?;
            }
        }
        is_fine &= show_settings(out, here, chosen(words))?;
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

/// Says which settings the hook would use, and returns whether they can be used.
fn show_settings(out: &mut impl Write, here: &Path, chosen: Option<&str>) -> Result<bool> {
    let config = match chosen {
        Some(file) => Config::from_file(&here.join(file)),
        None => Config::discover(here),
    };
    let checked = config.and_then(|mut config| {
        let file = config.file.clone();
        // Looking must not run the project's code.
        config.no_python_plugins = because_of_option(true);
        Engine::new(config, &guardlint_plugins::all(), &[])?;
        Ok(file)
    });
    match checked {
        Ok(Some(file)) => writeln!(out, "settings: {}", file.display())?,
        Ok(None) => writeln!(out, "settings: none, so the default rules run")?,
        Err(error) => {
            writeln!(out, "problem: {}", visible(&format!("{error:#}")))?;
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
    let mut files = vec![
        project.join("settings.local.json"),
        project.join("settings.json"),
    ];
    files.extend(own.map(|folder| folder.join("settings.json")));
    // In the home folder, two of them are the same.
    files.dedup();
    files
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
fn added(text: &str, hook: &str) -> Result<(String, Vec<String>)> {
    let before = found(text)?;
    // What is set up already may have options that the rest needs too.
    let hook = match before.first() {
        Some(found) => copy(text, found.hooks[found.hook])?,
        None => hook.to_string(),
    };
    let words = words(&serde_json::from_str(&hook)?);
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
        let group = format!(
            "{{\n{unit}\"matcher\": \"{}\",\n{unit}\"hooks\": [{}]\n}}",
            missing.join("|"),
            hook.replace('\n', &format!("\n{unit}"))
        );
        new = insert(&new, groups, &group);
        done.push(format!("added {}", describe(event, &missing, &words)));
    }
    Ok((new, done))
}

/// The settings without the hook, and what was removed. An empty list may stay behind.
fn removed(text: &str) -> Result<(String, Vec<String>)> {
    let mut new = text.to_string();
    let mut done = Vec::new();
    loop {
        let all = found(&new)?;
        let Some(found) = all.first() else {
            break;
        };
        let line = describe(found.event, &found.tools, &found.words);
        done.push(format!("removed {line}"));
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
fn found(text: &str) -> Result<Vec<Found<'_>>> {
    let mut all = Vec::new();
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
            let commands = hooks
                .iter()
                .map(|hook| Ok(words(&serde_json::from_str(hook)?)))
                .collect::<Result<Vec<_>>>()?;
            for (hook, words) in commands.iter().enumerate() {
                if place(words).is_none() {
                    continue;
                }
                let matcher = member(raw, "matcher")?
                    .map(serde_json::from_str::<String>)
                    .transpose()
                    .context("a `matcher` is not a text")?;
                all.push(Found {
                    event,
                    tools: matched(matcher.as_deref().unwrap_or_default(), tools)?,
                    groups: groups.clone(),
                    group,
                    hooks: hooks.clone(),
                    hook,
                    is_alone: hooks.len() == 1,
                    words: words.clone(),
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

/// The program and its arguments, without quotes.
fn words(hook: &Value) -> Vec<String> {
    let Some(command) = hook.get("command").and_then(Value::as_str) else {
        return Vec::new();
    };
    if let Some(arguments) = hook.get("args").and_then(Value::as_array) {
        let arguments = arguments.iter().filter_map(Value::as_str);
        return std::iter::once(command)
            .chain(arguments)
            .map(str::to_string)
            .collect();
    }
    let (mut words, mut word, mut quote) = (Vec::new(), String::new(), None);
    for letter in command.chars() {
        match quote {
            Some(open) if open == letter => quote = None,
            None if letter == '"' || letter == '\'' => quote = Some(letter),
            None if letter.is_whitespace() => words.push(std::mem::take(&mut word)),
            _ => word.push(letter),
        }
    }
    words.push(word);
    words.retain(|word| !word.is_empty());
    words
}

/// Where in a command `guardlint hook` starts.
fn place(words: &[String]) -> Option<usize> {
    words.windows(2).position(|pair| {
        // As in `guardlint hook; exit $?`.
        name(&pair[0]) == "guardlint" && pair[1].trim_end_matches([';', ')']) == "hook"
    })
}

/// The name of a program without its folder, as in `C:\tools\guardlint.exe` or `guardlint@latest`.
fn name(program: &str) -> &str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.split('@').next().unwrap_or(name);
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Whether this is a program that can be looked for, and not a part of a script or a path with a variable.
fn is_known(program: &str) -> bool {
    matches!(name(program), "guardlint" | "uv" | "uvx") && !program.contains(['$', '~'])
}

/// The settings that a command names with `--config`.
fn chosen(words: &[String]) -> Option<&str> {
    let options = &words[place(words)? + 2..];
    options.iter().enumerate().find_map(|(index, option)| {
        if option == "--config" {
            options.get(index + 1).map(String::as_str)
        } else {
            option.strip_prefix("--config=")
        }
    })
}

/// Where a program is, going by the PATH of this command.
fn on_path(here: &Path, program: &str) -> Option<PathBuf> {
    let folders = if program.contains(['/', '\\']) {
        vec![here.to_path_buf()]
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?).collect()
    };
    let endings: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    folders
        .iter()
        .flat_map(|folder| {
            endings
                .iter()
                .map(move |ending| folder.join(format!("{program}{ending}")))
        })
        .find(|path| path.is_file())
}

fn describe(event: &str, tools: &[&str], words: &[String]) -> String {
    format!(
        "`{}` at {event} for {}",
        visible(&words.join(" ")),
        if tools.is_empty() {
            "no tool that changes files".to_string()
        } else {
            tools.join(", ")
        }
    )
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
