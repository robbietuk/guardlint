//! The project as it was at an earlier commit.
//!
//! Nothing is checked out. The old version is the files on disk, apart from those that changed
//! since, so it is read with the same environment and the same files that git ignores.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};

use crate::config::Config;
use crate::files::{self, PathMatcher};
use crate::git::{self, Trust};

/// Where a change began.
#[derive(Debug, Clone)]
pub struct Commit {
    /// As the user wrote it.
    pub name: String,
    id: String,
    places: Places,
}

/// A project may be reached through a link, and git knows only where it really is. Here, a "real" path is
/// one as git sees it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Places {
    /// The top folder of the repository.
    pub(crate) top: PathBuf,
    root: PathBuf,
    /// A folder as the project's paths have it, and really: the top one, if the project's path has it.
    shown: PathBuf,
    real: PathBuf,
    pub(crate) trust: Trust,
}

impl Places {
    pub(crate) fn find(root: &Path, trust: Trust) -> Result<Self> {
        let ask = |what| -> Result<String> {
            let answer = git::output(git::command(root, trust).args(["rev-parse", what]))
                .context("could not ask git about the repository")?;
            let answer = String::from_utf8_lossy(&answer);
            Ok(answer.trim_end_matches(['\n', '\r']).to_string())
        };
        let top = PathBuf::from(ask("--show-toplevel")?);
        let inside = files::absolute(Path::new(&ask("--show-prefix")?), Path::new(""));
        let has_top = !inside.as_os_str().is_empty() && root.ends_with(&inside);
        let shown = root.ancestors().nth(inside.components().count());
        // The names can be the same by chance.
        let is_top = |shown: &&Path| shown.canonicalize().ok() == top.canonicalize().ok();
        let (shown, real) = match shown.filter(|_| has_top).filter(is_top) {
            Some(shown) => (shown.to_path_buf(), top.clone()),
            None => (root.to_path_buf(), top.join(&inside).components().collect()),
        };
        Ok(Self {
            top,
            root: root.to_path_buf(),
            shown,
            real,
            trust,
        })
    }

    fn real(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.shown)
            .map_or_else(|_| path.to_path_buf(), |rest| self.real.join(rest))
    }

    /// The other way round.
    pub(crate) fn shown(&self, real: &Path) -> PathBuf {
        real.strip_prefix(&self.real)
            .map_or_else(|_| real.to_path_buf(), |rest| self.shown.join(rest))
    }
}

impl Commit {
    /// The last commit that `name` and the current one have in common, for the repository that
    /// `root` is in. What was done on the main branch since then is not part of the change.
    pub fn find(root: &Path, name: &str, trust: Trust) -> Result<Self> {
        let places = Places::find(root, trust)
            .context("--since needs the project to be in a git repository")?;
        let wanted = format!("{name}^{{commit}}");
        let asked = git::output(git::command(root, trust).args(["rev-parse", "--verify", &wanted]));
        // git takes a name that starts with a dash for an option.
        let Some(asked) = asked.ok().filter(|_| !name.starts_with('-')) else {
            bail!(
                "--since: there is no commit `{name}` here. If it is on a server, fetch it first. In \
                 GitHub Actions, give actions/checkout `fetch-depth: 0`."
            );
        };
        let asked = String::from_utf8_lossy(&asked).trim().to_string();
        // During a merge that is not committed yet, the files on disk have both sides in them.
        // `git merge-base MERGE_HEAD` would take only the first of several branches.
        let merging =
            git::output(git::command(root, trust).args(["rev-parse", "--git-path", "MERGE_HEAD"]))?;
        let merging = String::from_utf8_lossy(&merging);
        let merging = std::fs::read_to_string(root.join(merging.trim_end_matches(['\n', '\r'])));
        let merging = merging.unwrap_or_default();
        let common = git::command(root, trust)
            .args(["merge-base", &asked, "HEAD"])
            .args(merging.lines())
            .output()
            .context("could not run git")?;
        let common = String::from_utf8_lossy(&common.stdout).trim().to_string();
        if common.is_empty() {
            bail!(
                "--since: `{name}` and the current commit have no commit in common. If this clone is \
                 shallow, get the rest with `git fetch --unshallow`. In GitHub Actions, give \
                 actions/checkout `fetch-depth: 0`."
            );
        }
        Ok(Self {
            name: name.to_string(),
            id: common,
            places,
        })
    }
}

/// What was at a path, as far as that differs from what is there now.
#[derive(Debug)]
pub(crate) enum Old<'a> {
    Text(&'a [u8]),
    /// The names in it that lead to a file that has changed. The others are on disk.
    Folder(&'a BTreeMap<String, FileKind>),
    /// It was not there yet.
    Absent,
    /// The same as what is on disk at this path, which is another one if a link led there.
    Same(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    File,
    Folder,
    Link,
}

/// The files at a commit that differ from those on disk now. Every path in here is a real one.
#[derive(Debug, Default)]
pub(crate) struct Before {
    places: Places,
    /// What was in each file that has changed, or `None` for one that was not there yet.
    changed: HashMap<PathBuf, Option<Vec<u8>>>,
    folders: HashMap<PathBuf, BTreeMap<String, FileKind>>,
    /// Where each link led.
    links: HashMap<PathBuf, PathBuf>,
    /// The old path of each file that was renamed.
    renamed: HashMap<PathBuf, PathBuf>,
    /// Every file that was there, with git's id for what was in it.
    existed: HashMap<PathBuf, String>,
    /// The top folder of each other repository inside this one.
    submodules: Vec<PathBuf>,
    /// What the comparison leaves out.
    pub notes: Vec<String>,
    /// Files that git does not track, at the path of one that was there.
    replaced: HashSet<PathBuf>,
}

impl Before {
    /// `wanted` are the files to compare, of whichever kind.
    pub(crate) fn read(commit: &Commit, wanted: &[&Path]) -> Result<Self> {
        let top = &commit.places.top;
        let trust = commit.places.trust;
        let mut before = Self {
            places: commit.places.clone(),
            ..Self::default()
        };
        before.list_files(&commit.id)?;
        // Those of any kind are read. Others only if reading Python code can depend on them.
        let wanted: HashSet<PathBuf> = wanted
            .iter()
            .flat_map(|path| [commit.places.real(path), before.follow(path)])
            .collect();

        let changes = before.list_changes(&commit.id)?;
        let mut old = Vec::new();
        let mut old_links = Vec::new();
        // Many files can take the place of one.
        let mut changed_submodules = BTreeSet::new();
        let mut fields = git::names(&changes);
        while let Some(change) = fields.next() {
            // As in `:100644 100644 <old id> <new id> R086`, then the path, or two for a rename.
            let parts: Vec<&str> = change.trim_start_matches(':').split(' ').collect();
            let [mode, _, id, _, status] = parts[..] else {
                bail!("could not understand what git says about a change: {change}");
            };
            let mut path = || fields.next().map(|name| top.join(name));
            let from = path().context("git names no file for a change")?;
            let mut is_wanted = wanted.contains(&from) || may_matter(&from);
            if status.starts_with('R') {
                let to = path().context("git gives no new name for a renamed file")?;
                is_wanted |= wanted.contains(&to);
                before.changed.entry(to.clone()).or_insert(None);
                before.renamed.insert(to, from.clone());
            }
            let submodule = before.submodules.iter().find(|top| from.starts_with(top));
            if let Some(submodule) = submodule {
                // Nothing says what was in it, so what is there now stands for that.
                changed_submodules.insert(submodule.clone());
            } else if mode == LINK {
                old_links.push(from);
            } else if mode.starts_with(FILE) {
                if is_wanted {
                    old.push((from, id.to_string()));
                }
            } else if status != "U" {
                before.changed.entry(from).or_insert(None);
            }
        }
        before.notes.extend(changed_submodules.iter().map(|submodule| {
            let shown = commit.places.shown(submodule);
            format!(
                "the submodule {} changed, and its old code was not read, so findings that depend on \
                 it may be reported as new when they are old, or the other way round",
                shown
                    .strip_prefix(&commit.places.root)
                    .unwrap_or(&shown)
                    .display()
            )
        }));
        // git says nothing about a file that it was told not to look at.
        let flagged = git::output(git::command(top, trust).args(["ls-files", "-v", "-z"]))
            .context("could not list the files that git tracks")?;
        let known: HashSet<PathBuf> = old.iter().map(|(path, _)| path.clone()).collect();
        for entry in git::names(&flagged) {
            let Some((flag, name)) = entry.split_once(' ') else {
                continue;
            };
            let path = top.join(name);
            // One that is not on disk was left out on purpose, from both versions.
            if (flag == "S" || flag.starts_with(|flag: char| flag.is_ascii_lowercase()))
                && (wanted.contains(&path) || may_matter(&path))
                && let Some(id) = before.existed.get(&path)
                && path.is_file()
                && !known.contains(&path)
            {
                old.push((path, id.clone()));
            }
        }
        for (path, text) in contents(top, trust, old)? {
            before.changed.insert(path, Some(text));
        }

        // Without these, a module would be there or not depending on `git add`.
        let new = git::output(git::command(top, trust).args([
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
        ]))
        .context("could not list the files that git does not track")?;
        let new: Vec<String> = git::names(&new).collect();
        // An environment that `.gitignore` does not list is still today's environment.
        for name in files::not_installed(&new) {
            let path = top.join(name);
            if before.existed.contains_key(&path) {
                before.replaced.insert(path.clone());
            }
            before.changed.entry(path).or_insert(None);
        }
        before.list_folders(&old_links);
        Ok(before)
    }

    /// What git says has changed since, one line for each file.
    fn list_changes(&mut self, commit: &str) -> Result<Vec<u8>> {
        let list = |submodules| {
            let mut git = git::comparing(&self.places.top, self.places.trust)?;
            git.args([
                "diff",
                "--raw",
                "-z",
                "--no-abbrev",
                "--find-renames",
                // The time grows with the square of this. It is about ten seconds here.
                "-l3000",
                "--no-relative",
                "--no-ext-diff",
                submodules,
                commit,
                "--",
            ]);
            git::output_and_warnings(&mut git)
        };
        // Looking for edits in a submodule goes through its own settings, which `comparing` does not read.
        if self.places.trust == Trust::Untrusted && !self.submodules.is_empty() {
            self.notes.push(
                "edits in submodules that are not committed were not looked for, because the \
                 repository may not be trusted"
                    .to_string(),
            );
        }
        let submodules = match self.places.trust {
            Trust::Trusted => "--ignore-submodules=untracked",
            Trust::Untrusted => "--ignore-submodules=dirty",
        };
        let (changes, warnings) = match list(submodules) {
            Ok(answer) => answer,
            // That looks into each submodule, and one of them may be damaged.
            Err(error) => {
                let answer = list("--ignore-submodules=dirty")
                    .context("could not compare with the older commit")?;
                self.notes.push(format!(
                    "edits in submodules that are not committed were not looked for, because git \
                     could not read one: {error:#}"
                ));
                answer
            }
        };
        // The rest of the sentence depends on the language.
        if warnings.contains("renameLimit") {
            self.notes.push(
                "so many files were added and removed that git did not look for all renames, so old \
                 findings in files that were renamed and edited may be reported as new"
                    .to_string(),
            );
        }
        Ok(changes)
    }

    fn list_files(&mut self, commit: &str) -> Result<()> {
        let top = &self.places.top;
        let listed = git::output(git::command(top, self.places.trust).args([
            "ls-tree",
            "-r",
            "-z",
            "--full-tree",
            commit,
        ]))
        .context("could not list the files at the older commit")?;
        let mut links = Vec::new();
        for entry in git::names(&listed) {
            // As in `100644 blob <id>`, a tab and the path.
            let (about, name) = entry
                .split_once('\t')
                .with_context(|| format!("could not understand how git lists a file: {entry}"))?;
            let path = top.join(name);
            let id = about.rsplit(' ').next().unwrap_or_default().to_string();
            if about.starts_with(LINK) {
                links.push((path, id));
            } else if about.starts_with(FILE) {
                self.existed.insert(path, id);
            } else {
                self.submodules.push(path);
            }
        }
        for (path, target) in contents(top, self.places.trust, links)? {
            let folder = path.parent().unwrap_or(top);
            let target = String::from_utf8_lossy(&target);
            let target = files::absolute(folder, Path::new(&*target));
            self.links.insert(path, target);
        }
        Ok(())
    }

    fn list_folders(&mut self, links: &[PathBuf]) {
        let files = self.changed.iter().filter(|(_, text)| text.is_some());
        let files = files.map(|(path, _)| (path.as_path(), FileKind::File));
        let links = links.iter().map(|path| (path.as_path(), FileKind::Link));
        for (path, mut kind) in files.chain(links) {
            for (inner, outer) in path.ancestors().zip(path.ancestors().skip(1)) {
                if let Some(name) = inner.file_name() {
                    let name = name.to_string_lossy().into_owned();
                    let folder = self.folders.entry(outer.to_path_buf()).or_default();
                    folder.insert(name, kind);
                }
                if outer == self.places.top {
                    break;
                }
                kind = FileKind::Folder;
            }
        }
    }

    /// The real path that `path` led to.
    fn follow(&self, path: &Path) -> PathBuf {
        let mut path = self.places.real(path);
        if self.links.is_empty() {
            return path;
        }
        // Links can go round in a circle.
        for _ in 0..40 {
            let next = path.ancestors().find_map(|part| {
                let target = self.links.get(part)?;
                Some(target.join(path.strip_prefix(part).ok()?))
            });
            let Some(next) = next else { break };
            // `join` with nothing adds a slash.
            path = next.components().collect();
        }
        path
    }

    /// Where on disk to look for what is still the same.
    pub(crate) fn followed(&self, path: &Path) -> PathBuf {
        self.places.shown(&self.follow(path))
    }

    pub(crate) fn at(&self, path: &Path) -> Old<'_> {
        let path = self.follow(path);
        if let Some(Some(text)) = self.changed.get(&path) {
            return Old::Text(text);
        }
        if let Some(names) = self.folders.get(&path) {
            return Old::Folder(names);
        }
        // Something new may be in the place of a folder, and so may a link to one.
        if path.ancestors().any(|part| self.changed.contains_key(part)) {
            return Old::Absent;
        }
        Old::Same(self.places.shown(&path))
    }

    /// The old path of a file that git sees as renamed.
    pub(crate) fn moved_from(&self, path: &Path) -> Option<PathBuf> {
        let old = self.renamed.get(&self.places.real(path))?;
        Some(self.places.shown(old))
    }

    /// Whether the file at `path` is the same as it was there.
    pub(crate) fn is_same(&self, path: &Path) -> bool {
        matches!(self.at(path), Old::Same(_))
    }

    /// Where a file was. `None` when it is new, or was not checked there. `config` has today's settings.
    pub(crate) fn old_path(
        &self,
        path: &Path,
        config: &Config,
        exclude: &PathMatcher,
    ) -> Option<PathBuf> {
        let followed = self.follow(path);
        let real = self.places.real(path);
        if self.existed.contains_key(&followed) {
            // A copy that took the place of a link is new, unless what the link led to is gone or has
            // moved here.
            let was_link = |part: &Path| {
                self.links.contains_key(part) && !self.places.shown(part).is_symlink()
            };
            let was_at = self.places.shown(&followed);
            let is_copy = real.ancestors().any(was_link)
                && was_at.exists()
                && was_at.canonicalize().ok() != path.canonicalize().ok();
            return (!is_copy).then(|| path.to_path_buf());
        }
        // A link to a folder may have been renamed, and the file is named through it.
        let through_link = || {
            real.ancestors().skip(1).find_map(|part| {
                let old = self.renamed.get(part)?;
                let old = old.join(real.strip_prefix(part).ok()?);
                self.existed.contains_key(&self.follow(&old)).then_some(old)
            })
        };
        let renamed = self.renamed.get(&real);
        let renamed = renamed.or_else(|| self.renamed.get(&followed)).cloned();
        let old = &renamed.or_else(through_link)?;
        // git goes by the text of a link, which can lead to another file from another folder.
        let led_to = self.follow(old);
        if led_to != *old {
            let now = path.canonicalize().ok()?;
            let is_same = self.places.shown(&led_to).canonicalize().ok().as_ref() == Some(&now);
            // On Windows, git and Rust write the same path in two ways.
            let top = &self.places.top;
            let now = now.strip_prefix(top.canonicalize().ok()?).ok();
            let was_renamed = now.and_then(|now| self.renamed.get(&top.join(now))) == Some(&led_to);
            if !is_same && (!was_renamed || self.replaced.contains(&led_to)) {
                return None;
            }
        }
        // Another file that is there now stands for the old one.
        if self.replaced.contains(old) {
            return None;
        }
        let old = self.places.shown(old);
        if !old.starts_with(&self.places.root) || (files::is_python(path) && !self.was_python(&old))
        {
            return None;
        }
        // The settings may have moved along with the file.
        let was_checked = match self.settings(config) {
            Some(then) => {
                // With a mistake in it, nothing was checked. The rest of the change should not suffer.
                let excluded = PathMatcher::new(&then.exclude).unwrap_or_default();
                self.was_checked(&old, path, (&then, &excluded), config)
            }
            None => self.was_checked(&old, path, (config, exclude), config),
        };
        was_checked.then_some(old)
    }

    /// The rest of the project then: every file that a run on all of it checked, without `checked`. `now` has
    /// the files of today, for those that git does not list, as in a submodule.
    pub(crate) fn others<'a>(
        &self,
        checked: impl Iterator<Item = &'a PathBuf>,
        now: Vec<PathBuf>,
        config: &Config,
        exclude: &PathMatcher,
    ) -> BTreeSet<PathBuf> {
        let then = self.settings(config);
        let old_exclude = then
            .as_ref()
            .map(|then| PathMatcher::new(&then.exclude).unwrap_or_default());
        let then = then.as_ref().unwrap_or(config);
        let exclude = old_exclude.as_ref().unwrap_or(exclude);
        let checked: HashSet<PathBuf> = checked.map(|path| self.follow(path)).collect();
        let existed = self.existed.keys().map(|path| self.places.shown(path));
        let existed = existed.filter(|path| self.was_python(path));
        let unchanged = now
            .into_iter()
            .filter(|path| matches!(self.at(path), Old::Same(_)));
        existed
            .chain(unchanged)
            .filter(|path| !checked.contains(&self.follow(path)))
            .filter(|path| {
                let path = self.within(&then.root, path);
                self.is_included(&path, then)
                    && !exclude.matches(&files::display_path(&then.root, &path))
            })
            // One that is not on disk was left out on purpose.
            .filter(|path| match self.at(path) {
                Old::Text(_) => true,
                Old::Same(now) => now.is_file(),
                Old::Folder(_) | Old::Absent => false,
            })
            .collect()
    }

    fn was_python(&self, path: &Path) -> bool {
        match self.at(path) {
            Old::Text(text) if files::goes_by_first_line(path) => files::runs_python(text),
            // The path itself may have gone through a link that is not there any more.
            Old::Same(now) => files::is_python(path) || files::is_python(&now),
            _ => files::is_python(path),
        }
    }

    /// The settings as they were, if they have changed and could be read.
    pub(crate) fn settings(&self, config: &Config) -> Option<Config> {
        let renamed = |file: &PathBuf| self.renamed.get(&self.follow(file));
        let earlier = config.file.as_ref().and_then(renamed);
        let earlier = earlier.map(|file| self.places.shown(file));
        // They can move from one of these files to another, also into a folder.
        let others = config
            .root
            .ancestors()
            .take_while(|folder| self.places.real(folder).starts_with(&self.places.top))
            .flat_map(|folder| ["guardlint.toml", "pyproject.toml"].map(|name| folder.join(name)));
        // Not in git, but not new either: git ignores it, or it is outside the repository. Then it is
        // taken to be unchanged, as every such file is.
        let is_untracked = |file: &PathBuf| {
            !self.existed.contains_key(&self.follow(file)) && matches!(self.at(file), Old::Same(_))
        };
        if config.file.as_ref().is_some_and(is_untracked) {
            return None;
        }
        let mut had_any = false;
        for file in config.file.clone().into_iter().chain(earlier).chain(others) {
            if !self.existed.contains_key(&self.follow(&file)) {
                continue;
            }
            let text = match self.at(&file) {
                Old::Text(text) => text.to_vec(),
                Old::Same(_) if config.file.as_ref() == Some(&file) => return None,
                Old::Same(path) => std::fs::read(path).unwrap_or_default(),
                Old::Folder(_) | Old::Absent => continue,
            };
            let table = String::from_utf8(text)
                .ok()
                .and_then(|text| text.parse().ok());
            let Some(table): Option<toml::Table> = table else {
                had_any = true;
                continue;
            };
            // A `pyproject.toml` without settings for guardlint is not where they were.
            let is_other = file.ends_with("pyproject.toml")
                && table
                    .get("tool")
                    .and_then(|tool| tool.get("guardlint"))
                    .is_none();
            if is_other {
                continue;
            }
            if let Ok(then) = Config::from_document(&file, table, &config.plugin_sections) {
                return Some(then);
            }
            had_any = true;
        }
        if had_any || config.file.is_none() {
            return None;
        }
        Config::from_table(toml::Table::new(), &config.root, &config.plugin_sections).ok()
    }

    /// The path that settings in `root` had for a file: they may be in the folder that a link led to.
    pub(crate) fn within(&self, root: &Path, path: &Path) -> PathBuf {
        let followed = self.followed(path);
        if !path.starts_with(root) && followed.starts_with(root) {
            followed
        } else {
            path.to_path_buf()
        }
    }

    /// Whether a run on the whole project, with these settings, looked in the folder of this file.
    pub(crate) fn is_included(&self, path: &Path, config: &Config) -> bool {
        if config.include.is_empty() {
            return path.starts_with(&config.root)
                || self.follow(path).starts_with(self.follow(&config.root));
        }
        let path = self.follow(path);
        let folders = &config.include;
        let mut folders = folders.iter().map(|to| files::absolute(&config.root, to));
        folders.any(|folder| path.starts_with(self.follow(&folder)))
    }

    /// Whether a file that is checked at `new` was checked at `old`, going by the settings then.
    fn was_checked(
        &self,
        old: &Path,
        new: &Path,
        (then, excluded): (&Config, &PathMatcher),
        now: &Config,
    ) -> bool {
        let old = &self.within(&then.root, old);
        // A file that is outside `include` is checked when it is named.
        !excluded.matches(&files::display_path(&then.root, old))
            && (self.is_included(old, then) || !self.is_included(new, now))
    }
}

/// How git writes what kind of file something is.
const LINK: &str = "120000";
const FILE: &str = "100";

/// Whether reading Python code can depend on this file. That leaves out images and the like, which can be
/// large.
fn may_matter(path: &Path) -> bool {
    path.extension().is_none_or(|kind| {
        ["py", "pyi", "pyw", "ipynb", "typed", "toml"]
            .iter()
            .any(|known| kind == *known)
    })
}

/// Reads what git has stored for each path, given with its id.
fn contents(
    top: &Path,
    trust: Trust,
    wanted: Vec<(PathBuf, String)>,
) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let mut git = git::command(top, trust)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("could not run git")?;
    let mut input = git.stdin.take().context("the input was piped")?;
    let mut output = BufReader::new(git.stdout.take().context("the output was piped")?);
    let ids: String = wanted.iter().map(|(_, id)| format!("{id}\n")).collect();
    // git answers while it reads, so one of the two would wait forever for the other.
    let writer = std::thread::spawn(move || input.write_all(ids.as_bytes()));
    let mut found = Vec::with_capacity(wanted.len());
    for (path, _) in wanted {
        // As in `<id> blob 120`, then the text and a line break.
        let mut header = String::new();
        output.read_line(&mut header)?;
        let size = header
            .trim_end()
            .rsplit_once(" blob ")
            .and_then(|(_, size)| size.parse::<usize>().ok())
            .with_context(|| format!("git could not read the old version of {}", path.display()))?;
        let mut text = vec![0; size + 1];
        output.read_exact(&mut text)?;
        text.pop();
        found.push((path, text));
    }
    drop(output);
    // A failure to write shows as a missing answer.
    let _ = writer.join();
    git.wait()?;
    Ok(found)
}
