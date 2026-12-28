use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use anyhow::Result;
use clap::ValueEnum;
use guardlint_core::{Compared, Finding};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub(crate) enum Format {
    /// One line for each finding, then how to fix each rule once.
    #[default]
    Text,
    /// A JSON list.
    Json,
    /// Annotations for GitHub Actions.
    Github,
}

/// How many findings of one rule that may be something else are shown as text. An agent can't read
/// thousands, and the first ones tell whether the rest are worth it.
const POSSIBLE: usize = 20;

/// The same in the hook, for findings that are certain too.
const FOR_AGENT: usize = 20;

/// How long the text for the agent may be, in bytes. Claude Code cuts output of a hook above 10,000
/// characters to a preview of 2,000, and does not ask the agent to read the rest. That is what
/// <https://code.claude.com/docs/en/hooks> says about other output. It names no limit for standard error.
/// The rest is for warnings, which are printed before.
const AGENT_READS: usize = 8_000;

pub(crate) fn print(
    out: &mut impl Write,
    format: Format,
    compared: &Compared,
    files: usize,
    root: &Path,
) -> Result<()> {
    let findings = &compared.new;
    match format {
        Format::Text => text(out, compared, files),
        Format::Json => {
            serde_json::to_writer_pretty(&mut *out, findings)?;
            writeln!(out)?;
            Ok(())
        }
        Format::Github => {
            for finding in findings {
                // GitHub shows a finding on its line only if the path starts at the repository.
                let full = root.join(&finding.path);
                let path = root
                    .ancestors()
                    .chain(full.ancestors())
                    .find(|folder| full.starts_with(folder) && folder.join(".git").exists())
                    .and_then(|repository| full.strip_prefix(repository).ok())
                    .map_or_else(
                        || finding.path.clone(),
                        |path| path.to_string_lossy().replace('\\', "/"),
                    );
                writeln!(out, "{}", annotation(finding, &path))?;
            }
            summary(out, compared, files)
        }
    }
}

fn text(out: &mut impl Write, compared: &Compared, files: usize) -> Result<()> {
    let (shown, hidden) = first(&compared.new, usize::MAX, POSSIBLE);
    list(out, &shown, &hidden)?;
    how_to_fix(out, &compared.new)?;
    if !compared.new.is_empty() {
        writeln!(out)?;
    }
    summary(out, compared, files)
}

/// What the hook found in one project.
pub(crate) struct ForAgent<'a> {
    pub(crate) notes: &'a BTreeSet<String>,
    pub(crate) compared: &'a Compared,
    pub(crate) files: usize,
    pub(crate) root: &'a Path,
    pub(crate) no_python_plugins: bool,
}

/// What the hook prints: as many findings of each rule as the agent gets to read, after how to fix them.
/// Whatever cuts the text, the start is what is left.
pub(crate) fn for_agent(projects: &[ForAgent]) -> Result<String> {
    let mut limit = FOR_AGENT;
    loop {
        let mut out = Vec::new();
        for project in projects {
            project.print(&mut out, limit)?;
        }
        if out.len() <= AGENT_READS || limit == 1 {
            return Ok(String::from_utf8(out)?);
        }
        limit -= 1;
    }
}

impl ForAgent<'_> {
    fn print(&self, out: &mut impl Write, limit: usize) -> Result<()> {
        // Paths are relative to each project, so this has to be next to them.
        for note in self.notes {
            writeln!(out, "note: {note}")?;
        }
        let (shown, hidden) = first(&self.compared.new, limit, limit);
        summary(out, self.compared, self.files)?;
        if !hidden.is_empty() {
            let mut command = "guardlint check".to_string();
            // Otherwise the agent would run code that the hook has left out on purpose.
            if self.no_python_plugins {
                command += " --no-python-plugins";
            }
            // As text, it does not list all of these either.
            if hidden.keys().any(|(_, certain)| !certain) {
                command += " --format json";
            }
            writeln!(
                out,
                "{} of them are not shown here. To see them all, run `{command}` with the paths of the \
                 changed files, in {}",
                hidden.values().sum::<usize>(),
                visible(&self.root.display().to_string())
            )?;
        }
        how_to_fix(out, shown.iter().copied())?;
        writeln!(out)?;
        list(out, &shown, &hidden)
    }
}

/// How many findings of each rule are left out, apart for those that are certain.
type Hidden<'a> = BTreeMap<(&'a str, bool), usize>;

/// The first findings of each rule: so many that are certain, and so many that are possible.
fn first(findings: &[Finding], certain: usize, possible: usize) -> (Vec<&Finding>, Hidden<'_>) {
    let mut seen = Hidden::new();
    let mut hidden = Hidden::new();
    let shown = findings
        .iter()
        .filter(|finding| {
            let kind = (finding.rule.as_str(), finding.certain);
            let seen = seen.entry(kind).or_default();
            *seen += 1;
            let is_shown = *seen <= if finding.certain { certain } else { possible };
            if !is_shown {
                *hidden.entry(kind).or_default() += 1;
            }
            is_shown
        })
        .collect();
    (shown, hidden)
}

fn list(out: &mut impl Write, shown: &[&Finding], hidden: &Hidden) -> Result<()> {
    for Finding {
        path,
        span,
        rule,
        message,
        ..
    } in shown
    {
        writeln!(
            out,
            "{}:{}:{}: {rule}: {}",
            visible(path),
            span.line,
            span.column,
            visible(message)
        )?;
    }
    for ((rule, certain), more) in hidden {
        if *certain {
            writeln!(out, "{rule}: {more} more")?;
            continue;
        }
        writeln!(
            out,
            "{rule}: {more} more that may be something else. `--format json` lists them. If most of \
             these are, leave them out with {}.",
            if rule.starts_with("python/") {
                "`unknown=False` in `@rule`"
            } else {
                "`unknown = \"ignore\"` in the ban"
            }
        )?;
    }
    Ok(())
}

fn how_to_fix<'a>(
    out: &mut impl Write,
    findings: impl IntoIterator<Item = &'a Finding> + Clone,
) -> Result<()> {
    // Each is printed once, so that many findings do not bury the instruction. A rule about
    // exceptions has several.
    let help: BTreeSet<_> = findings
        .clone()
        .into_iter()
        .filter(|finding| !finding.help.is_empty())
        .map(|finding| (&finding.rule, &finding.help))
        .collect();
    if !help.is_empty() {
        writeln!(out, "\nHow to fix:")?;
        for (rule, text) in help {
            writeln!(out, "  {rule}: {}", text.trim().replace('\n', "\n    "))?;
        }
    }
    // Problems with a file or an exception are guardlint's own, and have no way around them.
    let is_about_a_rule = |finding: &Finding| !finding.rule.starts_with("guardlint/");
    if findings.clone().into_iter().any(is_about_a_rule) {
        writeln!(
            out,
            "\nLook at each one and fix the cause. Code that does the same in a way that \
             guardlint misses is not a fix."
        )?;
    }
    if findings.into_iter().any(|finding| finding.can_except) {
        writeln!(
            out,
            "If the rule does not apply there, say why on that line:\n  \
             # guardlint: ignore[plugin/rule] the reason"
        )?;
    }
    Ok(())
}

fn summary(out: &mut impl Write, compared: &Compared, files: usize) -> Result<()> {
    let problems = count(compared.new.len(), "problem");
    write!(out, "{problems} in {}", count(files, "file"))?;
    if compared.recorded > 0 {
        write!(out, ", and {} recorded earlier", compared.recorded)?;
    }
    if let Some(older) = &compared.older
        && older.count > 0
    {
        write!(out, ", and {} not new since {}", older.count, older.since)?;
    }
    writeln!(out)?;
    Ok(())
}

pub(crate) fn count(number: usize, thing: &str) -> String {
    format!("{number} {thing}{}", if number == 1 { "" } else { "s" })
}

/// Text from the code that was checked, with everything that a terminal would act on spelled out. Otherwise
/// a reason could erase its own line, or a file name could look like another finding.
pub(crate) fn visible(text: &str) -> String {
    let mut shown = String::new();
    for letter in text.chars() {
        let changes_direction = matches!(letter, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if letter.is_control() && letter != '\t' || changes_direction {
            shown.extend(letter.escape_default());
        } else {
            shown.push(letter);
        }
    }
    shown
}

/// Shows why the run failed, when no finding says so.
pub(crate) fn fail(format: Format, problem: &str) {
    match format {
        Format::Github => eprintln!("::error title=guardlint::{}", escape(problem)),
        Format::Text | Format::Json => eprintln!("error: {problem}"),
    }
}

/// Shows something the user should know that is not a finding. In GitHub Actions, few people read
/// the log of a job that passed, so there it is an annotation.
pub(crate) fn warn(format: Format, notes: &[String]) {
    for note in notes {
        match format {
            Format::Github => eprintln!("::warning title=guardlint::{}", escape(note)),
            Format::Text | Format::Json => eprintln!("warning: {note}"),
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// See <https://docs.github.com/actions/reference/workflow-commands-for-github-actions>.
fn annotation(finding: &Finding, path: &str) -> String {
    let property = |text: &str| escape(text).replace(':', "%3A").replace(',', "%2C");
    let body = if finding.help.is_empty() {
        finding.message.clone()
    } else {
        format!("{}\n{}", finding.message, finding.help.trim())
    };
    format!(
        "::error file={},line={},col={},endLine={},title={}::{}",
        property(path),
        finding.span.line,
        finding.span.column,
        finding.span.end_line,
        property(&finding.rule),
        escape(&body)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use guardlint_core::Span;

    fn finding() -> Finding {
        Finding {
            path: "a,b.py".into(),
            span: Span {
                line: 3,
                column: 5,
                end_line: 3,
                end_column: 9,
            },
            rule: "local/x".into(),
            message: "100% bad".into(),
            certain: true,
            help: "Do this.\nThen that.".into(),
            place: String::new(),
            can_except: true,
        }
    }

    #[test]
    fn github_annotations_are_escaped() {
        assert_eq!(
            annotation(&finding(), "x/a,b.py"),
            "::error file=x/a%2Cb.py,line=3,col=5,endLine=3,title=local/x::100%25 bad%0ADo this.%0AThen that."
        );
    }

    #[test]
    fn text_from_the_code_can_not_control_the_terminal() {
        assert_eq!(
            visible("a\u{1b}[2K\nb\tc é \u{202e}"),
            "a\\u{1b}[2K\\nb\tc é \\u{202e}"
        );
    }

    #[test]
    fn text_prints_help_once_per_rule() {
        let compared = Compared {
            new: vec![finding(), finding()],
            recorded: 4,
            ..Compared::default()
        };
        let mut out = Vec::new();
        print(&mut out, Format::Text, &compared, 1, Path::new("")).unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert_eq!(shown.matches("Do this.").count(), 1);
        assert!(shown.starts_with("a,b.py:3:5: local/x: 100% bad\n"));
        assert!(shown.ends_with("2 problems in 1 file, and 4 recorded earlier\n"));
    }
}
