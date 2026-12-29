//! Runs the examples in `tests/cases`, which are small versions of code found in real projects. `README.md`
//! there says how to write one.
#![allow(clippy::panic, reason = "a broken case should stop at once")]

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{project, run};

#[derive(Default)]
struct Case {
    title: String,
    /// A path and the text of each file, with the configuration first.
    files: Vec<(String, String)>,
    expected: Vec<Expected>,
}

#[derive(Debug)]
struct Expected {
    path: String,
    line: u64,
    rule: String,
    is_possible: bool,
    /// A part of the message, or nothing if any message will do.
    message: String,
}

impl Expected {
    /// Reads `plugin/rule`, `plugin/rule possible` or `plugin/rule "part of the message"`.
    fn new(path: &str, line: u64, text: &str) -> Self {
        let (words, message) = match text.split_once('"') {
            Some((words, message)) => (
                words,
                message
                    .trim_end()
                    .strip_suffix('"')
                    .unwrap_or_else(|| panic!("no closing quote: {text}")),
            ),
            None => (text, ""),
        };
        let words: Vec<&str> = words.split_whitespace().collect();
        let (rule, is_possible) = match words[..] {
            [rule] => (rule, false),
            [rule, "possible"] => (rule, true),
            _ => panic!("expected a rule, and perhaps `possible`: {text}"),
        };
        Self {
            path: path.to_string(),
            line,
            rule: rule.to_string(),
            is_possible,
            message: message.to_string(),
        }
    }

    fn matches(&self, finding: &Value) -> bool {
        finding["path"] == self.path.as_str()
            && finding["line"] == self.line
            && finding["rule"] == self.rule.as_str()
            && finding["certain"] == !self.is_possible
            && finding["message"].as_str().unwrap().contains(&self.message)
    }
}

/// Takes the marks out of Python code. What is left is what guardlint reads.
fn take_marks(path: &str, code: &str, expected: &mut Vec<Expected>) -> String {
    let mut plain = String::new();
    for (index, line) in code.lines().enumerate() {
        let mut parts = line.split("#! ");
        let kept = parts.next().unwrap();
        let mut has_mark = false;
        for mark in parts {
            has_mark = true;
            expected.push(Expected::new(path, index as u64 + 1, mark.trim_end()));
        }
        plain += if has_mark { kept.trim_end() } else { kept };
        plain.push('\n');
    }
    plain
}

/// Stops at a mark that would be read as an ordinary comment, so that a slip can't make a case pass.
fn refuse_other_marks(path: &str, block: &str) {
    for (index, _) in block.match_indices("#!") {
        assert!(
            block[index + 2..].starts_with('/'),
            "{path}: `#!` that is neither a mark nor the first line of a script:\n{block}"
        );
    }
}

/// Reads the cases of one file. Text outside the blocks is for people.
fn read(text: &str) -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    let mut shared_config = None;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if let Some(title) = line.strip_prefix("## ") {
            cases.push(Case {
                title: title.to_string(),
                ..Case::default()
            });
        }
        let Some(info) = line.strip_prefix("```") else {
            assert!(
                !["```", "~~~"].contains(&line.trim_start().get(..3).unwrap_or("")),
                "a block has to start at the left, with three backticks: {line}"
            );
            continue;
        };
        let mut block = String::new();
        loop {
            let line = lines.next().expect("a block that is never closed");
            if line == "```" {
                break;
            }
            block += line;
            block.push('\n');
        }
        let (language, path) = info.split_once(' ').unwrap_or((info, ""));
        let path = match (language, path) {
            ("toml", "") => "guardlint.toml",
            ("python", "") => "a.py",
            ("expected", "") => "",
            (_, "") => panic!("a block without a path: {line}"),
            ("toml" | "python" | "json" | "text", path) => path,
            _ => panic!("not a kind of block that is known: {line}"),
        };
        let Some(case) = cases.last_mut() else {
            assert_eq!(path, "guardlint.toml", "only settings come before a title");
            shared_config = Some(block);
            continue;
        };
        if language == "expected" {
            for line in block.lines() {
                let (place, rest) = line.split_once(' ').unwrap();
                let (path, line) = place.rsplit_once(':').unwrap();
                case.expected
                    .push(Expected::new(path, line.parse().unwrap(), rest));
            }
            continue;
        }
        let block = if language == "python" {
            take_marks(path, &block, &mut case.expected)
        } else {
            block
        };
        // Settings may have a rule about such text.
        if language != "toml" {
            refuse_other_marks(path, &block);
        }
        assert!(
            case.files.iter().all(|(other, _)| other != path),
            "{}: two blocks for {path}",
            case.title
        );
        case.files.push((path.to_string(), block));
    }
    for case in &mut cases {
        if case.files.iter().all(|(path, _)| path != "guardlint.toml") {
            let config = shared_config.clone().expect("no settings");
            case.files.push(("guardlint.toml".to_string(), config));
        }
    }
    cases
}

/// What is different from what the case expects, or nothing.
fn differences(case: &Case) -> Vec<String> {
    let files: Vec<(&str, &str)> = case
        .files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let folder = project(&files);
    let outcome = run(folder.path(), &["check", "--format", "json"]);
    if outcome.code == 2 {
        return vec![outcome.err];
    }
    let mut found: Vec<Value> = serde_json::from_str(&outcome.out).unwrap();
    let mut different = Vec::new();
    for expected in &case.expected {
        match found.iter().position(|finding| expected.matches(finding)) {
            Some(index) => {
                found.remove(index);
            }
            None => different.push(format!("missing: {expected:?}")),
        }
    }
    different.extend(found.iter().map(|finding| {
        format!(
            "not expected: {}:{} {}{} {}",
            finding["path"].as_str().unwrap(),
            finding["line"],
            finding["rule"].as_str().unwrap(),
            if finding["certain"] == true {
                ""
            } else {
                " possible"
            },
            finding["message"],
        )
    }));
    different
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases")
}

fn check(area: &str) {
    let text = fs::read_to_string(folder().join(format!("{area}.md"))).unwrap();
    let cases = read(&text);
    assert!(!cases.is_empty(), "no cases in {area}.md");
    let mut report = String::new();
    for case in &cases {
        for difference in differences(case) {
            report += &format!("\n{area}.md, {}\n  {difference}", case.title);
        }
    }
    assert!(report.is_empty(), "{report}");
}

macro_rules! areas {
    ($($area:ident)*) => {
        const AREAS: &[&str] = &[$(stringify!($area)),*];
        $(
            #[test]
            fn $area() {
                check(stringify!($area));
            }
        )*
    };
}

areas! {
    attributes
    bans
    comments
    exceptions
    files
    guesses
    ignores
    methods
    modern
    patterns
    python_rules
    structure
    tests
    text
    typing
}

#[test]
fn every_file_with_cases_is_run() {
    let mut found: Vec<String> = fs::read_dir(folder())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_string())
        .filter(|name| name != "README")
        .collect();
    found.sort();
    assert_eq!(found, AREAS);
}
