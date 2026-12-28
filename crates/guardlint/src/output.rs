use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use anyhow::Result;
use clap::ValueEnum;
use guardlint_core::{Compared, Exception, Finding, Older, Report};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub(crate) enum Format {
    /// Text, with one line for each.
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
                let path = in_repository(root, &finding.path);
                writeln!(out, "{}", annotation(finding, &path))?;
            }
            summary(out, compared, files)
        }
    }
}

/// GitHub shows an annotation on its line only if the path starts at the repository.
fn in_repository(root: &Path, path: &str) -> String {
    let full = root.join(path);
    root.ancestors()
        .chain(full.ancestors())
        .find(|folder| full.starts_with(folder) && folder.join(".git").exists())
        .and_then(|repository| full.strip_prefix(repository).ok())
        .map_or_else(
            || path.to_string(),
            |path| path.to_string_lossy().replace('\\', "/"),
        )
}

/// Lists the exceptions. `older` says which were left out.
pub(crate) fn exceptions(
    out: &mut impl Write,
    format: Format,
    report: &Report,
    older: Option<&Older>,
    root: &Path,
) -> Result<()> {
    let found = &report.exceptions;
    for Exception {
        path,
        line,
        rules,
        reason,
        ..
    } in found
    {
        let (rules, reason) = (visible(&rules.join(", ")), visible(reason));
        match format {
            Format::Text => writeln!(out, "{}:{line}: {rules}: {reason}", visible(path))?,
            // Someone may allow it, so it is not an error.
            Format::Github => writeln!(
                out,
                "::notice file={},line={line},title={}::{}",
                property(&in_repository(root, path)),
                property(&format!("Exception for {rules}")),
                escape(&reason)
            )?,
            Format::Json => {}
        }
    }
    if matches!(format, Format::Json) {
        serde_json::to_writer_pretty(&mut *out, found)?;
        writeln!(out)?;
        return Ok(());
    }
    let new = if older.is_some() {
        "new exception"
    } else {
        "exception"
    };
    let files = count(report.paths.len(), "file");
    write!(out, "{} in {files}", count(found.len(), new))?;
    let missing = report.unreadable().count();
    if missing > 0 {
        write!(out, ", and {} could not be checked", count(missing, "file"))?;
    }
    not_new(out, older)?;
    writeln!(out)?;
    Ok(())
}

fn text(out: &mut impl Write, compared: &Compared, files: usize) -> Result<()> {
    let mut help = BTreeSet::new();
    let mut possible: BTreeMap<&str, usize> = BTreeMap::new();
    for finding in &compared.new {
        let Finding {
            path,
            span,
            rule,
            message,
            ..
        } = finding;
        let is_shown = finding.certain || {
            let seen = possible.entry(rule).or_default();
            *seen += 1;
            *seen <= POSSIBLE
        };
        if is_shown {
            writeln!(
                out,
                "{}:{}:{}: {rule}: {}",
                visible(path),
                span.line,
                span.column,
                visible(message)
            )?;
        }
        if !finding.help.is_empty() {
            help.insert((rule, &finding.help));
        }
    }
    for (rule, seen) in possible {
        if seen > POSSIBLE {
            writeln!(
                out,
                "{rule}: {} more that may be something else. `--format json` lists them. If most of \
                 these are, leave them out with {}.",
                seen - POSSIBLE,
                if rule.starts_with("python/") {
                    "`unknown=False` in `@rule`"
                } else {
                    "`unknown = \"ignore\"` in the ban"
                }
            )?;
        }
    }
    // Each is printed once, so that many findings do not bury the instruction. A rule about
    // exceptions has several.
    if !help.is_empty() {
        writeln!(out, "\nHow to fix:")?;
        for (rule, text) in help {
            writeln!(out, "  {rule}: {}", text.trim().replace('\n', "\n    "))?;
        }
    }
    // Problems with a file or an exception are guardlint's own, and have no way around them.
    let is_about_a_rule = |finding: &Finding| !finding.rule.starts_with("guardlint/");
    if compared.new.iter().any(is_about_a_rule) {
        writeln!(
            out,
            "\nLook at each one and fix the cause. Code that does the same in a way that \
             guardlint misses is not a fix."
        )?;
    }
    if compared.new.iter().any(|finding| finding.can_except) {
        writeln!(
            out,
            "If the rule does not apply there, say why on that line:\n  \
             # guardlint: ignore[plugin/rule] the reason"
        )?;
    }
    if !compared.new.is_empty() {
        writeln!(out)?;
    }
    summary(out, compared, files)
}

fn summary(out: &mut impl Write, compared: &Compared, files: usize) -> Result<()> {
    let problems = count(compared.new.len(), "problem");
    write!(out, "{problems} in {}", count(files, "file"))?;
    if compared.recorded > 0 {
        write!(out, ", and {} recorded earlier", compared.recorded)?;
    }
    not_new(out, compared.older.as_ref())?;
    writeln!(out)?;
    Ok(())
}

fn not_new(out: &mut impl Write, older: Option<&Older>) -> Result<()> {
    if let Some(older) = older
        && older.count > 0
    {
        write!(out, ", and {} not new since {}", older.count, older.since)?;
    }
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

fn property(text: &str) -> String {
    escape(text).replace(':', "%3A").replace(',', "%2C")
}

/// See <https://docs.github.com/actions/reference/workflow-commands-for-github-actions>.
fn annotation(finding: &Finding, path: &str) -> String {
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
