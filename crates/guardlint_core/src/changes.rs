//! Which files a coding agent changed, when all that is known is that it ran a command.
//!
//! git knows which files differ from the last commit. A record in git's own folder says which of those
//! were looked at already, so that each change is looked at once.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::SystemTime;

use anyhow::{Context, Result, bail};

use crate::before::Places;
use crate::files;
use crate::git::{self, Trust};

/// In git's folder for this worktree, where git does not look at it.
const RECORD: &str = "guardlint-hook.json";

/// A number that stands for what is in each file, by its path in the repository.
type Seen = BTreeMap<String, u64>;

/// The repository that a folder is in.
pub struct Repository {
    places: Places,
    record: PathBuf,
}

/// What git says about a file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Tracked,
    New,
    Ignored,
}

/// The files that changed since the last time. While this exists, others that ask wait.
pub struct Changes {
    pub paths: Vec<PathBuf>,
    /// Those of `paths` that git does not track.
    pub new: HashSet<PathBuf>,
    record: File,
    /// The name in the record of each path.
    names: Vec<String>,
    seen: Seen,
    now: Seen,
}

/// Python files that projects keep in their top folder, because a tool or a host looks for them there.
const USUAL_AT_TOP: [&str; 29] = [
    "__init__",
    "__main__",
    "app",
    "asgi",
    "conanfile",
    "config",
    "conftest",
    "distribute_setup",
    "dodo",
    "ez_setup",
    "fabfile",
    "function_app",
    "gunicorn_conf",
    "hatch_build",
    "hubconf",
    "locustfile",
    "main",
    "manage",
    "noxfile",
    "pavement",
    "pdm_build",
    "settings",
    "setup",
    "sitecustomize",
    "streamlit_app",
    "tasks",
    "toxfile",
    "versioneer",
    "wsgi",
];

/// How many new scripts to look for at most, since each takes a search through the repository.
const SCRIPTS: usize = 10;
/// Bytes above which a file that git does not track is taken for data, and not looked through.
const LARGE: u64 = 1_000_000;
/// Bytes of such files to look through at most, where opening each counts too.
const UNTRACKED: u64 = 50_000_000;
const OPENING: u64 = 10_000;

impl Repository {
    /// `None` when `folder` is in none, or in a part that holds no files of the project, such as `.git`.
    pub fn around(folder: &Path, trust: Trust) -> Result<Option<Self>> {
        let Some(record) = Self::record(folder)? else {
            return Ok(None);
        };
        let places = Places::find(folder, trust)?;
        Ok(Some(Self { places, record }))
    }

    /// Notes in the time of the record that the hook ran for the project in `folder`. That only informs, so nothing
    /// is said when it can't be done. Returns where the record is.
    pub fn note_hook(folder: &Path) -> Option<PathBuf> {
        let path = Self::record(folder).ok().flatten()?;
        if let Ok(record) = open(&path) {
            let _ = record.set_modified(SystemTime::now());
        }
        Some(path)
    }

    /// When the hook last ran for the project in `folder`, if it did.
    pub fn last_hook(folder: &Path) -> Result<Option<SystemTime>> {
        let Some(record) = Self::record(folder)? else {
            bail!("it is remembered only in a git repository");
        };
        Ok(record.metadata().and_then(|about| about.modified()).ok())
    }

    /// Where the record is, whether it exists or not.
    fn record(folder: &Path) -> Result<Option<PathBuf>> {
        // Without asking git, since that also fails when something is wrong.
        if !files::in_repository(&folder.canonicalize()?) {
            return Ok(None);
        }
        let asked = ["rev-parse", "--is-inside-work-tree", "--git-path", RECORD];
        // This starts no program, and `Untrusted` would make it fail in `.git`.
        let answer = git::output(git::command(folder, Trust::Trusted).args(asked))
            .context("could not ask git about the repository")?;
        let answer = String::from_utf8_lossy(&answer);
        let Some(record) = answer.strip_prefix("true").map(str::trim_start) else {
            return Ok(None);
        };
        Ok(Some(folder.join(record.trim_end_matches(['\n', '\r']))))
    }

    pub fn is(&self, other: &Self) -> bool {
        self.places.top == other.places.top
    }

    /// The top folder of the repository, as the path that it was found with has it, if that has it.
    pub fn top(&self) -> PathBuf {
        self.places.shown(&self.places.top)
    }

    /// What git says about a file that exists.
    pub fn standing(path: &Path) -> Result<Standing> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(Standing::Tracked);
        };
        // Unlike `git status`, this does not read the file, which could start a filter.
        let listed = git::output(
            git::command(folder, Trust::Untrusted)
                .arg("--literal-pathspecs")
                .args(["ls-files", "-z", "-t", "--cached", "--others"])
                .args(["--exclude-standard", "--"])
                .arg(name),
        )
        .context("could not ask git about the edited file")?;
        // As in `? new.py` or `H tracked.py`.
        Ok(match listed.first() {
            Some(b'?') => Standing::New,
            // Git may also know it with other upper and lower case, and then lists nothing.
            None if ignores(path, &[])? => Standing::Ignored,
            _ => Standing::Tracked,
        })
    }

    /// Whether `.gitignore` lists this folder, also when git tracks something in it.
    pub fn lists_as_ignored(folder: &Path) -> Result<bool> {
        ignores(folder, &["--no-index"])
    }

    /// The top folders of all the worktrees of the repository that `folder` is in, this one too.
    pub fn worktrees(folder: &Path) -> Result<Vec<PathBuf>> {
        let list = git::output(git::command(folder, Trust::Untrusted).args([
            "worktree",
            "list",
            "--porcelain",
        ]))
        .context("could not list the worktrees")?;
        Ok(String::from_utf8_lossy(&list)
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .map(PathBuf::from)
            .collect())
    }

    /// The top folder of the worktree that `folder` is in, and the folder with the history, which all the
    /// worktrees of a repository share.
    pub fn top_and_history(folder: &Path) -> Result<(PathBuf, PathBuf)> {
        let ask = |what| -> Result<PathBuf> {
            let answer =
                git::output(git::command(folder, Trust::Untrusted).args(["rev-parse", what]))
                    .context("could not ask git about the repository")?;
            let answer = String::from_utf8_lossy(&answer);
            Ok(folder
                .join(answer.trim_end_matches(['\n', '\r']))
                .canonicalize()?)
        };
        Ok((ask("--show-toplevel")?, ask("--git-common-dir")?))
    }

    /// The Python files that are new or differ from the last commit, and were not remembered as
    /// they are now.
    pub fn changes(&self) -> Result<Changes> {
        // First, so that of two hooks at once, the second one sees what the first remembered.
        let mut record = self.open()?;
        let seen = read(&mut record)?;
        let status = git::output(git::comparing(&self.places.top, self.places.trust)?.args([
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ]))
        .context("could not list the files that changed")?;
        // As in `?? new.py` or ` M changed.py`.
        let (mut names, mut new) = (Vec::new(), Vec::new());
        for entry in git::names(&status) {
            if let Some(name) = entry.strip_prefix("?? ") {
                new.push(name.to_string());
            } else if let Some(name) = entry.get(3..) {
                names.push(name.to_string());
            }
        }
        names.extend(files::not_installed(&new).map(str::to_string));
        let untracked: HashSet<&String> = new.iter().collect();

        let (mut paths, mut changed, mut now) = (Vec::new(), Vec::new(), Seen::new());
        let mut new = HashSet::new();
        for name in names {
            let path = self.places.top.join(&name);
            let is_file = path.symlink_metadata().is_ok_and(|kind| kind.is_file());
            if !is_file || !files::is_python(&path) {
                continue;
            }
            let content = content(&path);
            if seen.get(&name) != Some(&content) {
                let path = self.places.shown(&path);
                if untracked.contains(&name) {
                    new.insert(path.clone());
                }
                paths.push(path);
                changed.push(name.clone());
            }
            now.insert(name, content);
        }
        Ok(Changes {
            paths,
            new,
            record,
            names: changed,
            seen,
            now,
        })
    }

    /// Which of these files in the top folder look like scripts that were made to try something: they are not in the last
    /// commit, no other file mentions them, and the project has its Python files in folders.
    pub fn unused_scripts(&self, files: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let top = &self.places.top;
        let git = || git::command(top, Trust::Untrusted);
        let listed = git::output(git().args(["ls-tree", "-r", "-z", "--name-only", "HEAD"]))
            .context("could not list the files of the last commit")?;
        let tracked: Vec<String> = git::names(&listed)
            .filter(|name| is_script(Path::new(name)))
            .collect();
        let is_usual = |path: &Path| USUAL_AT_TOP.contains(&&*stem_of(path).to_ascii_lowercase());
        let keeps_scripts = tracked
            .iter()
            .any(|name| !name.contains('/') && !is_usual(Path::new(name)));
        if keeps_scripts || tracked.is_empty() || tracked.iter().all(|name| !name.contains('/')) {
            return Ok(Vec::new());
        }
        let is_new = |path: &&PathBuf| {
            // git could not find a name that is no Unicode.
            path.to_str().is_some()
                && is_script(path)
                && !is_usual(path)
                && !tracked.contains(&name_of(path))
        };
        let new: Vec<_> = files.iter().filter(is_new).collect();
        // That one of them uses another says nothing.
        let own: HashSet<String> = new.iter().map(|path| name_of(path)).collect();
        let mut unused = Vec::new();
        for path in new.into_iter().take(SCRIPTS) {
            // One name at a time, up to its first place. With several, git searches the rest of the file for each of them
            // again after every place that it finds, which takes minutes in a large file.
            let status = git()
                .args(["grep", "--no-recurse-submodules", "-qIwF", "-e"])
                .args([&stem_of(path), "--", "."])
                .args(own.iter().map(|name| format!(":(exclude,literal){name}")))
                .stderr(Stdio::null())
                .status()
                .context("could not run git")?;
            match status.code() {
                Some(0) => {}
                Some(1) => unused.push(path.clone()),
                _ => bail!("git could not look for the names of the new files"),
            }
        }
        if unused.is_empty() {
            return Ok(unused);
        }

        // Read here, since git would search data of any size.
        let listed = git::output(git().args(["ls-files", "-z", "--others", "--exclude-standard"]))
            .context("could not list the new files")?;
        let mut budget = UNTRACKED;
        for name in git::names(&listed).filter(|name| !own.contains(name)) {
            let path = top.join(name);
            let Ok(about) = path.symlink_metadata() else {
                continue;
            };
            if !about.is_file() || about.len() > LARGE {
                continue;
            }
            let Some(left) = budget.checked_sub(about.len() + OPENING) else {
                return Ok(Vec::new());
            };
            budget = left;
            let text = std::fs::read(&path).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            unused.retain(|path| !mentions(&text, &stem_of(path)));
        }
        Ok(unused)
    }

    /// Remembers one file, which had this [`content`].
    pub fn remember(&self, path: &Path, content: u64) -> Result<()> {
        let path = path.canonicalize()?;
        let Ok(name) = path.strip_prefix(self.places.top.canonicalize()?) else {
            return Ok(());
        };
        let mut record = self.open()?;
        let mut seen = read(&mut record)?;
        let name = files::display_path(Path::new(""), name);
        if seen.insert(name, content) == Some(content) {
            return Ok(());
        }
        write(&mut record, &seen)
    }

    fn open(&self) -> Result<File> {
        let open = || {
            let record = open(&self.record)?;
            record.lock()?;
            Ok::<_, std::io::Error>(record)
        };
        open().with_context(|| {
            format!(
                "could not open {}, which says what was checked before",
                self.record.display()
            )
        })
    }
}

impl Changes {
    /// Remembers all but `unchecked`, so that the next time says only what changed after this.
    pub fn remember(mut self, unchecked: &[PathBuf]) -> Result<()> {
        let unchecked: HashSet<&PathBuf> = unchecked.iter().collect();
        for (path, name) in self.paths.iter().zip(&self.names) {
            if unchecked.contains(path) {
                self.now.remove(name);
            }
        }
        if self.now == self.seen {
            return Ok(());
        }
        write(&mut self.record, &self.now)
    }
}

fn is_script(path: &Path) -> bool {
    path.extension().is_some_and(|kind| kind == "py")
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn stem_of(path: &Path) -> String {
    let name = path.file_stem().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Whether a text has this word, wherever: there are too many ways to use a module to tell them from plain words.
fn mentions(text: &str, word: &str) -> bool {
    let is_part = |letter: char| letter.is_alphanumeric() || letter == '_';
    text.match_indices(word).any(|(start, _)| {
        !text[..start].ends_with(is_part) && !text[start + word.len()..].starts_with(is_part)
    })
}

/// Whether git ignores this file or folder.
fn ignores(path: &Path, options: &[&str]) -> Result<bool> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(false);
    };
    let status = git::command(folder, Trust::Untrusted)
        .args(["check-ignore", "-q"])
        .args(options)
        .arg("--")
        // So that no name looks like a pattern with options, as `:(top)` does.
        .arg(Path::new(".").join(name))
        .stderr(Stdio::null())
        .status()
        .context("could not run git")?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("git could not say whether it ignores {}", path.display()),
    }
}

/// A number that stands for what is in a file. One that can't be read has one too, since not being able
/// to is worth telling once.
pub fn content(path: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    std::fs::read(path).ok().hash(&mut hasher);
    hasher.finish()
}

/// Makes an empty one if there is none.
fn open(record: &Path) -> std::io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(record)
}

fn read(record: &mut File) -> Result<Seen> {
    let mut text = Vec::new();
    record.read_to_end(&mut text)?;
    // A damaged one costs no more than hearing about the same files again.
    Ok(serde_json::from_slice(&text).unwrap_or_default())
}

fn write(record: &mut File, seen: &Seen) -> Result<()> {
    record.rewind()?;
    record.set_len(0)?;
    record
        .write_all(&serde_json::to_vec(seen)?)
        .context("could not remember what was checked")
}
