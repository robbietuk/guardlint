use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use globset::{Glob, GlobSet, GlobSetBuilder};

/// A set of glob patterns, relative to the project root. A folder also matches what is inside it.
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
            let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
            for glob in [pattern.to_string(), format!("{pattern}/**")] {
                set.add(Glob::new(&glob).with_context(|| format!("bad path pattern `{pattern}`"))?);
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

    /// The patterns that matched nothing so far, without those that name something that exists.
    pub(crate) fn unused(&self, root: &Path) -> impl Iterator<Item = &str> {
        self.patterns
            .iter()
            .filter(move |(pattern, used)| {
                !used.load(Ordering::Relaxed) && !root.join(pattern).exists()
            })
            .map(|(pattern, _)| pattern.as_str())
    }
}

/// The path as it is shown and matched: relative to the root, with forward slashes.
pub(crate) fn display_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.to_string_lossy().replace('\\', "/")
}

/// Finds Python files under `paths`, honouring `.gitignore`.
pub(crate) fn find(root: &Path, paths: &[PathBuf], exclude: &PathMatcher) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for path in paths {
        let path = absolute(root, path);
        if !path.exists() {
            bail!("no such file or folder: {}", path.display());
        }
        if path.is_file() {
            // Named explicitly, for example by pre-commit. Exclusions still apply.
            if !exclude.matches(&display_path(root, &path)) {
                found.push(path);
            }
            continue;
        }
        let filter_root = root.to_path_buf();
        let filter_exclude = exclude.clone();
        let walk = walk(&path)
            .filter_entry(move |entry| {
                !filter_exclude.matches(&display_path(&filter_root, entry.path()))
            })
            .build();
        for entry in walk {
            let entry = entry?;
            let is_python = entry
                .path()
                .extension()
                .is_some_and(|ext| ext == "py" || ext == "pyi");
            if is_python && entry.file_type().is_some_and(|kind| kind.is_file()) {
                found.push(entry.into_path());
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

fn walk(path: &Path) -> ignore::WalkBuilder {
    // Inside a repository, only its own ignore files count, as for git. A worktree or a clone
    // often sits in a folder that the repository around it ignores.
    let in_repository = path.ancestors().any(|folder| folder.join(".git").exists());
    let mut walk = ignore::WalkBuilder::new(path);
    walk.require_git(in_repository).ignore(false);
    walk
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
