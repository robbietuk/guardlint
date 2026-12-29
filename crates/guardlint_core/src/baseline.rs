//! Recorded violations, so that a project with old problems can start using a rule today.
//!
//! The file names each violation by the code of its statement and the function or class around it. A count
//! would let a new violation take the place of a fixed one, and positions change with every edit.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::before::Commit;
use crate::config::picks;
use crate::engine::{Engine, Exception, Report, Silenced, could_not_check};
use crate::finding::Finding;
use crate::place::key;

const FILE: &str = "guardlint-baseline.json";

/// How many violations there are, by file, then rule, then place.
type Violations = BTreeMap<String, BTreeMap<String, BTreeMap<String, usize>>>;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    violations: Violations,
}

/// How many violations there are, by file, rule and [`key`] of the place.
type Counts<'a> = BTreeMap<(&'a str, &'a str, String), usize>;

/// What is left after recorded violations are taken out.
#[derive(Debug, Clone, Default)]
pub struct Compared {
    pub new: Vec<Finding>,
    /// How many findings were recorded before.
    pub recorded: usize,
    /// How many recorded violations are gone, so that the record can shrink.
    pub gone: usize,
    /// How many findings were there before the change, when only a change was asked about.
    pub older: Option<Older>,
    /// What the user should know about the record.
    pub notes: Vec<String>,
    /// How to take out of the record what does not belong there any more.
    pub how_to_shrink: &'static str,
}

#[derive(Debug, Clone)]
pub struct Older {
    /// The commit, as the user wrote it.
    pub since: String,
    pub count: usize,
    /// What could not be compared.
    pub notes: Vec<String>,
}

impl Compared {
    /// Takes out what was found at an earlier commit too, in the same way as recorded violations.
    pub fn since(mut self, engine: &Engine, commit: &Commit) -> Result<Self> {
        let paths: BTreeSet<&str> = self.new.iter().map(|found| found.path.as_str()).collect();
        let mut old = before(
            engine,
            commit,
            &paths,
            "What it missed there is reported as new.",
        )?;
        let notes = std::mem::take(&mut old.notes);
        let old = old.into_findings();
        let (before, now) = (places(&old), places(&self.new));
        let is_new: Vec<bool> = self
            .new
            .iter()
            .map(|finding| {
                let place = place(finding);
                let (then, now) = (before.get(&place), now.get(&place));
                // Nothing says what else is in a file that can't be checked. And what was only
                // possible may be certain now.
                could_not_check(finding)
                    || now.map(|now| now.all) > then.map(|then| then.all)
                    || (finding.certain
                        && now.map(|now| now.certain) > then.map(|then| then.certain))
            })
            .collect();
        let count = is_new.iter().filter(|&&is_new| !is_new).count();
        let mut each = is_new.into_iter();
        self.new.retain(|_| each.next().unwrap_or(true));
        self.older = Some(Older {
            since: commit.name.clone(),
            count,
            notes,
        });
        Ok(self)
    }
}

impl Report {
    /// Takes out the exceptions that were there at an earlier commit too. They are compared by what they
    /// silence, in the same way as findings, so another reason alone does not make one new.
    pub fn take_out_older_exceptions(&mut self, engine: &Engine, commit: &Commit) -> Result<Older> {
        let all = std::mem::take(&mut self.exceptions);
        let paths: BTreeSet<&str> = all.iter().map(|found| found.path.as_str()).collect();
        let old = before(
            engine,
            commit,
            &paths,
            "Exceptions for such a rule may be listed as new when they are old.",
        )?;
        let silenced_before = sum(old.exceptions.iter().flat_map(silenced));
        let silenced_now = sum(all.iter().flat_map(silenced));
        let about_before = sum(old.exceptions.iter().flat_map(commented));
        let about_now = sum(all.iter().flat_map(commented));
        let (new, older): (Vec<_>, Vec<_>) = all.iter().partition(|exception| {
            // One that starts to silence something is new, although the comment was there.
            silenced(exception).any(|(place, _)| has_more(&place, &silenced_before, &silenced_now))
                || commented(exception).any(|(place, _)| {
                    !exception.silences.contains_key(place.1)
                        && has_more(&place, &about_before, &about_now)
                })
        });
        let count = older.len();
        self.exceptions = new.into_iter().cloned().collect();
        Ok(Older {
            since: commit.name.clone(),
            count,
            notes: old.notes,
        })
    }
}

/// What `paths` had at an earlier commit. See [`Engine::check_before`].
fn before(
    engine: &Engine,
    commit: &Commit,
    paths: &BTreeSet<&str>,
    if_failed: &str,
) -> Result<Report> {
    // Most runs find nothing, and then there is no need to read anything twice.
    if paths.is_empty() {
        return Ok(Report::default());
    }
    engine
        .check_before(commit, paths, if_failed)
        .with_context(|| format!("while checking the code at `{}`", commit.name))
}

type ByPlace<'a> = ((&'a str, &'a str, String), Silenced);

/// Each file, rule and place, and what the exception silences there.
fn silenced(exception: &Exception) -> impl Iterator<Item = ByPlace<'_>> {
    exception.silences.iter().flat_map(|(rule, places)| {
        places.iter().map(|(place, &silenced)| {
            let place = (exception.path.as_str(), rule.as_str(), key(place));
            (place, silenced)
        })
    })
}

/// Each file and rule, and the code that the exception is about, whether or not it silences anything.
fn commented(exception: &Exception) -> impl Iterator<Item = ByPlace<'_>> {
    exception.rules.iter().map(|rule| {
        let place = (exception.path.as_str(), rule.as_str(), key(&exception.code));
        let one = Silenced {
            matches: 1,
            ..Silenced::default()
        };
        (place, one)
    })
}

type Sums<'a> = BTreeMap<(&'a str, &'a str, String), Silenced>;

fn sum<'a>(places: impl Iterator<Item = ByPlace<'a>>) -> Sums<'a> {
    let mut sums = Sums::new();
    for (place, silenced) in places {
        let sum = sums.entry(place).or_default();
        sum.matches += silenced.matches;
        sum.findings += silenced.findings;
        sum.certain += silenced.certain;
    }
    sums
}

fn has_more(place: &(&str, &str, String), before: &Sums, now: &Sums) -> bool {
    let at = |sums: &Sums| sums.get(place).copied().unwrap_or_default();
    let (before, now) = (at(before), at(now));
    now.matches > before.matches || now.findings > before.findings || now.certain > before.certain
}

/// The file, the rule, what is wrong if that is with an exception, and [`key`] of the place.
type Place<'a> = (&'a str, &'a str, &'a str, String);

fn place(finding: &Finding) -> Place<'_> {
    // One exception can be wrong in several ways. Other messages may change without the code.
    let message = if finding.rule.starts_with("guardlint/") {
        &finding.message
    } else {
        ""
    };
    (&finding.path, &finding.rule, message, key(&finding.place))
}

#[derive(Default)]
struct Count {
    all: usize,
    certain: usize,
}

fn places(findings: &[Finding]) -> BTreeMap<Place<'_>, Count> {
    let mut counts: BTreeMap<_, Count> = BTreeMap::new();
    for finding in findings {
        let count = counts.entry(place(finding)).or_default();
        count.all += 1;
        count.certain += usize::from(finding.certain);
    }
    counts
}

/// Puts `text` in a file so that it holds either all of the old text or all of the new, also when
/// the disk is full or guardlint is stopped halfway.
pub fn replace(path: &Path, text: &str) -> Result<()> {
    // Only what the link points to is replaced, not the link.
    let path = if path.is_symlink() {
        path.canonicalize()?
    } else {
        path.to_path_buf()
    };
    let old = match File::options().write(true).open(&path) {
        Ok(file) => Some(file.metadata()?),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        // Putting another file in its place could work even so, but someone protected this one.
        Err(error) => return Err(error.into()),
    };
    let mut new = tempfile::Builder::new();
    new.prefix(".guardlint-").suffix(".tmp");
    // Without this, only the user who runs guardlint could read the record.
    #[cfg(unix)]
    new.permissions(PermissionsExt::from_mode(0o666));
    // Only a file in the same folder is sure to be on the same disk, and can take the other's place.
    let folder = path.parent().context("it is not in a folder")?;
    let mut new = new.tempfile_in(folder)?;
    new.write_all(text.as_bytes())?;
    if let Some(old) = old {
        // Only an administrator can give a file away. For others, a file of their own has to do.
        #[cfg(unix)]
        let _ = fchown(new.as_file(), Some(old.uid()), Some(old.gid()));
        new.as_file().set_permissions(old.permissions())?;
    }
    new.as_file().sync_all()?;
    new.persist(path)?;
    Ok(())
}

/// What has to happen before `guardlint baseline` no longer refuses comes first.
fn how_to_shrink(is_unreadable: bool, has_new: bool) -> &'static str {
    match (is_unreadable, has_new) {
        (false, false) => "Run `guardlint baseline` and commit the record.",
        (true, false) => {
            "`guardlint baseline` takes them out once every file can be checked. Then commit the record."
        }
        (false, true) => {
            "The record can't shrink while there are new violations. After fixing those, run \
             `guardlint baseline` and commit the record. If code was only moved or renamed, a \
             person can record it at its new place with `guardlint baseline --allow-more`."
        }
        (true, true) => {
            "The record can't shrink while there are new violations, or files that can't be checked. \
             After fixing those, run `guardlint baseline` and commit the record. If code was only \
             moved or renamed, a person can record it at its new place with \
             `guardlint baseline --allow-more`."
        }
    }
}

impl Baseline {
    pub fn path(root: &Path) -> PathBuf {
        root.join(FILE)
    }

    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = Self::path(root);
        // A link to nothing is a mistake, not a project without a record.
        if path.symlink_metadata().is_err() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("could not read {}", path.display()))?;
        serde_json::from_str(&text)
            .map(Some)
            .with_context(|| format!("could not read {}", path.display()))
    }

    /// Counts findings. Problems with guardlint's own comments and unreadable files are left
    /// out, because recording those would hide whatever else is in the file.
    pub fn of<'a>(findings: impl IntoIterator<Item = &'a Finding>) -> Self {
        let mut violations = Violations::new();
        for finding in findings {
            if !finding.rule.starts_with("guardlint/") {
                *violations
                    .entry(finding.path.clone())
                    .or_default()
                    .entry(finding.rule.clone())
                    .or_default()
                    .entry(finding.place.clone())
                    .or_default() += 1;
            }
        }
        Self { violations }
    }

    pub fn total(&self) -> usize {
        self.each().map(|(_, _, _, count)| count).sum()
    }

    /// How many violations each rule has, of those whose file and rule count.
    pub(crate) fn by_rule(&self, counts: impl Fn(&str, &str) -> bool) -> BTreeMap<&str, usize> {
        let mut rules = BTreeMap::new();
        for (_, rule, _, count) in self.each().filter(|(path, rule, _, _)| counts(path, rule)) {
            *rules.entry(rule).or_default() += count;
        }
        rules
    }

    /// Every path, rule and place, with its count.
    fn each(&self) -> impl Iterator<Item = (&str, &str, &str, usize)> {
        self.violations.iter().flat_map(|(path, rules)| {
            rules.iter().flat_map(move |(rule, places)| {
                places.iter().map(move |(place, &count)| {
                    (path.as_str(), rule.as_str(), place.as_str(), count)
                })
            })
        })
    }

    /// Writes the record. Everything in it must be in `old` too, apart from the rules that
    /// `allow_more` selects, so that new violations can't be hidden by recording them. That
    /// includes having no old record: otherwise deleting it would be a way around this.
    pub fn save(&self, engine: &Engine, old: Option<&Self>, allow_more: &[String]) -> Result<()> {
        for selector in allow_more {
            let runs = engine.rules().iter().any(|rule| picks(selector, &rule.id));
            if !runs && selector != "all" {
                bail!("`{selector}` in --allow-more is not a rule or plugin that runs");
            }
        }
        self.refuse_more_than(old, |rule| {
            allow_more.iter().any(|selector| picks(selector, rule))
        })?;
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        let path = Self::path(engine.root());
        replace(&path, &text).with_context(|| {
            format!(
                "could not write {}, so nothing was recorded",
                path.display()
            )
        })
    }

    fn refuse_more_than(&self, old: Option<&Self>, allowed: impl Fn(&str) -> bool) -> Result<()> {
        let mut checked = self.each().filter(|(_, rule, _, _)| !allowed(rule));
        let Some(old) = old else {
            if checked.next().is_some() {
                bail!(
                    "there is no {FILE} yet, so every violation is new. If this project never \
                     had one, use --allow-more without rule names to start it. If it was \
                     deleted, restore it."
                );
            }
            return Ok(());
        };
        let (old, now) = (old.counts(), self.counts());
        let new: Vec<String> = checked
            .filter_map(|(path, rule, place, _)| {
                let line = format!("  {path}: {rule}: {place}");
                let place = (path, rule, key(place));
                let count = now.get(&place).copied().unwrap_or(0);
                match old.get(&place).copied().unwrap_or(0) {
                    0 => Some(line),
                    before if count > before => {
                        Some(format!("{line} ({before} recorded, {count} now)"))
                    }
                    _ => None,
                }
            })
            .collect();
        if !new.is_empty() {
            bail!(
                "there are new violations, and the record may only shrink:\n{}\n\
                 Fix them, or if they really should be recorded, use --allow-more. It takes the \
                 names of rules, as in --allow-more local/no-print, to leave the others out.",
                new.join("\n")
            );
        }
        Ok(())
    }

    fn counts(&self) -> Counts<'_> {
        let mut counts = Counts::new();
        for (path, rule, place, count) in self.each() {
            *counts.entry((path, rule, key(place))).or_default() += count;
        }
        counts
    }

    /// Takes out recorded violations. When a place has more than were recorded, all of them are
    /// kept, since nothing says which one is new.
    pub fn compare(&self, engine: &Engine, mut report: Report) -> Compared {
        let ran: BTreeSet<&str> = engine.rules().iter().map(|rule| rule.id.as_str()).collect();
        let checked: BTreeSet<String> = report.readable().map(ToString::to_string).collect();
        let mut empty = BTreeSet::new();
        let seen: BTreeSet<&str> = report.paths.iter().map(String::as_str).collect();
        for path in self.violations.keys() {
            // A file that is gone or excluded has no violations left, whichever paths this run was
            // given. Nor does one that a run on the whole project passed over.
            if !engine.root().join(path).exists()
                || engine.excludes(path)
                || (report.is_whole && !seen.contains(path.as_str()))
            {
                empty.insert(path.as_str());
            }
        }
        let is_unreadable = report.unreadable().next().is_some() || !report.missed.is_empty();
        let missed = std::mem::take(&mut report.missed);
        // A rule that compares files may need one that it could not read to find something in another.
        let is_known = |path: &str, rule: &str| {
            ran.contains(rule)
                && (empty.contains(path) || (checked.contains(path) && !missed.contains_key(rule)))
        };
        let compared = self.take_out(report.into_findings(), is_known);
        let how_to_shrink = how_to_shrink(is_unreadable, Self::of(&compared.new).total() > 0);
        Compared {
            notes: self.removed_rules(engine, how_to_shrink),
            how_to_shrink,
            ..compared
        }
    }

    /// Says which rules in the record guardlint no longer has.
    fn removed_rules(&self, engine: &Engine, how_to_shrink: &str) -> Vec<String> {
        let rules: BTreeSet<&str> = self.each().map(|(_, rule, _, _)| rule).collect();
        rules
            .into_iter()
            .filter_map(|rule| {
                let instead = engine.instead_of_removed(rule)?;
                Some(format!(
                    "{FILE} has violations of `{rule}`, a rule that was removed from guardlint. \
                     {how_to_shrink} {instead}"
                ))
            })
            .collect()
    }

    /// `is_known` tells for which files and rules `findings` says everything.
    fn take_out(&self, findings: Vec<Finding>, is_known: impl Fn(&str, &str) -> bool) -> Compared {
        let now = Self::of(&findings);
        let (now, before) = (now.counts(), self.counts());
        let mut result = Compared::default();
        for finding in findings {
            let place = (
                finding.path.as_str(),
                finding.rule.as_str(),
                key(&finding.place),
            );
            // Problems with guardlint's own comments are never counted, so they are always new.
            let recorded = before.get(&place).copied().unwrap_or(0);
            if recorded > 0 && now.get(&place).copied().unwrap_or(0) <= recorded {
                result.recorded += 1;
            } else {
                result.new.push(finding);
            }
        }
        result.gone = before
            .iter()
            .filter(|((path, rule, _), _)| is_known(path, rule))
            .map(|(place, count)| count.saturating_sub(now.get(place).copied().unwrap_or(0)))
            .sum();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::Span;

    fn findings(count: usize) -> Vec<Finding> {
        (1..=count)
            .map(|line| Finding {
                path: "a.py".into(),
                span: Span {
                    line,
                    column: 1,
                    end_line: line,
                    end_column: 2,
                },
                rule: "x/y".into(),
                message: String::new(),
                certain: true,
                help: String::new(),
                place: "f: g()".into(),
                code: String::new(),
                can_except: true,
            })
            .collect()
    }

    #[test]
    fn hides_recorded_violations_until_there_are_more() {
        let baseline = Baseline::of(&findings(2));
        assert_eq!(baseline.total(), 2);
        for (count, new, recorded, gone) in [(0, 0, 0, 2), (1, 0, 1, 1), (2, 0, 2, 0), (3, 3, 0, 0)]
        {
            let compared = baseline.take_out(findings(count), |_, _| true);
            assert_eq!(
                (compared.new.len(), compared.recorded, compared.gone),
                (new, recorded, gone),
                "{count} findings"
            );
        }
    }
}
