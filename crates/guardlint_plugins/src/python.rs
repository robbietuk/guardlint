//! Rules written in Python, run in a separate process.
//!
//! The process starts once, describes its rules, and later gets each rule's items in one
//! batch. Only code that a rule asked for is sent, which is what keeps this fast.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use guardlint_core::ast::ArgOrKeyword;
use guardlint_core::{
    Decision, Deferred, Environment, FileContext, Plugin, PluginConfig, Reporter, Resolution, Rule,
    RuleInfo, Span, Target, TextRange, TextSize, Use,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;

/// The Python side travels inside the program, so the project does not have to install it.
const PACKAGE: [(&str, &str); 2] = [
    (
        "__init__.py",
        include_str!("../../../python/guardlint/__init__.py"),
    ),
    (
        "_host.py",
        include_str!("../../../python/guardlint/_host.py"),
    ),
];
const START: &str =
    "import sys; sys.path.insert(0, sys.argv[1]); from guardlint._host import main; main()";

pub struct Python;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Section {
    /// Files, or folders of files, relative to the configuration.
    paths: Vec<PathBuf>,
}

impl Plugin for Python {
    fn name(&self) -> &str {
        "python"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let Some(section) = config.section::<Section>("python-plugins")? else {
            return Ok(Vec::new());
        };
        let environment = config.environment();
        let files = plugin_files(&environment.root, &section.paths)?;
        let mut worker = Worker::start(environment)?;
        let described: Described = worker.ask(&json!({ "load": files }))?;
        if described.rules.is_empty() {
            bail!(
                "`python-plugins` leads to no rules. A rule is a function with `@rule` or \
                 `@file_rule`, in a file whose name does not start with `_`."
            );
        }
        let worker = Arc::new(Mutex::new(worker));
        Ok(described
            .rules
            .into_iter()
            .map(|rule| -> Box<dyn Rule> {
                Box::new(PythonRule {
                    targets: rule
                        .uses
                        .into_iter()
                        .map(|name| Target {
                            name,
                            report_unknown: rule.unknown,
                        })
                        .collect(),
                    info: RuleInfo {
                        name: rule.name,
                        summary: rule.summary,
                        help: rule.help,
                        default: true,
                        bad: rule.bad,
                        good: rule.good,
                    },
                    worker: worker.clone(),
                })
            })
            .collect())
    }
}

fn plugin_files(root: &Path, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in paths {
        let path = root.join(path);
        if path.is_file() {
            files.push(path);
        } else if path.is_dir() {
            let mut inside = Vec::new();
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?.path();
                let name = entry.file_name().unwrap_or_default().to_string_lossy();
                if name.ends_with(".py") && !name.starts_with('_') {
                    inside.push(entry);
                }
            }
            inside.sort();
            files.append(&mut inside);
        } else {
            bail!("no such file or folder: {}", path.display());
        }
    }
    Ok(files)
}

#[derive(Deserialize)]
struct Described {
    rules: Vec<DescribedRule>,
}

#[derive(Deserialize)]
struct DescribedRule {
    name: String,
    summary: String,
    help: String,
    uses: Vec<String>,
    unknown: bool,
    bad: Vec<String>,
    good: Vec<String>,
}

#[derive(Deserialize)]
struct Answer {
    found: Vec<Found>,
}

#[derive(Deserialize)]
struct Found {
    item: usize,
    span: Option<Span>,
    message: String,
}

/// The Python process.
struct Worker {
    process: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    _package: TempDir,
}

impl Worker {
    fn start(environment: &Environment) -> Result<Self> {
        let folder = tempfile::tempdir()?;
        let package = folder.path().join("guardlint");
        std::fs::create_dir(&package)?;
        for (name, text) in PACKAGE {
            std::fs::write(package.join(name), text)?;
        }
        let python = interpreter(environment);
        let mut process = Command::new(&python)
            .arg("-I")
            // A cache next to the rules would clutter the project, and can be out of date.
            .arg("-X")
            .arg(format!(
                "pycache_prefix={}",
                folder.path().join("cache").display()
            ))
            .args(["-c", START])
            .arg(folder.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "Python rules need Python, and `{}` did not start",
                    python.display()
                )
            })?;
        let output = process.stdout.take().context("the output was piped")?;
        Ok(Self {
            input: process.stdin.take(),
            output: BufReader::new(output),
            process,
            _package: folder,
        })
    }

    fn ask<T: for<'de> Deserialize<'de>>(&mut self, request: &Value) -> Result<T> {
        const STOPPED: &str = "the Python process that runs the rules stopped";
        let input = self.input.as_mut().context(STOPPED)?;
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        input
            .write_all(&line)
            .and_then(|()| input.flush())
            .context(STOPPED)?;
        let mut answer = String::new();
        self.output.read_line(&mut answer).context(STOPPED)?;
        if answer.is_empty() {
            bail!(STOPPED);
        }
        let answer: Value = serde_json::from_str(&answer)?;
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            bail!("a Python rule raised an error:\n{}", error.trim_end());
        }
        Ok(serde_json::from_value(answer)?)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing its input ends the loop. Nothing is left to report if it is already gone.
        drop(self.input.take());
        let _ = self.process.wait();
    }
}

fn interpreter(environment: &Environment) -> PathBuf {
    let inside = if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    };
    match &environment.prefix {
        Some(prefix) => prefix.join(inside),
        None if cfg!(windows) => "python".into(),
        None => "python3".into(),
    }
}

struct PythonRule {
    info: RuleInfo,
    targets: Vec<Target>,
    worker: Arc<Mutex<Worker>>,
}

impl Rule for PythonRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, file: &FileContext, found: &Use, report: &mut Reporter) {
        let arguments: Vec<Value> = found.call.map_or_else(Vec::new, |call| {
            call.arguments
                .iter_source_order()
                .map(|argument| {
                    let (value, keyword) = match argument {
                        ArgOrKeyword::Arg(value) => (value, None),
                        ArgOrKeyword::Keyword(keyword) => (
                            &keyword.value,
                            keyword.arg.as_ref().map(|name| name.as_str()),
                        ),
                    };
                    json!({
                        "text": file.text(value),
                        "type": file.type_name(value),
                        "keyword": keyword,
                    })
                })
                .collect()
        });
        let span = file.span(found.range);
        report.defer(
            found.range,
            json!({
                "path": file.path(),
                "line": span.line,
                "column": span.column,
                "name": found.target.name,
                "text": file.text(found.range),
                "certain": found.resolution != Resolution::Unknown,
                "is_call": found.call.is_some(),
                "arguments": arguments,
            }),
        );
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if self.targets.is_empty() {
            report.defer(
                TextRange::empty(TextSize::default()),
                json!({ "path": file.path(), "source": file.source() }),
            );
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let items: Vec<&Value> = deferred.iter().map(|item| &item.payload).collect();
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| anyhow::anyhow!("another rule crashed"))?;
        let kind = if self.targets.is_empty() {
            "files"
        } else {
            "uses"
        };
        let answer: Answer = worker.ask(&json!({ "run": self.info.name, kind: items }))?;
        Ok(answer
            .found
            .into_iter()
            .map(|found| Decision {
                item: found.item,
                span: found.span,
                message: found.message,
            })
            .collect())
    }
}
