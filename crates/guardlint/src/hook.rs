//! `guardlint hook`, which tells a coding agent about the files that it has just changed.
//!
//! The codes and streams are those of <https://code.claude.com/docs/en/hooks>: with exit code 2, the
//! agent sees what is on standard error. With any other code, only the person does. With 0, the agent sees
//! `additionalContext` in JSON on standard output, and the `reason` of a `decision`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Error, Result};
use guardlint_core::{
    Commit, Compared, Config, Discovered, Engine, Repository, Standing, Trust, content, is_python,
    uses_settings_in,
};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use crate::output::{AGENT_SEES, ForAgent, Format, for_agent, some_of, visible_lines};
use crate::told::{Told, whole_path};
use crate::{Shared, because_of_option, compare};

/// The agent should look at this.
const TELL_AGENT: u8 = 2;
/// guardlint could not run. That is for the person to fix, so the agent carries on.
pub(crate) const TELL_PERSON: u8 = 1;

/// What an agent hears that wants to stop, before the findings.
const AT_END: &str = "Before you stop, look at this. You hear it once, and can stop after that.";
const STILL_THERE: &str = "guardlint told you about these problems, and they are still there. Fix them now. For one that is right \
                           as it is, add the exception comment with the reason, or tell the person why it stays.\n";

/// How the hook was started. As text, this tells hooks apart that report different things.
#[derive(Debug)]
pub(crate) struct Options {
    pub(crate) config: Option<PathBuf>,
    pub(crate) no_python_plugins: bool,
    /// The commit that findings have to be newer than.
    pub(crate) since: Option<String>,
}

/// Only what is needed here, so that nothing else in the input matters.
#[derive(Deserialize)]
struct Input {
    #[serde(default, rename = "tool_input")]
    tool: ToolInput,
    #[serde(default)]
    tool_name: Value,
    #[serde(default)]
    tool_response: Value,
    #[serde(default)]
    hook_event_name: Value,
    /// Whether the agent wanted to stop before in this turn, and a hook kept it going.
    #[serde(default)]
    stop_hook_active: Value,
}

#[derive(Deserialize, Default)]
struct ToolInput {
    file_path: Option<PathBuf>,
    notebook_path: Option<PathBuf>,
    /// For a shell. What it says does not matter, because no one could tell what it changes.
    command: Option<IgnoredAny>,
}

/// Read apart from [`Input`], since a folder that makes no sense must not stop the check.
#[derive(Deserialize)]
struct Now {
    /// Where the agent is. The hook itself may run elsewhere: in a worktree session of Claude's desktop
    /// app, it runs in the main checkout.
    cwd: PathBuf,
}

pub(crate) fn run(here: &Path, options: Options) -> ExitCode {
    match check(here, options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(TELL_AGENT),
        Err(error) => {
            eprintln!(
                "error: guardlint could not check the edited files: {}",
                visible_lines(&format!("{error:#}"))
            );
            ExitCode::from(TELL_PERSON)
        }
    }
}

/// Whether there is nothing to tell.
fn check(here: &Path, options: Options) -> Result<bool> {
    let hook = format!("{options:?}");
    let Options {
        config,
        no_python_plugins,
        since,
    } = options;
    let mut input = Vec::new();
    std::io::stdin().lock().read_to_end(&mut input)?;
    let Input {
        tool,
        tool_name,
        tool_response,
        hook_event_name: event,
        stop_hook_active,
    } = serde_json::from_slice(&input)
        .context("expected JSON about a tool call on standard input, as a hook gets it")?;
    // The agent may have moved to another folder since it started.
    let started_in = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir());
    let engines = Engines {
        own_roots: own_roots(started_in.as_deref(), config.is_some()),
        project: match started_in {
            // As the system reads `..` in the path of the chosen settings, and as `check` sees it there.
            Some(folder) if config.is_some() => without_links(folder),
            Some(folder) => folder,
            None => here.to_path_buf(),
        },
        config,
        no_python_plugins,
        since,
    };
    // Also when there is nothing to check, so that `guardlint setup claude --check` can tell that it runs.
    let record = Repository::note_hook(&engines.project);
    if matches!(event.as_str(), Some("Stop" | "SubagentStop")) {
        let told = Told::open(record.as_deref(), &input, &hook);
        engines.check_at_end(told, stop_hook_active == true)?;
        return Ok(true);
    }
    let outcome = if let Some(edited) = tool.file_path.or(tool.notebook_path) {
        // As Claude Code says it when there was no such file before.
        let is_new = tool_name == "Write" && tool_response["type"] == "create";
        engines.check_edited(here.join(edited), is_new)?
    } else if tool.command.is_some() {
        let now = serde_json::from_slice(&input).map(|Now { cwd }| here.join(cwd));
        let now = now.ok().filter(|folder| folder.is_dir());
        let now = match now {
            // `starts_with` would take a folder beside the project for one inside it.
            Some(folder) if goes_up(&folder) => Some(without_links(folder)),
            now => now,
        };
        engines.check_changed(here, now.as_deref())
    } else {
        Outcome::default()
    };
    let mut told = Told::open(record.as_deref(), &input, &hook);
    if let Some(script) = &outcome.script {
        told.made(script.clone());
    }
    outcome.tell(&engines.project, told, &event)
}

struct Engines {
    project: PathBuf,
    /// The settings that the user chose for `project`, relative to it.
    config: Option<PathBuf>,
    no_python_plugins: bool,
    since: Option<String>,
    /// Where the project that the agent was started in has its settings.
    own_roots: Vec<PathBuf>,
}

fn goes_up(path: &Path) -> bool {
    path.components().any(|part| part == Component::ParentDir)
}

/// The folder without links in its path, in a form that git can start in.
fn without_links(folder: PathBuf) -> PathBuf {
    let Ok(real) = folder.canonicalize() else {
        return folder;
    };
    if !cfg!(windows) {
        return real;
    }
    let plain = real.to_string_lossy();
    match plain.strip_prefix(r"\\?\") {
        Some(plain) if !plain.starts_with("UNC") => PathBuf::from(plain),
        _ => folder,
    }
}

/// The settings that the user chose, for the files of one repository.
struct Chosen {
    file: PathBuf,
    /// The folder that the agent was started in, or the same one in another worktree.
    started_in: PathBuf,
    /// The project around `started_in`, going by the settings that would be found there.
    root: PathBuf,
    /// Whether the settings that would be found there have a mistake, which does not matter now.
    is_default_broken: bool,
    is_other_worktree: bool,
}

/// The settings for a file.
struct Settings {
    found: Discovered,
    /// The folder that holds the project. The settings that the user chose can be anywhere.
    project: PathBuf,
    is_chosen: bool,
}

type IsChosen = bool;
/// Settings, notes about them, and the files that they are for.
type Group = (Config, BTreeSet<String>, Vec<PathBuf>);

/// Empty when that is not known. The folder where the agent is now says nothing about it.
///
/// There are two when the agent was started through a link into another project. When the user chose settings,
/// those in the project need not be readable.
fn own_roots(started_in: Option<&Path>, is_chosen: bool) -> Vec<PathBuf> {
    let Some(folder) = started_in.filter(|folder| folder.is_absolute()) else {
        return Vec::new();
    };
    let real = folder.canonicalize().ok();
    [Some(folder), real.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(|folder| {
            let root = if is_chosen {
                Config::project_around(folder)
            } else {
                Config::discover(folder, &guardlint_plugins::sections())
                    .ok()?
                    .root
            };
            root.canonicalize().ok()
        })
        .collect()
}

impl Engines {
    fn check_edited(&self, mut edited: PathBuf, is_new: bool) -> Result<Outcome> {
        let is_notebook = edited.extension().is_some_and(|kind| kind == "ipynb");
        if !edited.is_file() || !(is_notebook || is_python(&edited)) {
            return Ok(Outcome::default());
        }
        let mut project = self.project.clone();
        if goes_up(&edited) || !edited.starts_with(&project) {
            // One of them may go through a link.
            edited = edited.canonicalize()?;
            project = project.canonicalize()?;
        }
        let had = content(&edited);
        let around = Repository::around(edited.parent().unwrap_or(&project), Trust::Untrusted);
        let standing = |path: &Path| match &around {
            Ok(Some(_)) => Repository::standing(path).unwrap_or(Standing::Tracked),
            Ok(None) => Standing::New,
            // When git can't say, the edit is checked.
            Err(_) => Standing::Tracked,
        };
        let repository = around.as_ref().ok().and_then(Option::as_ref);
        let top = repository.map(Repository::top);
        let mut outcome = self.check(
            &project,
            top.as_deref(),
            std::slice::from_ref(&edited),
            standing,
        );
        if outcome.unchecked.is_empty() {
            // The agent has to hear what was found, whatever goes wrong here. After a command, the
            // same problem is an error.
            if let Some(repository) = repository {
                let _ = repository.remember(&edited, had);
            }
            if is_new && !is_notebook && edited.parent() == top.as_deref() {
                outcome.script = Some(edited);
            }
        }
        Ok(outcome)
    }

    /// The command may have changed any file. Those that git knows about in the project, and where the
    /// agent is now, are looked at once after each change. That is `here`, or `now` if the input names
    /// another folder.
    fn check_changed(&self, here: &Path, now: Option<&Path>) -> Outcome {
        let mut outcome = Outcome::default();
        let mut repositories: Vec<Repository> = Vec::new();
        // The same as for its rules in Python.
        let own = if self.no_python_plugins || self.own_roots.is_empty() {
            Trust::Untrusted
        } else {
            Trust::Trusted
        };
        let mut folders = vec![(&*self.project, own)];
        for folder in [Some(here), now].into_iter().flatten() {
            // Asking git takes time. Nobody has chosen to trust these.
            if !folders.iter().any(|(known, _)| *known == folder) {
                folders.push((folder, Trust::Untrusted));
            }
        }
        for (folder, trust) in folders {
            match Repository::around(folder, trust) {
                Ok(Some(new)) if !repositories.iter().any(|known| known.is(&new)) => {
                    repositories.push(new);
                }
                Ok(_) => {}
                Err(error) => outcome.problem = Some(error),
            }
        }
        for repository in repositories {
            if let Err(error) = self.check_repository(&repository, &mut outcome) {
                outcome.problem = Some(error);
            }
        }
        outcome
    }

    /// Keeps an agent that wants to stop going, once, if something that it was told about is still there.
    ///
    /// What else is wrong is left out: the agent may only have answered a question, and git can't tell who changed a
    /// file.
    fn check_at_end(&self, mut told: Told, is_kept_going: bool) -> Result<()> {
        let open = told.ask();
        if is_kept_going {
            told.save();
            return Ok(());
        }
        let scripts = told.take_scripts();
        let findings = self.still_there(open, &mut told)?;
        let texts = [findings, about_scripts(&scripts)];
        let texts: Vec<_> = texts.into_iter().flatten().collect();
        told.save();
        if !texts.is_empty() {
            let text = format!("{AT_END}\n{}", texts.join("\n"));
            // With exit code 2, Claude Code would take a line of code with `No such file` for a hook that is missing.
            let answer = json!({ "decision": "block", "reason": text });
            writeln!(std::io::stdout().lock(), "{answer}")?;
        }
        Ok(())
    }

    /// Lists those of the findings in these files that are still there.
    fn still_there(
        &self,
        open: Vec<(PathBuf, BTreeSet<u64>)>,
        told: &mut Told,
    ) -> Result<Option<String>> {
        // One file can have been named with a link in its path, and without.
        let mut files: BTreeMap<PathBuf, BTreeSet<u64>> = BTreeMap::new();
        for (file, findings) in open {
            if file.is_file() {
                files
                    .entry(without_links(file))
                    .or_default()
                    .extend(findings);
            }
        }
        let mut repositories: BTreeMap<Option<PathBuf>, Vec<PathBuf>> = BTreeMap::new();
        let mut tops: BTreeMap<&Path, Option<PathBuf>> = BTreeMap::new();
        for file in files.keys() {
            let folder = file.parent().unwrap_or(file);
            let top = tops.entry(folder).or_insert_with(|| {
                let around = Repository::around(folder, Trust::Untrusted).ok().flatten();
                around.map(|repository| without_links(repository.top()))
            });
            repositories
                .entry(top.clone())
                .or_default()
                .push(file.clone());
        }
        let project = without_links(self.project.clone());
        let mut outcome = Outcome::default();
        for (top, paths) in repositories {
            // The hook did not leave them out before.
            let new = self.check(&project, top.as_deref(), &paths, |_| Standing::Tracked);
            outcome.found.extend(new.found);
            outcome.problem = new.problem.or(outcome.problem);
        }
        for found in &mut outcome.found {
            let root = found.engine.root().to_path_buf();
            found.compared.new.retain(|finding| {
                files
                    .get(&root.join(&finding.path))
                    .is_some_and(|open| open.contains(&finding.id()))
            });
        }
        outcome.found.retain(|found| !found.compared.new.is_empty());
        if outcome.found.is_empty() {
            return match outcome.problem {
                Some(problem) => Err(problem),
                None => Ok(None),
            };
        }
        let text = outcome.text(&project, told, Some(STILL_THERE))?;
        told.ask();
        Ok(Some(text))
    }

    fn check_repository(&self, repository: &Repository, outcome: &mut Outcome) -> Result<()> {
        let changes = repository.changes()?;
        let standing = |path: &Path| {
            if changes.new.contains(path) {
                Standing::New
            } else {
                Standing::Tracked
            }
        };
        let new = self.check(
            &self.project,
            Some(&repository.top()),
            &changes.paths,
            standing,
        );
        outcome.found.extend(new.found);
        if new.problem.is_some() {
            outcome.problem = new.problem;
        }
        changes.remember(&new.unchecked)
    }

    /// Why the rules in Python of the project in `root` are left out. They are code, and nobody has chosen
    /// to run that of another project by editing a file there.
    ///
    /// `chosen` is the file with the settings, if the user chose it.
    fn why_no_python(&self, root: &Path, chosen: Option<&Path>) -> Option<String> {
        let why = because_of_option(self.no_python_plugins);
        if why.is_some() {
            return why;
        }
        if self.own_roots.is_empty() {
            return Some(
                "`CLAUDE_PROJECT_DIR` has to name the folder that the agent was started in, and \
                 that folder needs settings that can be read"
                    .to_string(),
            );
        }
        let is_own = root.canonicalize().is_ok_and(|root| {
            self.is_own(&root, chosen.is_some()) || self.is_in_own_worktree(&root, chosen.is_some())
        });
        if !is_own {
            return Some(format!(
                "the hook runs them only for the project that the agent was started in, and not \
                 for the one in {}",
                root.display()
            ));
        }
        // Chosen settings that are links count as belonging to the folder of the file that they lead to. The file
        // that the project uses without a choice can be anywhere, since projects share one that way.
        let file = chosen?;
        let real = file.canonicalize().ok();
        let folder = real.as_deref().and_then(Path::parent);
        let is_shared = || {
            self.own_roots.iter().any(|own| {
                let own = Config::discover(own, &guardlint_plugins::sections())
                    .ok()
                    .and_then(|config| config.file);
                own.is_some_and(|own| real.is_some() && own.canonicalize().ok() == real)
            })
        };
        let is_own = folder.is_some_and(|folder| {
            root.canonicalize().is_ok_and(|root| root == folder)
                || self.is_own(folder, true)
                || self.is_in_own_worktree(folder, true)
                || is_shared()
        });
        (!is_own).then(|| {
            format!(
                "the hook runs them only for the project that the agent was started in, and {} \
                 leads to a file outside it: {}",
                file.display(),
                real.as_deref().unwrap_or(file).display()
            )
        })
    }

    /// Whether `root` holds the settings of the agent's own project. Those that the user chose can be in a folder
    /// inside it, but not in another repository there.
    fn is_own(&self, root: &Path, is_chosen: bool) -> bool {
        if self.own_roots.iter().any(|own| own == root) {
            return true;
        }
        let Ok(started_in) = self.project.canonicalize() else {
            return false;
        };
        let has_no_repository_between = |own: &PathBuf| {
            root.ancestors()
                .take_while(|folder| folder != own)
                .all(|folder| {
                    let is_bare = folder.join("HEAD").is_file() && folder.join("objects").is_dir();
                    let is_top = is_bare || folder.join(".git").symlink_metadata().is_ok();
                    !is_top || started_in.starts_with(folder)
                })
        };
        is_chosen
            && self
                .own_roots
                .iter()
                .any(|own| root.starts_with(own) && has_no_repository_between(own))
            && match (
                Repository::top_and_history(&self.project),
                Repository::top_and_history(root),
            ) {
                (Ok(own), Ok(other)) => own == other,
                (Err(_), Err(_)) => true,
                _ => false,
            }
    }

    /// Whether this is the agent's own project in another worktree of its repository.
    fn is_in_own_worktree(&self, root: &Path, is_chosen: bool) -> bool {
        self.own_worktree(root).is_some_and(|(own_top, top)| {
            root.strip_prefix(&top)
                .is_ok_and(|place| self.is_own(&own_top.join(place), is_chosen))
        })
    }

    /// The top folders of the agent's own worktree and of the one that `folder` is in, if both are of one
    /// repository, which lists them.
    fn own_worktree(&self, folder: &Path) -> Option<(PathBuf, PathBuf)> {
        // Not from `own_roots`, which on Windows have a form that git may not start in. What git finds from
        // `folder` itself counts, because another repository, or files without one, can be inside a
        // worktree or where one was before.
        let (own_top, own_history) = Repository::top_and_history(&self.project).ok()?;
        let (top, history) = Repository::top_and_history(folder).ok()?;
        let is_listed = history == own_history
            && Repository::worktrees(&self.project).is_ok_and(|tops| {
                tops.iter()
                    .any(|listed| listed.canonicalize().is_ok_and(|listed| listed == top))
            });
        is_listed.then_some((own_top, top))
    }

    /// The settings that the user chose, for files in the repository at `top`. Another worktree has its own
    /// copy of them, unless they are outside the repository.
    fn chosen(&self, project: &Path, top: Option<&Path>) -> Result<Option<Chosen>> {
        let Some(config) = &self.config else {
            return Ok(None);
        };
        let mut file = std::path::absolute(project.join(config))?;
        let mut started_in = project.to_path_buf();
        let tops = top.and_then(|top| Some((top, self.own_worktree(top)?)));
        let other = tops.filter(|(_, (own_top, real_top))| own_top != real_top);
        if let Some((top, (own_top, _))) = &other {
            let there = |folder: &Path| {
                let folder = folder.canonicalize().ok()?;
                Some(top.join(folder.strip_prefix(own_top).ok()?))
            };
            if let Some(folder) = there(project) {
                started_in = folder;
            }
            if let (Some(folder), Some(name)) = (file.parent().and_then(there), file.file_name()) {
                file = folder.join(name);
            }
        }
        Ok(Some(Chosen {
            file,
            root: Config::project_around(&started_in),
            is_default_broken: Config::discover(&started_in, &guardlint_plugins::sections())
                .is_err(),
            started_in,
            is_other_worktree: other.is_some(),
        }))
    }

    /// The settings for a file: those that the user chose for the files of the agent's own project, and
    /// those that are found for others.
    fn settings(
        project: &Path,
        top: Option<&Path>,
        chosen: Option<&Chosen>,
        path: &PathBuf,
    ) -> Result<Settings> {
        let found = Self::settings_for(project, top, path);
        let chosen = chosen.filter(|chosen| {
            let is_same_repository = top.is_none_or(|top| chosen.started_in.starts_with(top));
            let is_inside = is_same_repository && path.starts_with(&chosen.started_in);
            // Without the choice, these would use the same settings as the agent's own project, or none.
            let has_no_others = || {
                found.as_ref().is_ok_and(|Discovered { config, .. }| {
                    config.root == chosen.root
                        || (config.file.is_none() && path.starts_with(&chosen.root))
                })
            };
            let is_in_project = chosen.is_default_broken
                && found.is_err()
                && is_same_repository
                && path.starts_with(&chosen.root);
            is_inside || has_no_others() || is_in_project
        });
        let Some(chosen) = chosen else {
            let found = found?;
            return Ok(Settings {
                project: found.config.root.clone(),
                found,
                is_chosen: false,
            });
        };
        let config = Config::from_file(&chosen.file, &guardlint_plugins::sections())?;
        let mut notes = Vec::new();
        if let Some(file) = &config.file
            && (chosen.is_other_worktree || !project.starts_with(&config.root))
        {
            notes.push(uses_settings_in(file));
        }
        Ok(Settings {
            found: Discovered { config, notes },
            project: chosen.root.clone(),
            is_chosen: true,
        })
    }

    /// The settings that are found for a file. A repository inside the project, such as a worktree, has settings
    /// and a record of its own.
    fn settings_for(project: &Path, top: Option<&Path>, path: &PathBuf) -> Result<Discovered> {
        let paths = std::slice::from_ref(path);
        let found = Config::discover_for(project, paths, &guardlint_plugins::sections());
        let around = found.as_ref().map_or(project, |found| &found.config.root);
        let inner = top.filter(|top| {
            path.starts_with(top)
                && top.starts_with(around)
                && *top != around
                && !project.starts_with(top)
        });
        let Some(inner) = inner else {
            return found;
        };
        let mut found = Config::discover_for(inner, paths, &guardlint_plugins::sections())?;
        if let Some(file) = &found.config.file
            && !project.starts_with(&found.config.root)
        {
            found.notes.push(uses_settings_in(file));
        }
        Ok(found)
    }

    /// `top` is the top folder of the repository that `paths` are in, and `standing` is what git says about
    /// one of them.
    fn check(
        &self,
        project: &Path,
        top: Option<&Path>,
        paths: &[PathBuf],
        standing: impl Fn(&Path) -> Standing,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        let chosen = match self.chosen(project, top) {
            Ok(chosen) => chosen,
            Err(error) => {
                outcome.unchecked = paths.to_vec();
                outcome.problem = Some(error);
                return outcome;
            }
        };
        // One folder can have the settings that the user chose, and others.
        let mut projects: BTreeMap<(PathBuf, IsChosen), Group> = BTreeMap::new();
        for path in paths {
            match Self::settings(project, top, chosen.as_ref(), path) {
                Ok(settings) if path.starts_with(&settings.project) => {
                    let (found, is_chosen) = (settings.found, settings.is_chosen);
                    // A run on the project fails then. Here, the file would only seem to be clean. What
                    // git ignores is seldom meant, unless it ignores the whole project.
                    if let Err(error) = found.config.check_left_out(path)
                        && !(matches!(standing(path), Standing::Ignored)
                            && is_left_out(path, &settings.project, &found.config, top, &standing))
                    {
                        outcome.unchecked.push(path.clone());
                        outcome.problem = Some(error);
                        continue;
                    }
                    if is_left_out(path, &settings.project, &found.config, top, &standing) {
                        outcome.unchecked.push(path.clone());
                        continue;
                    }
                    let place = (found.config.root.clone(), is_chosen);
                    let group = projects.entry(place).or_insert_with_key(|(root, _)| {
                        let mut config = found.config;
                        let file = chosen.as_ref().filter(|_| is_chosen);
                        config.no_python_plugins =
                            self.why_no_python(root, file.map(|chosen| &*chosen.file));
                        (config, BTreeSet::new(), Vec::new())
                    });
                    group.1.extend(found.notes);
                    group.2.push(path.clone());
                }
                // Scratch files elsewhere have not agreed to anything.
                Ok(_) => outcome.unchecked.push(path.clone()),
                Err(error) => {
                    outcome.unchecked.push(path.clone());
                    outcome.problem = Some(error);
                }
            }
        }
        for ((_, is_chosen), (config, notes, paths)) in projects {
            match Found::of(config, is_chosen, notes, &paths, self.since.as_deref()) {
                Ok(found) => outcome.found.push(found),
                Err(error) => {
                    outcome.unchecked.extend(paths);
                    outcome.problem = Some(error);
                }
            }
        }
        outcome
    }
}

/// Whether a run on the project would skip a file: one that git ignores, or a hidden one that git does not
/// track.
fn is_left_out(
    path: &Path,
    project: &Path,
    config: &Config,
    top: Option<&Path>,
    standing: impl Fn(&Path) -> Standing,
) -> bool {
    // Such a run starts in the project, or in each folder that `include` names, and takes those as they are.
    // `include` has its own way to write the path of a project that is reached through a link.
    let in_project = config.as_in_project(path);
    let start = [Some(project.to_path_buf()), top.map(Path::to_path_buf)]
        .into_iter()
        .flatten()
        .map(|folder| (folder, path))
        .chain(config.included().map(|folder| (folder, &*in_project)))
        .filter_map(|(folder, path)| Some((path.strip_prefix(&folder).ok()?, folder)))
        .min_by_key(|(inside, _)| inside.components().count());
    let Some((inside, start)) = start else {
        return false;
    };
    match standing(path) {
        Standing::Tracked => false,
        Standing::New => inside
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.')),
        Standing::Ignored => {
            Some(start.as_path()) == top || !Repository::lists_as_ignored(&start).unwrap_or(true)
        }
    }
}

/// What is wrong in one project.
struct Found {
    /// About which settings were used, and what could not be compared.
    notes: BTreeSet<String>,
    compared: Compared,
    files: usize,
    /// The findings in each file by their [`id`](guardlint_core::Finding::id), with those that are recorded or older. Files
    /// that could not be checked are left out.
    present: BTreeMap<String, BTreeSet<u64>>,
    engine: Engine,
    /// The name of the file with the settings, in the folder of the project, if the user chose it.
    chosen: Option<String>,
    no_python_plugins: bool,
}

impl Found {
    fn of(
        config: Config,
        is_chosen: IsChosen,
        mut notes: BTreeSet<String>,
        paths: &[PathBuf],
        since: Option<&str>,
    ) -> Result<Self> {
        let file = config.file.as_ref().filter(|_| is_chosen);
        let chosen = file
            .and_then(|file| file.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let no_python_plugins = config.no_python_plugins.is_some();
        let engine = Shared::default().engine_for(config, Format::Text)?;
        let report = engine.check(paths)?;
        // Its other notes say that `include` leaves some files out, which nobody named here, or are about
        // the rest of the project.
        notes.extend(report.missed.values().flatten().cloned());
        let files = report.paths.len();
        let mut present = BTreeMap::new();
        // Otherwise a rule may have missed what was there before.
        if report.missed.is_empty() {
            present.extend(report.readable().map(|path| (path.into(), BTreeSet::new())));
        }
        for finding in report.findings() {
            if let Some(present) = present.get_mut(&finding.path) {
                present.insert(finding.id());
            }
        }
        let mut compared = compare(&engine, report)?;
        if let Some(since) = since.filter(|_| !compared.new.is_empty()) {
            // This starts no programs of the repository, whoever chose it.
            let newer = Commit::find(engine.root(), since, Trust::Untrusted)
                .and_then(|commit| compared.clone().since(&engine, &commit));
            match newer {
                Ok(newer) => {
                    notes.extend(newer.older.iter().flat_map(|older| older.notes.clone()));
                    compared = newer;
                }
                // The agent hears too much then, which is better than nothing.
                Err(error) => {
                    notes.insert(format!("older problems are listed too, because {error:#}"));
                }
            }
        }
        Ok(Self {
            notes,
            compared,
            files,
            present,
            engine,
            chosen,
            no_python_plugins,
        })
    }
}

/// Asks about those of the scripts that nothing uses. This is no finding: only the agent knows what they are for.
fn about_scripts(scripts: &BTreeSet<PathBuf>) -> Option<String> {
    let mut unused = Vec::new();
    // Whatever goes wrong, the agent can do without this.
    let folders: BTreeSet<_> = scripts.iter().filter_map(|it| it.parent()).collect();
    for folder in folders {
        if let Ok(Some(repository)) = Repository::around(folder, Trust::Untrusted) {
            let here = scripts.iter().filter(|it| it.parent() == Some(folder));
            let here: Vec<_> = here.filter(|it| it.is_file()).cloned().collect();
            unused.extend(repository.unused_scripts(&here).unwrap_or_default());
        }
    }
    let names: Vec<_> = unused
        .iter()
        .filter_map(|script| Some(script.file_name()?.to_string_lossy().into_owned()))
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "You made new Python files in the top folder of the project, where it keeps no scripts, and guardlint found no other \
             file that mentions them: {}. Is each still needed? Leave what you were asked for, and what something uses. \
             Put a test that is worth keeping with the other tests. Delete only what you made to try something.\n",
            some_of(&names)
        )
    })
}

#[derive(Default)]
struct Outcome {
    /// One for each project, also when nothing is wrong in it.
    found: Vec<Found>,
    /// Those that have no settings, or had a problem.
    unchecked: Vec<PathBuf>,
    /// The last one. A problem with some files must not hide what is wrong in others.
    problem: Option<Error>,
    /// The file that was checked, if the agent has just made it in the top folder of its repository.
    script: Option<PathBuf>,
}

impl Outcome {
    /// Prints what was found, and says whether that is nothing. `project` is the folder that the agent was
    /// started in.
    fn tell(mut self, project: &Path, mut told: Told, event: &Value) -> Result<bool> {
        let gone = self.gone(project, &mut told);
        self.found.retain(|found| !found.compared.new.is_empty());
        if self.found.is_empty() {
            if let Some(problem) = self.problem {
                return Err(problem);
            }
            told.save();
            // The agent sees this only in JSON, and for these events.
            let is_known = matches!(event.as_str(), Some("PostToolUse" | "PostToolUseFailure"));
            if let Some(gone) = gone.filter(|_| is_known) {
                let output = json!({ "hookEventName": event, "additionalContext": gone });
                let mut out = std::io::stdout().lock();
                writeln!(out, "{}", json!({ "hookSpecificOutput": output }))?;
            }
            return Ok(true);
        }
        let text = self.text(project, &mut told, gone.map(|gone| gone + "\n").as_deref())?;
        told.save();
        std::io::stderr().lock().write_all(text.as_bytes())?;
        Ok(false)
    }

    /// What the agent gets to read about the findings, of which there must be some, after `start`. Notes them as told.
    fn text(mut self, project: &Path, told: &mut Told, start: Option<&str>) -> Result<String> {
        // Nothing names the agent's own project, so it must not look like a part of another one. Of the
        // projects around that folder, it is the innermost.
        self.found.sort_by_key(|found| {
            let root = found.engine.root();
            let depth = project.starts_with(root).then(|| root.components().count());
            Reverse(depth)
        });
        let projects: Vec<_> = self
            .found
            .iter()
            .map(|found| ForAgent {
                notes: &found.notes,
                compared: &found.compared,
                files: found.files,
                root: found.engine.root(),
                chosen: found.chosen.as_deref(),
                no_python_plugins: found.no_python_plugins,
                told,
            })
            .collect();
        let mut text = String::new();
        if let Some(error) = self.problem {
            writeln!(
                text,
                "warning: guardlint had a problem with the changed files: {}",
                visible_lines(&format!("{error:#}"))
            )?;
        }
        text += start.unwrap_or_default();
        let (findings, shown) = for_agent(&projects)?;
        text += &findings;
        let shown: Vec<_> = (self.found.iter().zip(shown))
            .flat_map(|(found, shown)| {
                let root = found.engine.root();
                let shown = shown.into_iter().cloned();
                shown.map(|finding| (whole_path(root, &finding.path), finding))
            })
            .collect();
        for (file, finding) in shown {
            if text.len() < AGENT_SEES {
                told.advise(&finding);
            }
            told.tell(file, &finding);
        }
        Ok(text)
    }

    /// Names the files in which everything that the agent has heard of is gone, and nothing else is wrong.
    fn gone(&self, project: &Path, told: &mut Told) -> Option<String> {
        let mut files = Vec::new();
        for found in &self.found {
            let wrong: BTreeSet<_> = found.compared.new.iter().map(|it| &it.path).collect();
            for (path, present) in &found.present {
                let whole = whole_path(found.engine.root(), path);
                if told.look(&whole, present) && !wrong.contains(path) {
                    let inside = Path::new(&whole).strip_prefix(project);
                    let shown = inside.map(|path| path.to_string_lossy().into_owned());
                    files.push(shown.unwrap_or(whole));
                }
            }
        }
        (!files.is_empty()).then(|| {
            format!(
                "guardlint no longer finds the problems that it reported in {}.",
                some_of(&files)
            )
        })
    }
}
