use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// A set of glob patterns, relative to the project root. A folder also matches what is inside it.
/// `*` stays within one folder, as in a shell, and `**` does not.
#[derive(Debug, Clone, Default)]
pub struct PathMatcher(GlobSet);

impl PathMatcher {
    pub fn new(patterns: &[String]) -> Result<Self> {
        let mut set = GlobSetBuilder::new();
        for pattern in patterns {
            let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
            for glob in [pattern.to_string(), format!("{pattern}/**")] {
                let glob = GlobBuilder::new(&glob)
                    .literal_separator(true)
                    .build()
                    .with_context(|| format!("bad path pattern `{pattern}`"))?;
                set.add(glob);
            }
        }
        Ok(Self(set.build()?))
    }

    pub fn matches(&self, path: &str) -> bool {
        self.0.is_match(path)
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
        // Inside a repository, only its own ignore files count, as for git. A worktree or a clone
        // often sits in a folder that the repository around it ignores.
        let in_repository = path.ancestors().any(|folder| folder.join(".git").exists());
        let filter_root = root.to_path_buf();
        let filter_exclude = exclude.clone();
        let walk = ignore::WalkBuilder::new(&path)
            .require_git(in_repository)
            .ignore(false)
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
