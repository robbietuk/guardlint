//! The `guardlint` command.

mod hook;
mod output;
mod setup;
mod told;

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use guardlint_core::{
    Baseline, Commit, Compared, Config, Engine, Report, RuleEntry, STACK_SIZE, Trust,
};
use output::{Format, warn};

/// The ones that come with the systems are slower with many threads, and musl's four times as slow.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Exit codes, except for `hook`: 0 when clean, 1 when a rule was broken or the record is stale, 2 when
/// guardlint could not run.
const BROKEN: u8 = 1;
const FAILED: u8 = 2;

#[derive(Parser)]
#[command(version, about = "A fast, pluggable guardrail linter for Python")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check Python files against the rules.
    Check {
        /// Files or folders. Defaults to `include` in the configuration, or the whole project.
        paths: Vec<PathBuf>,
        /// How to print findings.
        #[arg(long, value_enum, default_value_t)]
        format: Format,
        /// Fail when recorded violations are gone too, so that the record has to shrink. For CI.
        #[arg(long)]
        exact_baseline: bool,
        /// Report only what is new since this commit, such as origin/main. That is where the current
        /// branch left it, so what others did there later does not count.
        #[arg(long, value_name = "COMMIT")]
        since: Option<String>,
        #[command(flatten)]
        shared: Shared,
    },
    /// Record today's violations, so that only new ones fail.
    Baseline {
        /// Record violations that are not in the record yet. Needed to start one. Give rules or
        /// plugins, separated by commas, to do so for those alone.
        #[arg(long, value_name = "RULES", num_args = 0..=1, default_missing_value = "all", value_delimiter = ',')]
        allow_more: Vec<String>,
        /// The configuration file. Found automatically when not given.
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Check the files that a coding agent has just changed, as a hook of Claude Code.
    ///
    /// Reads what the agent did from standard input. Findings go to standard error with exit code 2,
    /// which is what makes Claude Code show them to the agent.
    Hook {
        /// The configuration file of the project that the agent was started in, relative to the folder in
        /// `CLAUDE_PROJECT_DIR`. Found automatically when not given.
        #[arg(long)]
        config: Option<PathBuf>,
        /// Leave out the project's rules in Python, so that none of its code is run.
        #[arg(long)]
        no_python_plugins: bool,
        /// Report only what is new since this commit, such as HEAD for the last one. When the files can't be
        /// compared with it, everything is reported.
        #[arg(long, value_name = "COMMIT")]
        since: Option<String>,
    },
    /// Add `guardlint hook` to the settings of a coding agent, or see whether it runs.
    ///
    /// Run it in the folder where you start the agent. It adds only what is missing to
    /// `.claude/settings.json` there, says what that was, and leaves the rest of the file as it is.
    Setup {
        agent: Agent,
        /// Run the guardlint of the project with `uv run` instead of the one on the `PATH`.
        #[arg(long, conflicts_with_all = ["remove", "check"])]
        uv: bool,
        /// Take the hook out again.
        #[arg(long, conflicts_with = "check")]
        remove: bool,
        /// Print how the settings would be, and change nothing.
        #[arg(long, conflicts_with = "check")]
        dry_run: bool,
        /// Change nothing, and show where the hook is set up, whether its program is found, which settings
        /// it uses and when it last ran. The exit code is 1 when something keeps it from running.
        #[arg(long)]
        check: bool,
    },
    /// List every inline exception with its reason, so that they can be reviewed.
    Exceptions {
        paths: Vec<PathBuf>,
        /// How to print them. Always with exit code 0, since an exception is allowed.
        #[arg(long, value_enum, default_value_t)]
        format: Format,
        /// List only what is new since this commit, such as origin/main. That is where the current
        /// branch left it, so what others did there later does not count.
        #[arg(long, value_name = "COMMIT")]
        since: Option<String>,
        #[command(flatten)]
        shared: Shared,
    },
    /// List the rules, and whether they run.
    Rules {
        /// List only the project's own rules that match nothing in it, not even where an exception, `allow-in` or
        /// the record covers it. The exit code is 0 however many there are.
        #[arg(long)]
        without_findings: bool,
        #[command(flatten)]
        shared: Shared,
    },
    /// Run each rule on its own good and bad examples.
    Test {
        #[command(flatten)]
        shared: Shared,
    },
}

/// The agents whose settings `setup` knows.
#[derive(Clone, Copy, ValueEnum)]
enum Agent {
    Claude,
}

/// Why the rules in Python do not run with the option.
fn because_of_option(no_python_plugins: bool) -> Option<String> {
    no_python_plugins.then(|| "of `--no-python-plugins`".to_string())
}

#[derive(Args, Default)]
struct Shared {
    /// The configuration file. Found automatically when not given.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Run only these rules or plugins. May be repeated or separated by commas.
    #[arg(long, value_delimiter = ',')]
    select: Vec<String>,
    /// Leave out the project's rules in Python, and start no programs that its git settings name. Use
    /// this for a project that you do not trust.
    #[arg(long)]
    no_python_plugins: bool,
}

impl Shared {
    /// `paths` are what will be checked, when the user named any.
    fn engine(&self, here: &Path, paths: &[PathBuf], format: Format) -> Result<Engine> {
        self.engine_for(self.settings(here, paths)?, format)
    }

    fn engine_for(&self, config: Config, format: Format) -> Result<Engine> {
        let engine = Engine::new(config, &guardlint_plugins::all(), &self.select)?;
        warn(format, engine.notes());
        Ok(engine)
    }

    /// The commit that `--since` names.
    fn commit(&self, engine: &Engine, since: Option<String>) -> Result<Option<Commit>> {
        let trust = if self.no_python_plugins {
            Trust::Untrusted
        } else {
            Trust::Trusted
        };
        since
            .map(|name| Commit::find(engine.root(), &name, trust))
            .transpose()
    }

    fn settings(&self, here: &Path, paths: &[PathBuf]) -> Result<Config> {
        let mut config = if let Some(path) = &self.config {
            Config::from_file(&here.join(path), &guardlint_plugins::sections())?
        } else {
            let found = Config::discover_for(here, paths, &guardlint_plugins::sections())?;
            for note in found.notes {
                eprintln!("note: {}", output::visible_lines(&note));
            }
            found.config
        };
        config.no_python_plugins = because_of_option(self.no_python_plugins);
        Ok(config)
    }
}

/// Standard output, which `| head` may close early. That changes nothing about the result.
struct Output<'a>(std::io::StdoutLock<'a>);

impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self.0.write(bytes) {
            Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(bytes.len()),
            result => result,
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.0.flush() {
            Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
            result => result,
        }
    }
}

fn main() -> ExitCode {
    // Known before the rest is, because a mistake in the options must not reach the agent either.
    let is_hook = std::env::args_os()
        .nth(1)
        .is_some_and(|command| command == "hook");
    let failed = if is_hook { hook::TELL_PERSON } else { FAILED };
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if is_hook && error.use_stderr() => {
            let _ = error.print();
            return ExitCode::from(failed);
        }
        Err(error) => error.exit(),
    };
    let format = match &cli.command {
        Command::Check { format, .. } | Command::Exceptions { format, .. } => *format,
        _ => Format::Text,
    };
    // The first thread reads code too, and its own stack is small on some systems.
    let result = std::thread::Builder::new()
        .name("main".to_string())
        .stack_size(STACK_SIZE)
        .spawn(|| run(cli))
        .map(|thread| {
            thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        });
    match result.context("could not start").flatten() {
        Ok(code) => code,
        Err(error) => {
            output::fail(format, &format!("{error:#}"));
            ExitCode::from(failed)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let here = std::env::current_dir().context("could not find the current folder")?;
    let mut out = Output(std::io::stdout().lock());
    let clean = match cli.command {
        Command::Check {
            paths,
            format,
            exact_baseline,
            since,
            shared,
        } => {
            let paths: Vec<PathBuf> = paths.iter().map(|path| here.join(path)).collect();
            let engine = shared.engine(&here, &paths, format)?;
            let since = shared.commit(&engine, since)?;
            if since.is_none() {
                say_what_needs_since(&engine)?;
            }
            let report = engine.check_after(&paths, since.as_ref())?;
            warn(format, &report.notes);
            let files = report.paths.len();
            let mut compared = compare(&engine, report)?;
            warn(format, &compared.notes);
            if let Some(commit) = &since {
                compared = compared.since(&engine, commit)?;
                if let Some(older) = &compared.older {
                    warn(format, &older.notes);
                }
            }
            if compared.gone > 0 {
                let verb = if compared.gone == 1 { "is" } else { "are" };
                let gone = format!(
                    "{} {verb} gone. {}",
                    output::count(compared.gone, "recorded violation"),
                    compared.how_to_shrink
                );
                if exact_baseline {
                    output::fail(format, &gone);
                } else {
                    eprintln!("note: {gone}");
                }
            }
            output::print(&mut out, format, &compared, files, engine.root())?;
            compared.new.is_empty() && !(exact_baseline && compared.gone > 0)
        }
        Command::Baseline { allow_more, config } => {
            // Always the whole project with every rule, since the record replaces the old one.
            let shared = Shared {
                config,
                select: Vec::new(),
                // Without their violations, the record would lose the ones it has.
                no_python_plugins: false,
            };
            let engine = shared.engine(&here, &[], Format::Text)?;
            let old = Baseline::load(engine.root())?;
            let report = engine.check(&[])?;
            warn(Format::Text, &report.notes);
            if let Some(path) = report.unreadable().next() {
                bail!(
                    "{path} could not be checked, so nothing was recorded. See `guardlint check`."
                );
            }
            if let Some(rule) = report.missed.keys().next() {
                bail!(
                    "`{rule}` compares files and could not read all of them, so nothing was recorded. \
                     Correct the files, or ask a person to list them in `exclude`."
                );
            }
            let new = Baseline::of(report.findings());
            new.save(&engine, old.as_ref(), &allow_more)?;
            let count = output::count(new.total(), "violation");
            let path = Baseline::path(engine.root());
            writeln!(out, "recorded {count} in {}", path.display())?;
            true
        }
        Command::Hook {
            config,
            no_python_plugins,
            since,
        } => {
            let options = hook::Options {
                config,
                no_python_plugins,
                since,
            };
            return Ok(hook::run(&here, options));
        }
        Command::Setup {
            agent: Agent::Claude,
            uv,
            remove,
            dry_run,
            check,
        } => {
            if check {
                setup::check(&mut out, &here)?
            } else {
                let change = if remove {
                    setup::Change::Remove
                } else {
                    setup::Change::Add { with_uv: uv }
                };
                setup::change(&mut out, &here, change, dry_run)?;
                if !remove && !dry_run {
                    setup::check(&mut out, &here)?;
                }
                true
            }
        }
        Command::Exceptions {
            paths,
            format,
            since,
            shared,
        } => {
            let paths: Vec<PathBuf> = paths.iter().map(|path| here.join(path)).collect();
            let engine = shared.engine(&here, &paths, format)?;
            let since = shared.commit(&engine, since)?;
            let mut report = engine.check(&paths)?;
            warn(format, &report.notes);
            let older = since
                .map(|commit| report.take_out_older_exceptions(&engine, &commit))
                .transpose()?;
            if let Some(older) = &older {
                warn(format, &older.notes);
            }
            let missing: Vec<String> = report
                .unreadable()
                .map(|path| {
                    format!(
                        "{path} could not be checked, so some of its exceptions may be missing. See \
                         `guardlint check`."
                    )
                })
                .collect();
            warn(format, &missing);
            output::exceptions(&mut out, format, &report, older.as_ref(), engine.root())?;
            // These are not compared, and are not about a line.
            let settings = if older.is_some() || matches!(format, Format::Json) {
                Vec::new()
            } else {
                engine.exceptions_in_settings()
            };
            if !settings.is_empty() {
                writeln!(out, "\nIn the settings:")?;
                for line in settings {
                    writeln!(out, "  {}", output::visible(&line))?;
                }
            }
            true
        }
        Command::Rules {
            without_findings,
            shared,
        } => {
            let engine = shared.engine(&here, &[], Format::Text)?;
            if without_findings {
                list_without_findings(&mut out, &engine)?;
            } else {
                list(&mut out, "Running", engine.rules())?;
                list(&mut out, "Not running", engine.unselected_rules())?;
            }
            if engine.leaves_out_python() {
                writeln!(out, "Left out, and not loaded: the rules in Python")?;
            }
            true
        }
        Command::Test { mut shared } => {
            // Rules that are off by default still have to work, so test everything.
            if shared.select.is_empty() {
                shared.select.push("all".to_string());
            }
            // The examples are not the project's code, so its Python does not matter.
            let config = shared.settings(&here, &[])?.for_any_python();
            let report = shared.engine_for(config, Format::Text)?.test_examples()?;
            for rule in &report.untested {
                writeln!(
                    out,
                    "warning: {rule} has no bad example, so nothing shows it works"
                )?;
            }
            for failure in &report.failures {
                writeln!(out, "{}: {}", failure.rule, failure.problem)?;
                for line in failure.snippet.trim_end().lines() {
                    writeln!(out, "    {line}")?;
                }
            }
            writeln!(
                out,
                "{} examples checked, {} failed",
                report.checked,
                report.failures.len()
            )?;
            report.failures.is_empty()
        }
    };
    Ok(if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(BROKEN)
    })
}

/// Says which rules find nothing without an older version to compare with. Someone who selected `all`
/// did not ask for them, and would read this in every run.
fn say_what_needs_since(engine: &Engine) -> Result<()> {
    let rules = engine.rules().iter();
    let rules: Vec<&str> = rules
        .filter(|rule| rule.compares_versions())
        .map(|rule| rule.id.as_str())
        .collect();
    if rules.is_empty() {
        return Ok(());
    }
    let is_all = rules.len() == engine.rules().len();
    let why = "These rules compare the code with an older version, so only `--since` runs them, as in \
               `guardlint check --since origin/main`";
    // A run that can't find anything must not pass.
    if is_all {
        bail!("nothing was checked. {why}: {}", rules.join(", "));
    }
    let named = rules.into_iter().filter(|rule| engine.is_named(rule));
    let named: Vec<&str> = named.collect();
    if !named.is_empty() {
        eprintln!("note: {why}: {}", named.join(", "));
    }
    Ok(())
}

/// Takes out the violations that were recorded.
fn compare(engine: &Engine, report: Report) -> Result<Compared> {
    Ok(match Baseline::load(engine.root())? {
        Some(baseline) => baseline.compare(engine, report),
        None => Compared {
            new: report.into_findings(),
            ..Compared::default()
        },
    })
}

fn list_without_findings(out: &mut impl Write, engine: &Engine) -> Result<()> {
    if !engine.rules().iter().any(RuleEntry::is_own) {
        writeln!(out, "No rule of the project's own is running.")?;
        return Ok(());
    }
    let (mut rules, report) = engine.rules_without_matches()?;
    warn(Format::Text, &report.notes);
    if let Some(record) = Baseline::load(engine.root())? {
        rules.retain(|rule| !record.has(&rule.id));
    }
    let missing = report.unreadable().count();
    if missing > 0 {
        let files = output::count(missing, "file");
        eprintln!(
            "warning: {files} could not be checked, so a rule may be listed that matches something there. See \
             `guardlint check`."
        );
    }
    if rules.is_empty() {
        writeln!(
            out,
            "Each of the project's own rules that run finds something."
        )?;
        return Ok(());
    }
    let mut never_met = Vec::new();
    for rule in &rules {
        never_met.extend(report.never_met(rule).map(|about| (&rule.id, about)));
    }
    list(
        out,
        "The project's own rules without findings",
        rules.iter().copied(),
    )?;
    for (id, about) in never_met {
        writeln!(
            out,
            "\n`{id}` found no {about} at all, so it checks nothing. Look at the names in it, and at `only-in`."
        )?;
    }
    writeln!(
        out,
        "\nThat does not mean that a rule is useless: it may be the reason that nothing is there. Look at when \
         and why it was added before you take it out."
    )?;
    Ok(())
}

fn list<'a>(
    out: &mut impl Write,
    title: &str,
    rules: impl IntoIterator<Item = &'a RuleEntry>,
) -> Result<()> {
    let rules: Vec<_> = rules.into_iter().collect();
    if rules.is_empty() {
        return Ok(());
    }
    writeln!(out, "{title}:")?;
    let width = rules.iter().map(|rule| rule.id.len()).max().unwrap_or(0);
    for rule in rules {
        writeln!(out, "  {:width$}  {}", rule.id, rule.info().summary)?;
    }
    Ok(())
}
