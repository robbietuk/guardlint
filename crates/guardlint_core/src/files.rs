use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use crate::git;

/// A set of glob patterns, relative to the project root. A folder also matches what is inside it.
/// `*` stays within one folder, as in a shell, and `**` does not. Braces and brackets have their
/// meaning in a pattern, and also stand for themselves, as in the folder of a cookiecutter template.
#[derive(Debug, Clone, Default)]
pub struct PathMatcher {
    /// Each pattern and what is inside it, also with its braces and brackets as plain text.
    globs: GlobSet,
    /// For each of `globs`, the index of its pattern.
    pattern_of: Arc<[usize]>,
    /// Each pattern, and whether it matched anything yet. Copies share this.
    patterns: Arc<[(String, AtomicBool)]>,
}

impl PathMatcher {
    pub fn new(patterns: &[String]) -> Result<Self> {
        let mut set = GlobSetBuilder::new();
        let mut pattern_of = Vec::new();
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
            let mut globs = vec![pattern.to_string(), format!("{pattern}/**")];
            let plain = with_plain_brackets(pattern);
            if plain != pattern {
                globs.extend([format!("{plain}/**"), plain]);
            }
            for glob in globs {
                let glob = GlobBuilder::new(&glob)
                    .literal_separator(true)
                    .build()
                    .with_context(|| {
                        format!(
                            "bad path pattern `{pattern}`. For a brace or bracket in a name, \
                             write `[{{]`, `[}}]`, `[[]` or `[]]`"
                        )
                    })?;
                set.add(glob);
                pattern_of.push(seen.len());
            }
            seen.push((pattern.to_string(), AtomicBool::new(false)));
        }
        Ok(Self {
            globs: set.build()?,
            pattern_of: pattern_of.into(),
            patterns: seen.into(),
        })
    }

    pub fn matches(&self, path: &str) -> bool {
        let found = self.globs.matches(path);
        for &index in &found {
            self.patterns[self.pattern_of[index]]
                .1
                .store(true, Ordering::Relaxed);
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

/// The pattern with its braces and brackets as plain text. `*` and `?` keep their meaning, and so
/// does a backslash, which already makes the next character plain, except on Windows.
fn with_plain_brackets(pattern: &str) -> String {
    let mut plain = String::with_capacity(pattern.len());
    let mut letters = pattern.chars();
    while let Some(letter) = letters.next() {
        if letter == '\\' && !std::path::is_separator('\\') {
            plain.push(letter);
            plain.extend(letters.next());
        } else if ['{', '}', '[', ']'].contains(&letter) {
            plain.extend(['[', letter, ']']);
        } else {
            plain.push(letter);
        }
    }
    plain
}

/// The path as it is shown and matched: relative to the root, with forward slashes.
pub(crate) fn display_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    // Elsewhere, a backslash can be a part of a name.
    relative
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

/// The Python files to check.
#[derive(Default)]
pub(crate) struct Found {
    pub files: Vec<PathBuf>,
    /// Things the user should know.
    pub notes: Vec<String>,
}

/// Finds Python files under `paths`, honouring `.gitignore`. Hidden files count once git tracks them.
///
/// `include` is the setting. A file that is named must be in it, so that pre-commit, which names
/// files, and a run on the project agree. A folder is a choice to look there.
pub(crate) fn find(
    root: &Path,
    paths: &[PathBuf],
    include: &[PathBuf],
    exclude: &PathMatcher,
) -> Result<Found> {
    let include: Vec<PathBuf> = include.iter().map(|path| as_in(root, path)).collect();
    let mut found = Found::default();
    let mut outside = Vec::new();
    let mut unknown = Vec::new();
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
        // The messages above have it as the user wrote it.
        let path = as_in(root, &path);
        if path.is_file() {
            // Named explicitly, for example by pre-commit. Exclusions still apply.
            if exclude.matches(&display_path(root, &path)) {
                continue;
            }
            if !include.is_empty() && !include.iter().any(|included| path.starts_with(included)) {
                outside.push(path);
            } else if let Some(language) = other_language(&path) {
                found.notes.push(format!(
                    "{} was not checked, because it is a notebook for {language}",
                    display_path(root, &path)
                ));
            } else {
                found.files.push(path);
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
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            match holds_python(entry.path()) {
                Ok(true) => found.files.push(entry.into_path()),
                Ok(false) => {}
                Err(_) => unknown.push(entry.into_path()),
            }
        }
        if in_repository(&path) {
            match tracked_but_skipped(&path) {
                Ok(tracked) => {
                    for file in tracked {
                        let list = match file.symlink_metadata() {
                            Ok(kind) if kind.is_file() => match holds_python(&file) {
                                Ok(true) => &mut found.files,
                                Ok(false) => continue,
                                Err(_) => &mut unknown,
                            },
                            // What can't be read in a name was replaced, so no file is found by it.
                            Err(_)
                                if file.to_string_lossy().contains('\u{fffd}')
                                    && (has_python_name(&file) || goes_by_first_line(&file)) =>
                            {
                                &mut unknown
                            }
                            _ => continue,
                        };
                        if !exclude.matches(&display_path(root, &file)) {
                            list.push(file);
                        }
                    }
                }
                Err(error) => found.notes.push(format!(
                    "files that git tracks although they are hidden or .gitignore lists them are not \
                     checked, because git could not list them: {error:#}"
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
    found.files.sort();
    found.files.dedup();
    // A folder that was named too may hold it.
    outside.retain(|path| found.files.binary_search(path).is_err());
    if !outside.is_empty() {
        let files = if outside.len() == 1 {
            "1 file was".to_string()
        } else {
            format!("{} files were", outside.len())
        };
        found.notes.push(format!(
            "{files} named but not checked, because `include` in the configuration leaves it out"
        ));
    }
    unknown.sort();
    unknown.dedup();
    found.notes.extend(unknown.iter().map(|path| {
        format!(
            "`{}` or its name could not be read, so it was not checked, whether it is Python or not",
            display_path(root, path)
        )
    }));
    Ok(found)
}

/// Whether a file holds Python, by its name or its first line.
pub fn is_python(path: &Path) -> bool {
    holds_python(path).unwrap_or(false)
}

/// The same, or an error when the first line matters and can't be read.
fn holds_python(path: &Path) -> std::io::Result<bool> {
    if goes_by_first_line(path) {
        return first_bytes(path).map(|start| runs_python(&start));
    }
    Ok(has_python_name(path))
}

/// `.wsgi` and `.tac` are files of web servers and of Twisted.
fn has_python_name(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["py", "pyi", "pyw", "wsgi", "tac"]
            .iter()
            .any(|known| extension == *known)
    })
}

/// Whether the name does not tell the language: one without an extension, and `.cgi`.
pub(crate) fn goes_by_first_line(path: &Path) -> bool {
    path.extension().is_none_or(|extension| extension == "cgi")
}

/// The language that a notebook says it is for, when that is not Python, ready to be shown. One that says nothing is taken for
/// Python, and so is one that can't be read, because that is worth telling.
fn other_language(path: &Path) -> Option<String> {
    if path
        .extension()
        .is_none_or(|extension| extension != "ipynb")
    {
        return None;
    }
    let text = std::fs::read(path).ok()?;
    let notebook: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let named = ["/language_info/name", "/kernelspec/language"]
        .into_iter()
        .filter_map(|place| notebook.pointer(&format!("/metadata{place}"))?.as_str())
        .filter(|name| !name.is_empty());
    let mut language = None;
    for name in named {
        // Also `ipython` and `pyspark`. Sage changes Python a little.
        let lower = name.to_lowercase();
        if ["python", "pyspark", "sage"]
            .iter()
            .any(|known| lower.contains(known))
        {
            return None;
        }
        language = language.or_else(|| Some(name.escape_debug().to_string()));
    }
    language
}

fn first_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut start = Vec::new();
    File::open(path)?.take(200).read_to_end(&mut start)?;
    Ok(start)
}

/// Whether a script starts with a line such as `#!/usr/bin/env python3`.
pub(crate) fn runs_python(text: &[u8]) -> bool {
    let start = &text[..text.len().min(200)];
    let line = start.split(|&byte| byte == b'\n').next().unwrap_or(&[]);
    line.starts_with(b"#!")
        && String::from_utf8_lossy(line)
            .split_whitespace()
            // `env -Spython3` gives the program and what follows it in one.
            .map(|word| word.trim_start_matches("#!").trim_start_matches("-S"))
            .filter_map(|word| word.trim_matches(['"', '\'']).rsplit('/').next())
            // What a shell is given is a script of its own, whatever its name.
            .take_while(|name| !["sh", "bash", "dash", "ksh", "zsh"].contains(name))
            .any(|name| {
                let is_python = ["python", "pypy", "platform-python"];
                // `uv run --script` runs Python too.
                name == "uv" || is_python.iter().any(|start| name.starts_with(start))
            })
}

/// Files that are in the repository although they are hidden or `.gitignore` lists them. Git checks
/// them in, and pre-commit names them, so they are part of the project.
fn tracked_but_skipped(folder: &Path) -> Result<Vec<PathBuf>> {
    let ignored: &[&str] = &["--ignored", "--exclude-standard"];
    let hidden = &["--", ":(glob)**/.*", ":(glob)**/.*/**"];
    let mut found = Vec::new();
    for which in [ignored, hidden] {
        let output = git::output(
            // This compares nothing, so the only programs to keep out are those that fetch.
            git::command(folder, git::Trust::Trusted)
                .args(["ls-files", "-z", "--cached"])
                .args(which)
                .env("GIT_NO_LAZY_FETCH", "1")
                .env("GIT_ALLOW_PROTOCOL", "none"),
        )?;
        found.extend(git::names(&output).map(|name| folder.join(name)));
    }
    Ok(found)
}

pub(crate) fn in_repository(path: &Path) -> bool {
    path.ancestors().any(|folder| folder.join(".git").exists())
}

/// Files that git does not track, without those of an environment that `.gitignore` does not list.
pub(crate) fn not_installed(untracked: &[String]) -> impl Iterator<Item = &str> {
    let environments: Vec<&str> = untracked
        .iter()
        .filter_map(|name| name.strip_suffix("pyvenv.cfg"))
        .filter(|folder| folder.ends_with('/'))
        .collect();
    untracked.iter().map(String::as_str).filter(move |name| {
        let is_package = |part| ["site-packages", "dist-packages"].contains(&part);
        !name.split('/').any(is_package)
            && !environments.iter().any(|folder| name.starts_with(folder))
    })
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

/// Everything in the project, without what is in ignored folders, and those folders.
pub(crate) fn with_skipped(root: &Path) -> (Vec<String>, Vec<String>) {
    let walked: BTreeSet<PathBuf> = walk(root)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_dir()))
        .map(ignore::DirEntry::into_path)
        .collect();
    let entries = walked
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok());
    let (mut found, mut skipped) = (Vec::new(), Vec::new());
    for entry in entries.flatten().flatten() {
        let path = display_path(root, &entry.path());
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) && !walked.contains(&entry.path()) {
            skipped.push(path.clone());
        }
        found.push(path);
    }
    (found, skipped)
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

/// The absolute path of what the user named, written the way `root` is written if it is in there. The paths of files
/// are compared with the root as text, so all that come from outside have to go through this.
pub(crate) fn as_in(root: &Path, path: &Path) -> PathBuf {
    through_link(root, path).unwrap_or_else(|| absolute(root, path))
}

/// Where an absolute path is below `root`, if only a link around the project hides that it is there. Links
/// inside the project stay as they are.
pub(crate) fn through_link(root: &Path, path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let path = absolute(root, path);
    if path.starts_with(root) {
        return None;
    }
    let real = root.canonicalize().ok()?;
    let is_root = |folder: &&Path| folder.canonicalize().is_ok_and(|folder| folder == real);
    // The outermost, since a link inside the project can lead back to its root.
    let other = path.ancestors().filter(is_root).last()?;
    // Also without the `/` that joining nothing would add.
    Some(absolute(root, path.strip_prefix(other).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_of_a_script_says_whether_it_is_python() {
        for (line, expected) in [
            ("/usr/bin/python3.12", true),
            ("/usr/bin/env python3 -u", true),
            ("/usr/bin/env -Spython3 -u", true),
            ("/usr/bin/env -S 'python3' -u", true),
            ("/usr/bin/env \"python3\"", true),
            ("/usr/bin/env -S PYTHONPATH=x nice pypy3", true),
            ("/usr/bin/env -S uv run --script", true),
            ("/usr/libexec/platform-python", true),
            ("/usr/bin/env -S bash python-setup", false),
            ("/bin/sh /opt/python", false),
            ("/usr/bin/perl", false),
        ] {
            let text = format!("#!{line}\nx = 1\n");
            assert_eq!(runs_python(text.as_bytes()), expected, "{line}");
        }
    }

    #[test]
    fn reading_brackets_as_plain_text_refuses_no_valid_pattern() {
        let parts = [
            "\\", "\\[", "\\]", "\\{", "\\}", "[", "]", "{", "}", "y-a", "!", ",", "*",
        ];
        let mut patterns = vec![String::new()];
        for _ in 0..4 {
            patterns = patterns
                .iter()
                .flat_map(|start| parts.map(|part| format!("{start}{part}")))
                .collect();
            for pattern in &patterns {
                let glob = |text: &str| GlobBuilder::new(text).literal_separator(true).build();
                if glob(pattern).is_ok() {
                    let plain = with_plain_brackets(pattern);
                    assert!(glob(&plain).is_ok(), "{pattern} became {plain}");
                }
            }
        }
    }
}
