//! Rules written in Python, run in a separate process.
//!
//! The process starts once, describes its rules, and later gets each rule's items in one
//! batch. Only code that a rule asked for is sent, which is what keeps this fast.
//!
//! Each request has a time limit. The process also ends itself when guardlint is gone: its
//! input closes then, however guardlint was stopped. See `_host.py`.

use std::io::{BufRead, BufReader, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use guardlint_core::{
    Decision, Deferred, Environment, FileContext, Plugin, PluginConfig, Reporter, Resolution, Rule,
    RuleInfo, Target, TextRange, TextSize, Use,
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

/// Seconds. Long enough for a slow import or a large project.
const TIME_LIMIT: NonZeroU16 = NonZeroU16::new(60).expect("60 is not 0");
/// How long an idle process gets to end by itself.
const ENDING: Duration = Duration::from_secs(1);

pub(crate) struct Python;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Section {
    /// Files, or folders of files, relative to the configuration.
    paths: Vec<PathBuf>,
    /// Seconds for loading one file, or for one rule to check the project.
    time_limit: Option<NonZeroU16>,
}

impl Plugin for Python {
    fn name(&self) -> &'static str {
        "python"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let Some(section) = config.section::<Section>("python-plugins")? else {
            return Ok(Vec::new());
        };
        let environment = config.environment();
        let files = plugin_files(&environment.root, &section.paths)?;
        let limit = section.time_limit.unwrap_or(TIME_LIMIT);
        let mut worker = Worker::start(environment, limit)?;
        let mut rules = Vec::new();
        for file in files {
            let described: Described = worker
                .ask(json!({ "load": file }))
                .with_context(|| format!("could not load {}", file.display()))?;
            rules.extend(described.rules);
        }
        if rules.is_empty() {
            bail!(
                "`python-plugins` leads to no rules. A rule is a function with `@rule` or \
                 `@file_rule`, in a file whose name does not start with `_`."
            );
        }
        let worker = Arc::new(Mutex::new(worker));
        Ok(rules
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
    found: Vec<Decision>,
}

/// The Python process.
struct Worker {
    process: Child,
    /// Gone once there is nothing left to ask.
    requests: Option<Sender<Vec<u8>>>,
    answers: Receiver<std::io::Result<String>>,
    limit: NonZeroU16,
    _package: TempDir,
}

impl Worker {
    fn start(environment: &Environment, limit: NonZeroU16) -> Result<Self> {
        let folder = tempfile::tempdir()?;
        let package = folder.path().join("guardlint");
        std::fs::create_dir(&package)?;
        for (name, text) in PACKAGE {
            std::fs::write(package.join(name), text)?;
        }
        let python = interpreter(environment);
        let mut process = Command::new(&python)
            // Unbuffered, so that what a rule printed is seen even if the rule is stopped.
            .args(["-I", "-u"])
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
        let input = process.stdin.take().context("the input was piped")?;
        let output = process.stdout.take().context("the output was piped")?;
        let (requests, to_send) = channel();
        let (received, answers) = channel();
        // Reading and writing pipes has no time limit of its own, but waiting for a thread does.
        std::thread::spawn(move || converse(input, output, &to_send, &received));
        Ok(Self {
            process,
            requests: Some(requests),
            answers,
            limit,
            _package: folder,
        })
    }

    fn ask<T: for<'de> Deserialize<'de>>(&mut self, mut request: Value) -> Result<T> {
        const STOPPED: &str = "the Python process that runs the rules stopped";
        request["limit"] = self.limit.get().into();
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');
        let requests = self.requests.as_ref().context(STOPPED)?;
        requests.send(line).context(STOPPED)?;
        let limit = Duration::from_secs(self.limit.get().into());
        let answer = match self.answers.recv_timeout(limit) {
            Ok(answer) => answer.context(STOPPED)?,
            Err(RecvTimeoutError::Disconnected) => bail!(STOPPED),
            Err(RecvTimeoutError::Timeout) => {
                // Later rules can't be asked either.
                self.requests = None;
                self.process.kill()?;
                bail!(
                    "it was stopped at the time limit of {}s. Look for a loop that never ends, \
                     or raise `time-limit` in `python-plugins`.",
                    self.limit
                );
            }
        };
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
        // This closes its input, which ends it. That closes its output, which ends the thread.
        self.requests = None;
        let _ = self.answers.recv_timeout(ENDING);
        // Nothing is left to report if it is already gone.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Sends each request and reads its answer, until there are no more requests.
fn converse(
    mut input: ChildStdin,
    output: ChildStdout,
    requests: &Receiver<Vec<u8>>,
    answers: &Sender<std::io::Result<String>>,
) {
    let mut output = BufReader::new(output);
    let mut read = || {
        let mut answer = String::new();
        output.read_line(&mut answer).map(|_| answer)
    };
    for request in requests {
        let answer = input
            .write_all(&request)
            .and_then(|()| input.flush())
            .and_then(|()| read());
        if answers.send(answer).is_err() {
            return;
        }
    }
    drop(input);
    // There is no answer to come, so this returns when the process has ended.
    let _ = read();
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
        let arguments: Vec<Value> = found
            .call
            .into_iter()
            .flat_map(|call| call.arguments.iter_source_order())
            .map(|argument| {
                let value = argument.value();
                let keyword = argument.as_keyword().and_then(|named| named.arg.as_deref());
                json!({
                    "text": file.text(value),
                    "type": file.type_name(value),
                    "keyword": keyword,
                })
            })
            .collect();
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
        let answer: Answer = worker.ask(json!({ "run": self.info.name, kind: items }))?;
        Ok(answer.found)
    }
}
