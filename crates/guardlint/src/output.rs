use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{MAIN_SEPARATOR, Path};

use anyhow::Result;
use clap::ValueEnum;
use guardlint_core::{Compared, Exception, Finding, Older, Report};

use crate::told::{Told, whole_path};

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

/// The same in the hook, for findings that are certain too.
const FOR_AGENT: usize = 20;

/// Claude Code cuts output of a hook above this many characters to a preview of 2,000, and does not ask the
/// agent to read the rest. That is what <https://code.claude.com/docs/en/hooks> says about other output. It names
/// no limit for standard error.
pub(crate) const AGENT_SEES: usize = 10_000;

/// How long the text for the agent may be, in bytes. The rest is for warnings, which are printed before.
const AGENT_READS: usize = 8_000;

/// How much of that is for more than one finding of each rule, however long the advice is.
const AT_LEAST: usize = 2_000;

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
    let (shown, left_out) = first(&compared.new, usize::MAX, POSSIBLE);
    list(out, &shown, &left_out, None)?;
    how_to_fix(out, &compared.new, None)?;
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
    /// The file with the settings, in `root`, if it is not the one that is found there.
    pub(crate) chosen: Option<&'a str>,
    pub(crate) no_python_plugins: bool,
    /// What the agent has heard before.
    pub(crate) told: &'a Told,
}

/// What the hook prints: as many findings of each rule as the agent gets to read, after how to fix them.
/// Whatever cuts the text, the start is what is left. Also returns the findings of each project that are in it.
pub(crate) fn for_agent<'a>(projects: &[ForAgent<'a>]) -> Result<(String, Vec<Vec<&'a Finding>>)> {
    let spread: Vec<_> = projects
        .iter()
        .map(|project| (project, over_files(&project.compared.new)))
        .collect();
    let print = |limit| -> Result<_> {
        let (mut out, mut shown) = (Vec::new(), Vec::new());
        if projects.len() > 1 {
            let all = projects.iter().map(|project| project.compared.new.len());
            let problems = count(all.sum(), "problem");
            writeln!(
                out,
                "{problems} in {} projects, one after another",
                projects.len()
            )?;
        }
        for (project, findings) in &spread {
            shown.push(project.print(&mut out, findings, limit)?);
        }
        Ok((String::from_utf8(out)?, shown))
    };
    let mut text = print(1)?;
    let room = AGENT_READS.max(text.0.len() + AT_LEAST);
    for limit in 2..=FOR_AGENT {
        let longer = print(limit)?;
        if longer.0.len() > room {
            break;
        }
        text = longer;
    }
    Ok(text)
}

/// The first finding of each rule in every file, then the second ones, and so on.
fn over_files(findings: &[Finding]) -> Vec<&Finding> {
    let mut seen = BTreeMap::new();
    let mut ranked: Vec<_> = findings
        .iter()
        .map(|finding| {
            let rank = seen
                .entry((&finding.path, &finding.rule, finding.certain))
                .or_insert(0);
            *rank += 1;
            (*rank, finding)
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, finding)| finding).collect()
}

impl<'a> ForAgent<'a> {
    fn print(
        &self,
        out: &mut impl Write,
        findings: &[&'a Finding],
        limit: usize,
    ) -> Result<Vec<&'a Finding>> {
        // Paths are relative to each project, so this has to be next to them.
        for note in self.notes {
            writeln!(out, "note: {}", visible_lines(note))?;
        }
        let (mut shown, left_out) = first(findings.iter().copied(), limit, limit);
        shown.sort_by_key(|finding| (&finding.path, finding.span.line, finding.span.column));
        summary(out, self.compared, self.files)?;
        if !left_out.is_empty() {
            self.where_the_others_are(out, &shown, &left_out, limit)?;
        }
        how_to_fix(out, shown.iter().copied(), Some(self))?;
        if shown.iter().any(|finding| self.is_back(finding)) {
            writeln!(
                out,
                "What is marked `(back)` was gone before. Try another way than last time, or ask the person."
            )?;
        }
        writeln!(out)?;
        list(out, &shown, &left_out, Some(self))?;
        Ok(shown)
    }

    fn is_back(&self, finding: &Finding) -> bool {
        let file = whole_path(self.root, &finding.path);
        self.told.is_back(&file, finding)
    }

    /// The command that finds the same as the hook, without the files.
    fn command(&self) -> String {
        let mut command = "guardlint check".to_string();
        if let Some(file) = self.chosen {
            command = format!("{command} --config {}", quoted(file));
        }
        // Otherwise the agent would run code that the hook has left out on purpose.
        if self.no_python_plugins {
            command += " --no-python-plugins";
        }
        command
    }

    /// After a command, the agent does not know which files were checked.
    fn where_the_others_are(
        &self,
        out: &mut impl Write,
        shown: &[&Finding],
        left_out: &[&Finding],
        limit: usize,
    ) -> Result<()> {
        let mut command = self.command();
        if let Some(older) = &self.compared.older {
            command = format!("{command} --since {}", quoted(&older.since));
        }
        // As text, it does not list all of these either.
        if left_out.iter().any(|finding| !finding.certain) {
            command += " --format json";
        }
        let mut files: BTreeSet<&str> = left_out.iter().map(|finding| &*finding.path).collect();
        let are_named = files.len() <= limit;
        if are_named {
            for file in &files {
                command = format!("{command} {}", quoted(file));
            }
        } else if let Some(folder) = folder_of(self.root, &files) {
            command = format!("{command} {}", quoted(&folder));
        }
        writeln!(
            out,
            "This leaves out {} of them, and does not mention those again until their files change. To \
             see {}, run this in {}:\n  {command}",
            left_out.len(),
            // Of a folder, hidden files that git does not track are left out.
            if are_named { "them all" } else { "more" },
            visible(&self.root.display().to_string())
        )?;
        for finding in shown {
            files.remove(&*finding.path);
        }
        if !are_named && !files.is_empty() {
            let names: Vec<_> = files.iter().take(limit).map(|file| quoted(file)).collect();
            write!(
                out,
                "Nothing is shown here of {}: {}",
                count(files.len(), "file"),
                names.join(" ")
            )?;
            if files.len() > limit {
                write!(out, " and {} more", files.len() - limit)?;
            }
            writeln!(out)?;
        }
        Ok(())
    }
}

/// The first of these files, and how many more there are.
pub(crate) fn some_of(files: &[String]) -> String {
    let names: Vec<_> = files
        .iter()
        .take(FOR_AGENT)
        .map(|file| quoted(file))
        .collect();
    let more = match files.len().saturating_sub(FOR_AGENT) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!("{}{more}", names.join(", "))
}

/// The innermost folder that all of these are in, unless that is `root`, which their paths are relative to.
fn folder_of(root: &Path, files: &BTreeSet<&str>) -> Option<String> {
    // Those outside `root` are absolute, as with settings that the user chose in a folder beside the code.
    let files: Vec<_> = files.iter().map(|file| root.join(file)).collect();
    let is_around_all = |folder: &&Path| files.iter().all(|file| file.starts_with(folder));
    let folder = files.first()?.ancestors().skip(1).find(is_around_all)?;
    let folder = folder.strip_prefix(root).unwrap_or(folder);
    // As in the paths of findings.
    let name = folder.to_string_lossy().replace(MAIN_SEPARATOR, "/");
    (!name.is_empty()).then_some(name)
}

/// A path as a shell takes it, so that a name of a file can't be a command.
fn quoted(path: &str) -> String {
    let mut path = visible(path);
    if path.starts_with('-') {
        path.insert_str(0, "./");
    }
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "_-./".contains(letter);
    if path.chars().all(is_plain) {
        path
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// The first findings of each rule, so many that are certain and so many that are possible, and then the
/// others.
fn first<'a>(
    findings: impl IntoIterator<Item = &'a Finding>,
    certain: usize,
    possible: usize,
) -> (Vec<&'a Finding>, Vec<&'a Finding>) {
    let mut seen: BTreeMap<_, usize> = BTreeMap::new();
    findings.into_iter().partition(|finding| {
        let seen = seen.entry((&finding.rule, finding.certain)).or_default();
        *seen += 1;
        *seen <= if finding.certain { certain } else { possible }
    })
}

/// For an agent, this says more about each finding.
fn list(
    out: &mut impl Write,
    shown: &[&Finding],
    left_out: &[&Finding],
    agent: Option<&ForAgent>,
) -> Result<()> {
    for (index, finding) in shown.iter().enumerate() {
        let Finding {
            path,
            span,
            rule,
            message,
            code,
            ..
        } = finding;
        let is_back = agent.is_some_and(|agent| agent.is_back(finding));
        writeln!(
            out,
            "{}:{}:{}: {rule}: {}{}",
            visible(path),
            span.line,
            span.column,
            visible(message),
            if is_back { " (back)" } else { "" }
        )?;
        // Several can be about one line.
        let is_last = shown
            .get(index + 1)
            .is_none_or(|next| (&next.path, next.span.line) != (path, span.line));
        if agent.is_some() && is_last && !code.is_empty() {
            writeln!(out, "    | {}", visible_code(code))?;
        }
    }
    let mut others: BTreeMap<_, usize> = BTreeMap::new();
    for finding in left_out {
        *others.entry((&finding.rule, finding.certain)).or_default() += 1;
    }
    for ((rule, certain), more) in others {
        if certain {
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

/// An agent gets the advice that it has already in short.
fn how_to_fix<'a>(
    out: &mut impl Write,
    findings: impl IntoIterator<Item = &'a Finding> + Clone,
    agent: Option<&ForAgent>,
) -> Result<()> {
    let has_advice = |finding: &Finding| agent.is_some_and(|agent| agent.told.has_advice(finding));
    // Each is printed once, so that many findings do not bury the instruction. A rule about
    // exceptions has several.
    let help: BTreeMap<_, _> = findings
        .clone()
        .into_iter()
        .filter(|finding| !finding.help.is_empty())
        .map(|finding| {
            let whole = finding.help.trim();
            let text = if has_advice(finding) {
                first_sentence(whole)
            } else {
                whole
            };
            ((&finding.rule, whole), text)
        })
        .collect();
    let is_cut = help.iter().any(|((_, whole), text)| whole != text);
    if !help.is_empty() {
        match agent.filter(|_| is_cut) {
            Some(agent) => writeln!(
                out,
                "\nHow to fix, in short where you were told before. `{}` with the file prints all of it:",
                agent.command()
            )?,
            None => writeln!(out, "\nHow to fix:")?,
        }
        for ((rule, _), text) in help {
            writeln!(out, "  {rule}: {}", text.replace('\n', "\n    "))?;
        }
    }
    // Problems with a file or an exception are guardlint's own, and have no way around them.
    let mut about_rules = findings
        .clone()
        .into_iter()
        .filter(|finding| !finding.rule.starts_with("guardlint/"))
        .peekable();
    let has_rules = about_rules.peek().is_some();
    let can_except = findings.into_iter().any(|finding| finding.can_except);
    if has_rules && about_rules.all(has_advice) {
        write!(out, "\nFix the cause")?;
        if can_except {
            write!(
                out,
                ", or say why the rule does not apply there: `# guardlint: ignore[plugin/rule] the reason`"
            )?;
        }
        writeln!(out, ".")?;
        return Ok(());
    }
    if has_rules {
        writeln!(
            out,
            "\nLook at each one and fix the cause. Code that does the same in a way that \
             guardlint misses is not a fix."
        )?;
    }
    if can_except {
        writeln!(
            out,
            "If the rule does not apply there, say why on that line:\n  \
             # guardlint: ignore[plugin/rule] the reason"
        )?;
    }
    Ok(())
}

/// What to do, as far as a rule says that first. A dot before a small letter may be part of a name or short for
/// something.
fn first_sentence(text: &str) -> &str {
    let line = text.lines().next().unwrap_or_default();
    let ends = line.match_indices(". ").find(|(at, _)| {
        let next = line[at + 2..].chars().next();
        !next.is_some_and(char::is_lowercase)
    });
    ends.map_or(line, |(at, _)| &line[..=at])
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

/// A line of code, with what can't be seen or changes how the rest looks spelled out. A tab is one space.
fn visible_code(code: &str) -> String {
    let mut shown = String::new();
    for letter in code.chars() {
        let is_hidden = letter.is_control()
            || matches!(
                letter,
                '\u{ad}' | '\u{61c}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
                // Spaces without width, joiners, other line breaks and changes of direction.
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
                // Letters that show nothing.
                | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}'
                // Tags, which can hold a text of their own.
                | '\u{e0000}'..='\u{e0fff}'
            );
        match letter {
            '\t' => shown.push(' '),
            _ if is_hidden => shown.extend(letter.escape_default()),
            _ => shown.push(letter),
        }
    }
    shown
}

/// Shows why the run failed, when no finding says so.
pub(crate) fn fail(format: Format, problem: &str) {
    match format {
        Format::Github => eprintln!("::error title=guardlint::{}", escape(problem)),
        Format::Text | Format::Json => eprintln!("error: {}", visible_lines(problem)),
    }
}

/// Shows something the user should know that is not a finding. In GitHub Actions, few people read
/// the log of a job that passed, so there it is an annotation.
pub(crate) fn warn(format: Format, notes: &[String]) {
    for note in notes {
        match format {
            Format::Github => eprintln!("::warning title=guardlint::{}", escape(note)),
            Format::Text | Format::Json => eprintln!("warning: {}", visible_lines(note)),
        }
    }
}

/// [`visible`] for text of several lines, such as an error with its causes.
pub(crate) fn visible_lines(text: &str) -> String {
    text.split('\n').map(visible).collect::<Vec<_>>().join("\n")
}

fn escape(text: &str) -> String {
    visible_lines(text).replace('%', "%25").replace('\n', "%0A")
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
            code: String::new(),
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
    fn github_gets_no_control_characters_either() {
        assert_eq!(escape("a\u{1b}[2K\r\nb"), "a\\u{1b}[2K\\r%0Ab");
    }

    #[test]
    fn short_advice_is_the_first_sentence() {
        for (text, short) in [
            ("Read `a.b` with x. y. Then stop.", "Read `a.b` with x. y."),
            ("Call it. `f` is no fix.", "Call it."),
            ("Do this\nThen that. End.", "Do this"),
            ("É. Ü.", "É."),
            ("One.", "One."),
            ("", ""),
        ] {
            assert_eq!(first_sentence(text), short);
        }
    }

    #[test]
    fn code_shows_what_can_not_be_seen() {
        assert_eq!(
            visible_code(
                "f(\"\\n\",\t'é 名 e\u{301}')\u{200b}\u{202e}\u{1b}[2K\u{e0041}\u{2028}\r"
            ),
            "f(\"\\n\", 'é 名 e\u{301}')\\u{200b}\\u{202e}\\u{1b}[2K\\u{e0041}\\u{2028}\\r"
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
