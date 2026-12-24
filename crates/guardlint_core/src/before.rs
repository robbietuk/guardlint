//! The project as it was at an earlier commit.
//!
//! Nothing is checked out. The old version is the files on disk, apart from those that changed
//! since, so it is read with the same environment and the same files that git ignores.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};

use crate::files;
use crate::git;

/// Where a change began.
#[derive(Debug, Clone)]
pub struct Commit {
    /// As the user wrote it.
    pub name: String,
    id: String,
    /// The top folder of the repository.
    top: PathBuf,
}

impl Commit {
    /// The last commit that `name` and the current one have in common, for the repository that
    /// `root` is in. What was done on the main branch since then is not part of the change.
    pub fn find(root: &Path, name: &str) -> Result<Self> {
        let inside = git::output(git::command(root).args(["rev-parse", "--show-prefix"]))
            .context("--since needs the project to be in a git repository")?;
        let inside = String::from_utf8_lossy(&inside);
        let depth = inside.split('/').filter(|part| !part.trim().is_empty());
        let top = root
            .ancestors()
            .nth(depth.count())
            .context("could not find the top folder of the repository")?;

        let wanted = format!("{name}^{{commit}}");
        let asked = git::output(git::command(root).args(["rev-parse", "--verify", &wanted]));
        // git takes a name that starts with a dash for an option.
        let Some(asked) = asked.ok().filter(|_| !name.starts_with('-')) else {
            bail!(
                "--since: there is no commit `{name}` here. If it is on a server, fetch it first. In \
                 GitHub Actions, give actions/checkout `fetch-depth: 0`."
            );
        };
        let asked = String::from_utf8_lossy(&asked).trim().to_string();
        let common = git::command(root)
            .args(["merge-base", &asked, "HEAD"])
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
            top: top.to_path_buf(),
        })
    }
}

/// A file that has changed since.
#[derive(Debug)]
pub(crate) enum Old {
    Text(Vec<u8>),
    /// It was not there yet.
    Absent,
}

/// How the files at a commit differ from those on disk now.
#[derive(Debug, Default)]
pub(crate) struct Before {
    changed: HashMap<PathBuf, Old>,
    /// What was in each folder that holds a changed file, and whether that is a folder.
    folders: HashMap<PathBuf, BTreeMap<String, bool>>,
    /// The old path of each file that was renamed.
    renamed: HashMap<PathBuf, PathBuf>,
    /// Every file that was there.
    existed: BTreeSet<PathBuf>,
}

impl Before {
    pub(crate) fn read(commit: &Commit) -> Result<Self> {
        let top = &commit.top;
        let listed = git::output(git::command(top).args([
            "ls-tree",
            "-r",
            "-z",
            "--name-only",
            "--full-tree",
            &commit.id,
        ]))
        .context("could not list the files at the older commit")?;
        let mut before = Self {
            existed: git::names(&listed).map(|name| top.join(name)).collect(),
            ..Self::default()
        };

        let changes = git::output(git::command(top).args([
            "diff",
            "--raw",
            "-z",
            "--no-abbrev",
            "--find-renames",
            "--no-relative",
            "--no-ext-diff",
            "--ignore-submodules=all",
            &commit.id,
            "--",
        ]))
        .context("could not compare with the older commit")?;
        let mut old = Vec::new();
        let mut fields = git::names(&changes);
        while let Some(change) = fields.next() {
            // As in `:100644 100644 <old id> <new id> R086`, then the path, or two for a rename.
            let parts: Vec<&str> = change.trim_start_matches(':').split(' ').collect();
            let [mode, _, id, _, status] = parts[..] else {
                bail!("could not understand what git says about a change: {change}");
            };
            let mut path = || fields.next().map(|name| top.join(name));
            let from = path().context("git names no file for a change")?;
            if status.starts_with('R') {
                let to = path().context("git gives no new name for a renamed file")?;
                before.changed.entry(to.clone()).or_insert(Old::Absent);
                before.renamed.insert(to, from.clone());
            }
            // The rest is no file, such as a link.
            if mode.starts_with("100") {
                if may_matter(&from) {
                    old.push((from, id.to_string()));
                }
            } else if status != "U" {
                before.changed.entry(from).or_insert(Old::Absent);
            }
        }
        for (path, text) in contents(top, old)? {
            before.changed.insert(path, Old::Text(text));
        }

        // Without these, a module would be there or not depending on `git add`.
        let new = git::output(git::command(top).args([
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--",
            "*.py",
            "*.pyi",
        ]))
        .context("could not list the files that git does not track")?;
        for name in git::names(&new) {
            before.changed.entry(top.join(name)).or_insert(Old::Absent);
        }
        before.list_folders(top);
        Ok(before)
    }

    fn list_folders(&mut self, top: &Path) {
        for (path, old) in &self.changed {
            if matches!(old, Old::Absent) {
                continue;
            }
            let mut is_folder = false;
            for (inner, outer) in path.ancestors().zip(path.ancestors().skip(1)) {
                if let Some(name) = inner.file_name() {
                    let name = name.to_string_lossy().into_owned();
                    let folder = self.folders.entry(outer.to_path_buf()).or_default();
                    folder.insert(name, is_folder);
                }
                if outer == top {
                    break;
                }
                is_folder = true;
            }
        }
    }

    /// What a file was, if it changed.
    pub(crate) fn file(&self, path: &Path) -> Option<&Old> {
        self.changed.get(path)
    }

    /// The files and folders in `folder` that hold or lead to a changed file, and whether each is a folder.
    pub(crate) fn inside(&self, folder: &Path) -> Option<&BTreeMap<String, bool>> {
        self.folders.get(folder)
    }

    /// Where a file was. `None` when it is new.
    pub(crate) fn old_path<'a>(&'a self, path: &'a Path) -> Option<&'a Path> {
        let old = self.renamed.get(path).map_or(path, PathBuf::as_path);
        self.existed.contains(old).then_some(old)
    }
}

/// Whether reading Python code can depend on this file. That leaves out images and the like, which can be
/// large.
fn may_matter(path: &Path) -> bool {
    path.extension().is_none_or(|kind| {
        ["py", "pyi", "pyw", "ipynb", "typed"]
            .iter()
            .any(|known| kind == *known)
    })
}

/// Reads what git has stored for each path, given with its id.
fn contents(top: &Path, wanted: Vec<(PathBuf, String)>) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let mut git = git::command(top)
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

/// Whether a file that is checked at `new` would have been checked at `old` with the same settings.
pub(crate) fn was_checked(
    root: &Path,
    old: &Path,
    new: &Path,
    include: &[PathBuf],
    exclude: &files::PathMatcher,
) -> bool {
    if old == new {
        return true;
    }
    let is_included = |path: &Path| {
        include.is_empty()
            || include
                .iter()
                .any(|folder| path.starts_with(files::absolute(root, folder)))
    };
    let is_hidden = |path: &Path| {
        files::display_path(root, path)
            .split('/')
            .any(|part| part.starts_with('.'))
    };
    !exclude.matches(&files::display_path(root, old))
        && (is_included(old) || !is_included(new))
        && (!is_hidden(old) || is_hidden(new))
}
