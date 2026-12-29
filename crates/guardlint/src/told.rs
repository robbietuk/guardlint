//! What each agent has heard from the hook.
//!
//! This only makes what the hook says shorter, so nothing depends on it: when it can't be read or written, the
//! agent hears everything again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use guardlint_core::Finding;
use serde::{Deserialize, Serialize};

/// Beside the record of what was looked at, which older versions read too.
const RECORD: &str = "guardlint-hook-told.json";

/// Seconds after which an agent that heard nothing is forgotten.
const FORGET: u64 = 24 * 60 * 60;

/// Seconds after which an agent gets the whole advice on a rule again. Claude Code shortens long conversations, and
/// nothing in the input of the hook says so. Until then, the agent has the short advice.
const REPEAT: u64 = 30 * 60;

/// Seconds since 1970.
type Time = u64;

/// Who is running the hook, going by its input.
#[derive(Deserialize)]
struct Agent {
    session_id: String,
    /// Only a subagent has one. It has the session of the agent that started it, and has not heard what that one did.
    agent_id: Option<String>,
}

/// What one agent has heard.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Heard {
    last: Time,
    /// By the whole path of each file.
    files: BTreeMap<String, InFile>,
    /// When each advice was given in full, by [`advice`].
    advice: BTreeMap<u64, Time>,
    /// The scripts that the agent made in the top folder of a repository, until it wants to stop.
    scripts: BTreeSet<PathBuf>,
}

/// The findings in one file that the agent has heard of, each by its [`Finding::id`].
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct InFile {
    /// Those that were still there when the hook last looked.
    open: BTreeSet<u64>,
    /// Those that were gone since.
    gone: BTreeSet<u64>,
    /// Those that the agent was asked about when it wanted to stop, and has not heard of since.
    asked: BTreeSet<u64>,
}

/// The record for one agent. While this exists, others that ask wait.
#[derive(Default)]
pub(crate) struct Told {
    record: Option<Record>,
    now: Time,
    heard: Heard,
}

struct Record {
    file: File,
    all: BTreeMap<String, Heard>,
    name: String,
}

impl Told {
    /// `beside` is a file in git's folder, and `input` what the hook got. Empty when it is not known which agent this
    /// is. `hook` stands for the options, since hooks with different settings must not take what another one reported
    /// for their own.
    pub(crate) fn open(beside: Option<&Path>, input: &[u8], hook: &str) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |time| time.as_secs());
        let record =
            beside.and_then(|beside| Record::open(&beside.with_file_name(RECORD), input, hook));
        let Some(mut record) = record else {
            return Self::default();
        };
        let is_recent = |time: Time| now.checked_sub(time).is_some_and(|ago| ago < FORGET);
        record.all.retain(|_, heard| is_recent(heard.last));
        Self {
            heard: record.all.get(&record.name).cloned().unwrap_or_default(),
            record: Some(record),
            now,
        }
    }

    /// Notes which findings a file has now, and says whether all that the agent has heard of are gone.
    pub(crate) fn look(&mut self, file: &str, present: &BTreeSet<u64>) -> bool {
        let Some(heard) = self.heard.files.get_mut(file) else {
            return false;
        };
        let had_any = !heard.open.is_empty();
        heard.gone.extend(heard.open.difference(present));
        heard.open.retain(|finding| present.contains(finding));
        had_any && heard.open.is_empty()
    }

    /// Whether the agent heard of this finding, and it was gone since then.
    pub(crate) fn is_back(&self, file: &str, finding: &Finding) -> bool {
        // Without a place, it may well be another one.
        !finding.place.is_empty()
            && self
                .heard
                .files
                .get(file)
                .is_some_and(|heard| heard.gone.contains(&finding.id()))
    }

    /// Whether the agent has the whole advice on this finding.
    pub(crate) fn has_advice(&self, finding: &Finding) -> bool {
        let time = self.heard.advice.get(&advice(finding));
        let ago = time.and_then(|time| self.now.checked_sub(*time));
        ago.is_some_and(|ago| ago < REPEAT)
    }

    /// Notes that the agent gets the whole advice on this finding, unless it has it already.
    pub(crate) fn advise(&mut self, finding: &Finding) {
        if !self.has_advice(finding) {
            self.heard.advice.insert(advice(finding), self.now);
        }
    }

    /// Notes a finding that the agent hears of now.
    pub(crate) fn tell(&mut self, file: String, finding: &Finding) {
        let heard = self.heard.files.entry(file).or_default();
        heard.gone.remove(&finding.id());
        heard.asked.remove(&finding.id());
        heard.open.insert(finding.id());
    }

    /// Notes a script that the agent made in the top folder of a repository.
    pub(crate) fn made(&mut self, script: PathBuf) {
        self.heard.scripts.insert(script);
    }

    /// The scripts that the agent made, each once.
    pub(crate) fn take_scripts(&mut self) -> BTreeSet<PathBuf> {
        std::mem::take(&mut self.heard.scripts)
    }

    /// The findings that were there when the hook last looked, by file, without those that this gave before and that the
    /// agent has not heard of since.
    pub(crate) fn ask(&mut self) -> Vec<(PathBuf, BTreeSet<u64>)> {
        let mut all = Vec::new();
        for (path, file) in &mut self.heard.files {
            let new: BTreeSet<_> = file.open.difference(&file.asked).copied().collect();
            file.asked.clone_from(&file.open);
            if !new.is_empty() {
                all.push((path.into(), new));
            }
        }
        all
    }

    pub(crate) fn save(self) {
        let Some(mut record) = self.record else {
            return;
        };
        let mut heard = self.heard;
        heard
            .files
            .retain(|_, file| !file.open.is_empty() || !file.gone.is_empty());
        if record.all.get(&record.name).cloned().unwrap_or_default() == heard {
            return;
        }
        heard.last = self.now;
        record.all.insert(record.name.clone(), heard);
        // The agent must not suffer from it.
        let _ = record.write();
    }
}

/// A number for a rule and what it says to do, since a rule about exceptions has several texts.
fn advice(finding: &Finding) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&finding.rule, &finding.help).hash(&mut hasher);
    hasher.finish()
}

/// The path that stands for a file of the project in `root`.
pub(crate) fn whole_path(root: &Path, path: &str) -> String {
    root.join(path).to_string_lossy().into_owned()
}

impl Record {
    fn open(path: &Path, input: &[u8], hook: &str) -> Option<Self> {
        let agent: Agent = serde_json::from_slice(input).ok()?;
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .ok()?;
        file.lock().ok()?;
        let mut text = Vec::new();
        file.read_to_end(&mut text).ok()?;
        Some(Self {
            file,
            all: serde_json::from_slice(&text).unwrap_or_default(),
            name: format!(
                "{} {} {hook}",
                agent.session_id,
                agent.agent_id.unwrap_or_default()
            ),
        })
    }

    fn write(&mut self) -> std::io::Result<()> {
        let text = serde_json::to_vec(&self.all)?;
        self.file.rewind()?;
        self.file.set_len(0)?;
        self.file.write_all(&text)
    }
}
