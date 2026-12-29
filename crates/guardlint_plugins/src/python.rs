//! Rules written in Python, run in a separate process.
//!
//! The process starts once, describes its rules, and later gets each rule's items in one
//! batch. Only code that a rule asked for is sent, which is what keeps this fast. Rules about
//! whole files run together on some of the files at a time, so that each file is sent and parsed
//! once, and the syntax trees of a large project are never all in memory.
//!
//! Each request has a time limit. The process also ends itself when guardlint is gone: its
//! input closes then, however guardlint was stopped. See `_host.py`.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, IsTerminal, PipeReader, PipeWriter, Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Error, Result, anyhow, bail};
use guardlint_core::ast::token::TokenKind;
use guardlint_core::{
    Decision, Deferred, Environment, FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule,
    RuleInfo, Span, Target, TextRange, TextSize, UnknownObject, Use,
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
const START: &str = "import sys
if sys.version_info < (3, 9):
    sys.exit(f'Rules in Python need Python 3.9 or newer. {sys.executable} is {sys.version.split()[0]}.')
sys.path.insert(0, sys.argv[1])
from guardlint._host import main
main()";

/// Seconds. Long enough for a slow import or a large project.
const TIME_LIMIT: NonZeroU16 = NonZeroU16::new(60).expect("60 is not 0");
/// How long an idle process gets to end by itself.
const ENDING: Duration = Duration::from_secs(1);
/// Bytes of source code that rules about files get at a time. A syntax tree takes about 30 times
/// as much memory.
const BATCH: usize = 8 * 1024 * 1024;

pub(crate) struct Python;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Section {
    /// Files, or folders with files in them at any depth, relative to the configuration.
    paths: Vec<PathBuf>,
    /// Seconds for loading one file, or for one rule to check the project.
    time_limit: Option<NonZeroU16>,
}

impl Plugin for Python {
    fn name(&self) -> &'static str {
        "python"
    }

    fn sections(&self) -> &'static [&'static str] {
        &["python-plugins"]
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let Some(section) = config.section::<Section>("python-plugins")? else {
            return Ok(Vec::new());
        };
        if config.no_python_plugins() {
            return Ok(Vec::new());
        }
        let environment = config.environment();
        let root = environment.root.clone();
        let mut empty = Vec::new();
        let files = plugin_files(&root, &section.paths, &mut empty)?;
        let limit = section.time_limit.unwrap_or(TIME_LIMIT);
        let mut worker = Worker::start(environment, limit)?;
        let mut rules = Vec::new();
        for file in files {
            let described: Described = worker
                .ask(json!({ "load": file.path, "top": file.top }))
                .with_context(|| format!("could not load {}", file.path.display()))?;
            if !described.has_rules {
                if file.is_named {
                    bail!(
                        "`{}` has no rules, although `python-plugins` names it. {A_RULE_IS}",
                        shown(&root, &file.path)
                    );
                }
                empty.push(file.path);
            }
            rules.extend(described.rules);
        }
        if rules.is_empty() {
            bail!("`python-plugins` leads to no rules. {A_RULE_IS}");
        }
        for path in empty {
            config.note(format!(
                "`{}` has no rules, although it is in `python-plugins`. {A_RULE_IS} Start the name of a \
                 file or folder that only helps the rules with `_`.",
                shown(&root, &path)
            ));
        }
        let shared = Arc::new(Mutex::new(Shared {
            worker,
            files: BTreeMap::new(),
            answers: BTreeMap::new(),
            failed: BTreeMap::new(),
            stopped_by: None,
        }));
        Ok(rules
            .into_iter()
            .map(|rule| -> Box<dyn Rule> {
                Box::new(PythonRule {
                    whole_files: rule.whole_files,
                    classes: rule.classes,
                    targets: rule
                        .uses
                        .into_iter()
                        .map(|name| Target {
                            unknown: if rule.unknown {
                                UnknownObject::Likely
                            } else {
                                UnknownObject::Ignore
                            },
                            ..Target::new(name)
                        })
                        .collect(),
                    info: RuleInfo {
                        name: rule.name,
                        summary: rule.summary,
                        help: rule.help,
                        default: true,
                        needs_python: None,
                        until_python: None,
                        bad: rule.bad,
                        good: rule.good,
                    },
                    shared: shared.clone(),
                })
            })
            .collect())
    }
}

const A_RULE_IS: &str = "A rule is a function with `@rule` or `@file_rule`, in a file whose name does \
                         not start with `_`.";

struct PluginFile {
    path: PathBuf,
    /// The folder that the settings name, which its imports can reach, or else the one that it is in.
    top: PathBuf,
    /// Whether the settings name it, and not only a folder that it is in.
    is_named: bool,
}

fn shown(root: &Path, path: &Path) -> String {
    let path = path.strip_prefix(root).unwrap_or(path);
    path.display().to_string()
}

/// Each file once, those further up first, since they may import the others. Folders that hold none are
/// added to `empty`.
fn plugin_files(
    root: &Path,
    paths: &[PathBuf],
    empty: &mut Vec<PathBuf>,
) -> Result<Vec<PluginFile>> {
    let mut files: Vec<PluginFile> = Vec::new();
    for path in paths {
        // Without a `.` in it, so that each path is written in one way.
        let path: PathBuf = root.join(path).components().collect();
        let is_named = path.is_file();
        let mut top = path.clone();
        let found = if is_named {
            top.pop();
            vec![path]
        } else if path.is_dir() {
            let mut inside = Vec::new();
            add_files_in(&path, &mut inside)?;
            if inside.is_empty() && !empty.contains(&path) {
                empty.push(path);
            }
            inside.sort();
            inside
        } else {
            bail!("no such file or folder: {}", path.display());
        };
        for path in found {
            match files.iter_mut().find(|known| known.path == path) {
                Some(known) => {
                    known.is_named |= is_named;
                    if known.top.starts_with(&top) {
                        known.top.clone_from(&top);
                    }
                }
                None => files.push(PluginFile {
                    path,
                    top: top.clone(),
                    is_named,
                }),
            }
        }
    }
    files.sort_by_key(|file| file.path.components().count());
    Ok(files)
}

/// Goes into the folders in it too, but not through links, which can lead back.
fn add_files_in(folder: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    // The packages in an environment are not rules.
    if folder.join("pyvenv.cfg").is_file() {
        return Ok(());
    }
    let entries = std::fs::read_dir(folder)
        .with_context(|| format!("could not read the folder {}", folder.display()))?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(['_', '.']) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            add_files_in(&entry.path(), found)?;
        } else if name.ends_with(".py") && entry.path().is_file() {
            found.push(entry.path());
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Described {
    /// Also when another file imported them first, and `rules` leaves them out.
    has_rules: bool,
    rules: Vec<DescribedRule>,
}

#[derive(Deserialize)]
struct DescribedRule {
    /// Whether it checks whole files, instead of one use at a time.
    whole_files: bool,
    classes: Vec<String>,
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

const STOPPED: &str = "the Python process that runs the rules stopped";

/// The Python process.
struct Worker {
    process: Child,
    /// `None` if they go straight to a terminal.
    prints: Option<Prints>,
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
        let python = interpreter(environment)?;
        let mut command = Command::new(&python);
        // Nobody waits for the end of a terminal, and a rule may ask or use colors there.
        let prints = if std::io::stderr().is_terminal() {
            None
        } else {
            let (prints, writer) = Prints::start(folder.path())?;
            command.stderr(writer);
            Some(prints)
        };
        let mut process = command
            .arg("-I")
            // A cache next to the rules would clutter the project, and can be out of date.
            .arg("-X")
            .arg(format!(
                "pycache_prefix={}",
                folder.path().join("cache").display()
            ))
            .args(["-c", START])
            .arg(folder.path())
            .args(own_outputs())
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
            prints,
            requests: Some(requests),
            answers,
            limit,
            _package: folder,
        })
    }

    fn ask<T: for<'de> Deserialize<'de>>(&mut self, request: Value) -> Result<T> {
        self.ask_within(self.time_limit(), request)
    }

    fn time_limit(&self) -> Duration {
        Duration::from_secs(self.limit.get().into())
    }

    /// `limit` is what is left of the time limit.
    fn ask_within<T: for<'de> Deserialize<'de>>(
        &mut self,
        limit: Duration,
        mut request: Value,
    ) -> Result<T> {
        request["limit"] = (limit.as_secs() + 1).into();
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');
        let requests = self.requests.as_ref().context(STOPPED)?;
        requests.send(line).context(STOPPED)?;
        let answer = self.answers.recv_timeout(limit);
        if matches!(answer, Err(RecvTimeoutError::Timeout)) {
            // Later rules can't be asked either.
            self.requests = None;
            self.process.kill()?;
        }
        // Before guardlint writes about the answer.
        self.show_prints();
        let answer = match answer {
            Ok(answer) => answer.context(STOPPED)?,
            Err(RecvTimeoutError::Disconnected) => bail!(STOPPED),
            Err(RecvTimeoutError::Timeout) => bail!(
                "it was stopped at the time limit of {}s. Look for a loop that never ends, \
                 or raise `time-limit` in `python-plugins`.",
                self.limit
            ),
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

    fn show_prints(&mut self) {
        if let Some(prints) = &mut self.prints {
            prints.show();
        }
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
        self.show_prints();
    }
}

/// What rules print, copied to guardlint's error output. A program that a rule left running holds
/// only this pipe open, and not the output that an agent or CI reads to its end.
struct Prints {
    writer: PipeWriter,
    /// Marks how far `show` waits, and is not copied. Random, so that no rule prints it.
    mark: Vec<u8>,
    marks_seen: Receiver<()>,
}

impl Prints {
    fn start(folder: &Path) -> Result<(Self, PipeWriter)> {
        let (reader, writer) = std::io::pipe()?;
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let mark = format!("\0guardlint {name}\0").into_bytes();
        let (seen, marks_seen) = channel();
        // Not through `stderr()`, which would wait for whoever has locked it.
        let output = own_errors()?;
        let of_copy = mark.clone();
        std::thread::spawn(move || copy_prints(reader, output, &of_copy, &seen));
        let for_python = writer.try_clone()?;
        let prints = Self {
            writer,
            mark,
            marks_seen,
        };
        Ok((prints, for_python))
    }

    /// Waits until all that was printed so far is copied. The pipe may never end, but it keeps the order.
    fn show(&mut self) {
        if self.writer.write_all(&self.mark).is_ok() {
            // It fails if the copying ended, and then there is nothing to wait for.
            let _ = self.marks_seen.recv();
        }
    }
}

fn copy_prints(mut from: PipeReader, mut to: File, mark: &[u8], seen: &Sender<()>) {
    let mut chunk = vec![0; 64 * 1024];
    let mut waiting: Vec<u8> = Vec::new();
    loop {
        let size = match from.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) => size,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        waiting.extend_from_slice(&chunk[..size]);
        // If nobody reads the output any more, the rules can still go on.
        while let Some(at) = waiting.windows(mark.len()).position(|part| part == mark) {
            let _ = to.write_all(&waiting[..at]);
            waiting.drain(..at + mark.len());
            let _ = seen.send(());
        }
        // The rest of a mark may still come.
        let kept = (1..mark.len())
            .rev()
            .find(|&size| waiting.ends_with(&mark[..size]))
            .unwrap_or(0);
        let ready = waiting.len() - kept;
        let _ = to.write_all(&waiting[..ready]);
        waiting.drain(..ready);
    }
    let _ = to.write_all(&waiting);
}

#[cfg(unix)]
fn own_errors() -> std::io::Result<File> {
    use std::os::fd::AsFd;
    Ok(std::io::stderr().as_fd().try_clone_to_owned()?.into())
}

#[cfg(windows)]
fn own_errors() -> std::io::Result<File> {
    use std::os::windows::io::AsHandle;
    Ok(std::io::stderr().as_handle().try_clone_to_owned()?.into())
}

/// On Windows, a process gets every handle that may be inherited, also those that it is not told
/// about. `_host.py` keeps these from the programs that rules start.
#[cfg(windows)]
fn own_outputs() -> Vec<String> {
    use std::os::windows::io::AsRawHandle;
    [
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ]
    .map(|handle| handle.addr().to_string())
    .to_vec()
}

/// Elsewhere it gets only its own.
#[cfg(not(windows))]
fn own_outputs() -> [&'static str; 0] {
    []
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

fn interpreter(environment: &Environment) -> Result<PathBuf> {
    if let Some(program) = &environment.program {
        return Ok(program.clone());
    }
    let Some(prefix) = &environment.prefix else {
        return Ok(if cfg!(windows) { "python" } else { "python3" }.into());
    };
    // On Windows, conda keeps it at the top.
    let places: &[&str] = if cfg!(windows) {
        &["Scripts/python.exe", "python.exe"]
    } else {
        &["bin/python", "bin/python3"]
    };
    places
        .iter()
        .map(|place| prefix.join(place))
        .find(|python| python.is_file())
        .with_context(|| {
            format!(
                "Python rules need Python, and there is none in {}. Set `python` in the \
                 configuration to the project's environment.",
                prefix.display()
            )
        })
}

/// What all the rules use.
struct Shared {
    worker: Worker,
    /// The files that rules about files wait for, by path.
    files: BTreeMap<String, Waiting>,
    /// What each rule about files found, once they have run.
    answers: BTreeMap<String, Vec<InFile>>,
    /// Why each rule about files that failed did so.
    failed: BTreeMap<String, Error>,
    /// The rule that stopped the process, and why. Nothing can be asked after that.
    stopped_by: Option<(String, String)>,
}

#[derive(Default)]
struct Waiting {
    source: String,
    /// The source as Python can read it, for a notebook with commands such as `!ls`.
    code: Option<String>,
    /// The names of the rules that check it, each with the uses it asked for.
    rules: BTreeMap<String, Vec<Value>>,
}

struct InFile {
    path: String,
    span: Option<Span>,
    message: String,
    certain: bool,
    not_checked: bool,
}

impl Shared {
    /// Remembers which rule failed if that stopped the process.
    fn note_if_over(&mut self, rule: &str, error: &Error) {
        let is_over =
            self.worker.requests.is_none() || error.chain().any(|why| why.to_string() == STOPPED);
        if is_over {
            self.stopped_by = Some((rule.to_string(), format!("{error:#}")));
        }
    }

    /// Runs every rule about files on every file that waits.
    fn check_files(&mut self) {
        let mut files = std::mem::take(&mut self.files).into_iter().peekable();
        let mut left: BTreeMap<String, Duration> = BTreeMap::new();
        while files.peek().is_some() {
            let mut batch = Vec::new();
            let mut size = 0;
            while let Some((path, file)) = files.next_if(|_| size < BATCH) {
                size += file.source.len();
                batch.push((path, file));
            }
            let mut wanted: BTreeMap<String, Vec<Value>> = BTreeMap::new();
            let mut sent = Vec::new();
            let mut paths = Vec::new();
            for (index, (path, file)) in batch.into_iter().enumerate() {
                sent.push(json!({ "path": path, "source": file.source, "code": file.code }));
                paths.push(path);
                for (rule, uses) in file.rules {
                    let asked = json!({ "file": index, "uses": uses });
                    wanted.entry(rule).or_default().push(asked);
                }
            }
            let opened = self.worker.ask::<Value>(json!({ "open": sent })).err();
            for (rule, files) in wanted {
                if self.failed.contains_key(&rule) || self.stopped_by.is_some() {
                    // What it found is only a part.
                    self.answers.remove(&rule);
                    continue;
                }
                let limit = left
                    .entry(rule.clone())
                    .or_insert_with(|| self.worker.time_limit());
                let start = Instant::now();
                let answer = match &opened {
                    Some(error) => Err(anyhow!("{error:#}")),
                    None => self
                        .worker
                        .ask_within::<Answer>(*limit, json!({ "run": rule, "files": files })),
                };
                *limit = limit.saturating_sub(start.elapsed());
                match answer {
                    Ok(answer) => {
                        let found = answer.found.into_iter().map(|found| InFile {
                            path: paths[found.item].clone(),
                            span: found.span,
                            message: found.message,
                            certain: found.certain,
                            not_checked: found.not_checked,
                        });
                        self.answers.entry(rule).or_default().extend(found);
                    }
                    Err(error) => {
                        self.note_if_over(&rule, &error);
                        self.answers.remove(&rule);
                        self.failed.insert(rule, error);
                    }
                }
            }
        }
    }
}

/// The source of a notebook as Python can read it, or `None` if it has no special commands. Python has
/// no syntax for those. `%time` and the `!ls` in `x = !ls` become `...`, and `size?` becomes `size`.
///
/// Every line stays where it is, and so does all code on it: a command takes the rest of its line,
/// and a question mark becomes a space.
fn without_commands(file: &FileContext) -> Option<String> {
    let mut code = String::new();
    let mut end = file.text_range().start();
    for token in file.tokens() {
        let is_question = token.kind() == TokenKind::Question;
        if !is_question && token.kind() != TokenKind::IpyEscapeCommand {
            continue;
        }
        code += file.text(TextRange::new(end, token.start()));
        code += if is_question { " " } else { "..." };
        // A command that goes on after a backslash has several lines.
        let ends = |letter: &char| matches!(letter, '\n' | '\r');
        code.extend(file.text(token.range()).chars().filter(ends));
        end = token.end();
    }
    if code.is_empty() {
        return None;
    }
    code += file.text(TextRange::new(end, file.text_range().end()));
    Some(code)
}

struct PythonRule {
    whole_files: bool,
    classes: Vec<String>,
    info: RuleInfo,
    targets: Vec<Target>,
    shared: Arc<Mutex<Shared>>,
}

impl PythonRule {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        // Whoever panicked has reported it, and the run fails.
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Rule for PythonRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn classes(&self) -> &[String] {
        &self.classes
    }

    fn on_use(&self, file: &FileContext, found: &Use, report: &mut Reporter) {
        let arguments: Vec<Value> = found
            .call
            .into_iter()
            .flat_map(|call| call.arguments.iter_source_order())
            .map(|argument| {
                let value = argument.value();
                let named = argument.as_keyword();
                let keyword = named.and_then(|named| named.arg.as_deref());
                let text = match named {
                    // With the stars, or a rule could not tell this from an argument by position.
                    Some(unpacked) if unpacked.arg.is_none() => file.text(unpacked),
                    _ => file.text(value),
                };
                json!({
                    "text": text,
                    "type": file.type_name(value),
                    "classes": self
                        .classes
                        .iter()
                        .filter(|class| file.may_be(value, class))
                        .collect::<Vec<_>>(),
                    "keyword": keyword,
                })
            })
            .collect();
        let span = file.span(found.range);
        let item = json!({
            "path": file.path(),
            "line": span.line,
            "column": span.column,
            "end_line": span.end_line,
            "end_column": span.end_column,
            "name": found.target.name,
            "text": file.text(found.range),
            "certain": found.resolution.is_certain(),
            "is_call": found.call.is_some(),
            "arguments": arguments,
        });
        if self.whole_files {
            self.shared()
                .files
                .entry(file.path().to_string())
                .or_default()
                .rules
                .entry(self.info.name.clone())
                .or_default()
                .push(item);
        } else {
            report.defer(found.range, item);
        }
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if self.whole_files {
            let mut shared = self.shared();
            let waiting = shared.files.entry(file.path().to_string()).or_default();
            if waiting.source.is_empty() {
                waiting.source = file.text(file.text_range()).to_string();
                waiting.code = without_commands(file);
            }
            // Also without a use: a rule may be about what is missing.
            waiting.rules.entry(self.info.name.clone()).or_default();
            // This makes the core ask for the result.
            report.defer(TextRange::empty(TextSize::default()), Value::Null);
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let mut shared = self.shared();
        // The first of the rules about files runs them all.
        if self.whole_files && !shared.files.is_empty() {
            shared.check_files();
        }
        if let Some(error) = shared.failed.remove(&self.info.name) {
            return Err(error);
        }
        let has_answer = shared.answers.contains_key(&self.info.name);
        if let Some((rule, why)) = &shared.stopped_by
            && !has_answer
        {
            bail!("it could not run, because the rule `python/{rule}` failed: {why}");
        }
        if !self.whole_files {
            let uses: Vec<&Value> = deferred.iter().map(|item| &item.payload).collect();
            let asked = shared
                .worker
                .ask(json!({ "run": self.info.name, "uses": uses }));
            if let Err(error) = &asked {
                shared.note_if_over(&self.info.name, error);
            }
            let mut answer: Answer = asked?;
            for found in &mut answer.found {
                // The core refuses an item that does not exist.
                let asked = uses.get(found.item);
                found.certain = asked.is_none_or(|asked| asked["certain"] != json!(false));
            }
            return Ok(answer.found);
        }
        let items: BTreeMap<&str, usize> = deferred
            .iter()
            .enumerate()
            .map(|(index, item)| (item.path.as_str(), index))
            .collect();
        let found = shared.answers.remove(&self.info.name);
        found
            .context("no answer came from Python")?
            .into_iter()
            .map(|found| {
                let item = *items
                    .get(found.path.as_str())
                    .with_context(|| format!("{} was not asked about", found.path))?;
                Ok(Decision {
                    item,
                    span: found.span,
                    message: found.message,
                    certain: found.certain,
                    not_checked: found.not_checked,
                })
            })
            .collect()
    }
}
