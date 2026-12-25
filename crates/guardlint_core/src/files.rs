use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// A set of glob patterns, relative to the project root. A folder also matches what is inside it.
/// `*` stays within one folder, as in a shell, and `**` does not.
#[derive(Debug, Clone, Default)]
pub struct PathMatcher {
    /// Two for each pattern: itself, and what is inside it.
    globs: GlobSet,
    /// Each pattern, and whether it matched anything yet. Copies share this.
    patterns: Arc<[(String, AtomicBool)]>,
}

impl PathMatcher {
    pub fn new(patterns: &[String]) -> Result<Self> {
        let mut set = GlobSetBuilder::new();
        let mut seen = Vec::new();
        for pattern in patterns {
            let given = pattern;
            let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
            let never_matches = |part: &str| ["", ".", ".."].contains(&part);
            if pattern.split('/').any(never_matches) || Path::new(pattern).is_absolute() {
                bail!(
                    "the path pattern `{given}` can never match. Write it relative to the \
                     configuration, without `.` or `..`, such as `src/app`."
                );
            }
            for glob in [pattern.to_string(), format!("{pattern}/**")] {
                let glob = GlobBuilder::new(&glob)
                    .literal_separator(true)
                    .build()
                    .with_context(|| format!("bad path pattern `{pattern}`"))?;
                set.add(glob);
            }
            seen.push((pattern.to_string(), AtomicBool::new(false)));
        }
        Ok(Self {
            globs: set.build()?,
            patterns: seen.into(),
        })
    }

    pub fn matches(&self, path: &str) -> bool {
        let found = self.globs.matches(path);
        for index in &found {
            self.patterns[index / 2].1.store(true, Ordering::Relaxed);
        }
        !found.is_empty()
    }

    /// The patterns that matched nothing so far.
    pub(crate) fn unmatched(&self) -> impl Iterator<Item = &str> {
        self.patterns
            .iter()
            .filter(|(_, used)| !used.load(Ordering::Relaxed))
            .map(|(pattern, _)| pattern.as_str())
    }

    /// The patterns that matched nothing so far, without those that name something that exists.
    pub(crate) fn unused(&self, root: &Path) -> impl Iterator<Item = &str> {
        self.unmatched()
            .filter(move |pattern| !root.join(pattern).exists())
    }
}

/// The path as it is shown and matched: relative to the root, with forward slashes.
pub(crate) fn display_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.to_string_lossy().replace('\\', "/")
}

/// The Python files to check.
#[derive(Default)]
pub(crate) struct Found {
    pub files: Vec<PathBuf>,
    /// Things the user should know.
    pub notes: Vec<String>,
}

/// Finds Python files under `paths`, honouring `.gitignore`.
///
/// `include` is the setting. A file that is named must be in it, so that pre-commit, which names
/// files, and a run on the project agree. A folder is a choice to look there.
pub(crate) fn find(
    root: &Path,
    paths: &[PathBuf],
    include: &[PathBuf],
    exclude: &PathMatcher,
) -> Result<Found> {
    let include: Vec<PathBuf> = include.iter().map(|path| absolute(root, path)).collect();
    let mut found = Found::default();
    let mut outside = 0;
    let mut empty = Vec::new();
    for path in paths {
        let path = absolute(root, path);
        if !path.exists() {
            bail!("no such file or folder: {}", path.display());
        }
        if !path.is_file() && !path.is_dir() {
            bail!(
                "{} is neither a file nor a folder. Write what it holds to a file first.",
                path.display()
            );
        }
        if path.is_file() {
            // Named explicitly, for example by pre-commit. Exclusions still apply.
            if exclude.matches(&display_path(root, &path)) {
                continue;
            }
            if include.is_empty() || include.iter().any(|included| path.starts_with(included)) {
                found.files.push(path);
            } else {
                outside += 1;
            }
            continue;
        }
        let before = found.files.len();
        let filter_root = root.to_path_buf();
        let filter_exclude = exclude.clone();
        let walk = walk(&path)
            .filter_entry(move |entry| {
                !filter_exclude.matches(&display_path(&filter_root, entry.path()))
            })
            .build();
        for entry in walk {
            let entry = entry?;
            if entry.file_type().is_some_and(|kind| kind.is_file()) && is_python(entry.path()) {
                found.files.push(entry.into_path());
            }
        }
        if in_repository(&path) {
            match tracked_but_ignored(&path) {
                Ok(tracked) => found.files.extend(tracked.into_iter().filter(|file| {
                    file.symlink_metadata().is_ok_and(|kind| kind.is_file())
                        && is_python(file)
                        && !exclude.matches(&display_path(root, file))
                })),
                Err(error) => found.notes.push(format!(
                    "files that git tracks although .gitignore lists them are not checked, because \
                     git could not list them: {error:#}"
                )),
            }
        }
        if found.files.len() == before && !empty.contains(&path) {
            empty.push(path);
        }
    }
    if paths.len() > 1 {
        found.notes.extend(empty.iter().map(|folder| {
            format!(
                "there are no Python files to check in `{}`",
                display_path(root, folder)
            )
        }));
    }
    if outside > 0 {
        let files = if outside == 1 {
            "1 file was".to_string()
        } else {
            format!("{outside} files were")
        };
        found.notes.push(format!(
            "{files} named but not checked, because `include` in the configuration leaves it out"
        ));
    }
    found.files.sort();
    found.files.dedup();
    Ok(found)
}

/// Whether a file holds Python, by its name, or by its first line when the name has no extension.
pub fn is_python(path: &Path) -> bool {
    match path.extension() {
        Some(extension) => ["py", "pyi", "pyw"].iter().any(|known| extension == *known),
        None => runs_python(path).unwrap_or(false),
    }
}

/// Whether a script starts with a line such as `#!/usr/bin/env python3`.
fn runs_python(path: &Path) -> std::io::Result<bool> {
    let mut start = Vec::new();
    File::open(path)?.take(200).read_to_end(&mut start)?;
    let line = start.split(|&byte| byte == b'\n').next().unwrap_or(&[]);
    Ok(line.starts_with(b"#!")
        && String::from_utf8_lossy(line)
            .split_whitespace()
            .filter_map(|word| word.trim_start_matches("#!").rsplit('/').next())
            // `uv run --script` runs Python too.
            .any(|name| name.starts_with("python") || name.starts_with("pypy") || name == "uv"))
}

/// Files that are in the repository although `.gitignore` lists them. Git checks them in, and
/// pre-commit names them, so they are part of the project.
fn tracked_but_ignored(folder: &Path) -> Result<Vec<PathBuf>> {
    let output = Command::new("git")
        // These could start a program that the repository's own git settings name.
        .args(["-c", "core.fsmonitor=false", "ls-files", "-z"])
        .args(["--cached", "--ignored", "--exclude-standard"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .current_dir(folder)
        // Set inside a git hook, and relative to another folder.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_PREFIX")
        .stdin(Stdio::null())
        .output()
        .context("could not run git")?;
    if !output.status.success() {
        let problem = String::from_utf8_lossy(&output.stderr);
        bail!("{}", problem.lines().next().unwrap_or("it gave no reason"));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        // Hidden files are skipped, tracked or not.
        .filter(|name| !name.is_empty() && !name.split('/').any(|part| part.starts_with('.')))
        .map(|name| folder.join(name))
        .collect())
}

fn in_repository(path: &Path) -> bool {
    path.ancestors().any(|folder| folder.join(".git").exists())
}

fn walk(path: &Path) -> ignore::WalkBuilder {
    // Inside a repository, only its own ignore files count, as for git. A worktree or a clone
    // often sits in a folder that the repository around it ignores.
    let mut walk = ignore::WalkBuilder::new(path);
    walk.require_git(in_repository(path)).ignore(false);
    walk
}

/// The folder in the project that holds each of these packages or modules, relative to the root. A
/// package goes before a single file, and then the nearest to the root. Looks for all of them at
/// once, because a large project takes a while to go through.
pub(crate) fn folders_of_packages<'a>(
    root: &Path,
    packages: &BTreeSet<&'a str>,
) -> BTreeMap<&'a str, String> {
    let mut found: BTreeMap<&str, (bool, usize, String)> = BTreeMap::new();
    if packages.is_empty() {
        return BTreeMap::new();
    }
    for entry in walk(root).build().flatten() {
        let Some(name) = entry.file_name().to_str() else {
            continue;
        };
        let module = name.strip_suffix(".py");
        let Some(package) = packages.get(module.unwrap_or(name)) else {
            continue;
        };
        if module.is_none() && !entry.path().join("__init__.py").is_file() {
            continue;
        }
        let Some(folder) = entry.path().parent() else {
            continue;
        };
        let place = (module.is_some(), entry.depth(), display_path(root, folder));
        match found.get(package) {
            Some(nearest) if *nearest <= place => {}
            _ => {
                found.insert(package, place);
            }
        }
    }
    found
        .into_iter()
        .map(|(package, (_, _, folder))| {
            let folder = if folder.is_empty() {
                ".".to_string()
            } else {
                folder
            };
            (package, folder)
        })
        .collect()
}

/// Everything in the project, with each ignored folder itself but not what is in it.
pub(crate) fn with_skipped(root: &Path) -> Vec<String> {
    walk(root)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_dir()))
        .filter_map(|folder| std::fs::read_dir(folder.path()).ok())
        .flatten()
        .flatten()
        .map(|entry| display_path(root, &entry.path()))
        .collect()
}

pub(crate) fn absolute(root: &Path, path: &Path) -> PathBuf {
    // Rebuilt from components so that `./src`, `lib/../src` and `src` are the same path.
    let mut joined = PathBuf::new();
    for part in root.join(path).components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                joined.pop();
            }
            other => joined.push(other),
        }
    }
    joined
}
