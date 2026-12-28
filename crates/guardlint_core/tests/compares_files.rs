//! Rules that compare files, shown with a small one: the same function body in two files.
#![allow(clippy::unwrap_used, reason = "a broken test should stop at once")]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::Result;
use guardlint_core::ast::Stmt;
use guardlint_core::{
    Commit, Compared, Config, Decision, Deferred, Engine, FileContext, Plugin, PluginConfig,
    Report, Reporter, Rule, RuleInfo, Trust,
};
use serde::Deserialize;
use tempfile::TempDir;

/// The rule can't tell what this body does.
const UNCLEAR: &str = "unclear()";

struct SameBody {
    info: RuleInfo,
    /// Shorter bodies are left alone.
    min_statements: usize,
}

impl Rule for SameBody {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares_files(&self) -> bool {
        true
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        if let Stmt::FunctionDef(function) = stmt
            && function.body.len() >= self.min_statements
        {
            let body: Vec<&str> = function.body.iter().map(|stmt| file.text(stmt)).collect();
            report.defer(&function.name, body.join("\n").into());
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let mut same: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (item, function) in deferred.iter().enumerate() {
            let body = function.payload.as_str().unwrap();
            same.entry(body).or_default().push(item);
        }
        let unclear = |item: &usize| deferred[*item].payload == UNCLEAR;
        let mut found: Vec<Decision> = (0..deferred.len())
            .filter(unclear)
            .map(|item| Decision {
                item,
                span: None,
                message: "unclear".into(),
                certain: true,
                not_checked: true,
            })
            .collect();
        for items in same.values() {
            for &item in items {
                let others = items.iter().map(|&other| &deferred[other].path);
                let other = others
                    .into_iter()
                    .find(|&path| *path != deferred[item].path);
                found.extend(other.map(|other| Decision {
                    item,
                    span: None,
                    message: format!("the same as in {other}"),
                    certain: true,
                    not_checked: false,
                }));
            }
        }
        Ok(found)
    }
}

/// A plugin with that rule and a section of its own, `[copies]`.
struct Copies {
    bad: &'static [&'static str],
    good: &'static [&'static str],
}

const COPIES: Copies = Copies {
    bad: &[],
    good: &[],
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Section {
    min_statements: usize,
}

impl Plugin for Copies {
    fn name(&self) -> &'static str {
        "copies"
    }

    fn sections(&self) -> &'static [&'static str] {
        &["copies"]
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let section: Section = config.section("copies")?.unwrap_or_default();
        let owned = |snippets: &[&str]| snippets.iter().map(ToString::to_string).collect();
        Ok(vec![Box::new(SameBody {
            info: RuleInfo {
                name: "same-body".into(),
                default: true,
                bad: owned(self.bad),
                good: owned(self.good),
                ..RuleInfo::default()
            },
            min_statements: section.min_statements,
        })])
    }
}

const F: &str = "def f():\n    return 1 + 1\n";
const EXCEPTED: &str =
    "def g():  # guardlint: ignore[copies/same-body] generated\n    return 1 + 1\n";

fn project(files: &[(&str, &str)]) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), files);
    folder
}

fn write(folder: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

fn engine(folder: &Path, settings: &str) -> Engine {
    let config = Config::from_table(settings.parse().unwrap(), folder, &["copies"]).unwrap();
    Engine::new(config, &[Box::new(COPIES)], &[]).unwrap()
}

fn check(folder: &Path, settings: &str, paths: &[&str]) -> Report {
    let paths: Vec<_> = paths.iter().map(|path| folder.join(path)).collect();
    engine(folder, settings).check(&paths).unwrap()
}

/// `path rule` for each finding.
fn found(report: &Report) -> Vec<String> {
    let findings = report.findings();
    findings
        .map(|found| format!("{} {}", found.path, found.rule))
        .collect()
}

#[test]
fn a_run_on_one_file_finds_there_what_a_run_on_the_project_does() {
    let folder = project(&[("a.py", F), ("b.py", F), ("c.py", "x = 1\n")]);
    let whole = check(folder.path(), "", &[]);
    assert_eq!(
        found(&whole),
        ["a.py copies/same-body", "b.py copies/same-body"]
    );
    let one = check(folder.path(), "", &["a.py"]);
    assert_eq!(found(&one), ["a.py copies/same-body"]);
    assert_eq!(one.findings().next(), whole.findings().next());
    // The others are neither counted nor listed.
    assert_eq!(one.paths, ["a.py"]);
    assert!(found(&check(folder.path(), "", &["c.py"])).is_empty());
}

#[test]
fn an_exception_is_used_when_only_its_file_is_checked() {
    let folder = project(&[("a.py", F), ("b.py", EXCEPTED)]);
    let one = check(folder.path(), "", &["b.py"]);
    assert_eq!(found(&one), [""; 0]);
    assert_eq!(one.exceptions.len(), 1);
    // Those in the other files are not listed.
    assert!(check(folder.path(), "", &["a.py"]).exceptions.is_empty());
    write(folder.path(), &[("a.py", "x = 1\n")]);
    let gone = check(folder.path(), "", &["b.py"]);
    assert_eq!(found(&gone), ["b.py guardlint/unused-ignore"]);
}

#[test]
fn a_file_where_the_rule_may_not_report_is_still_compared() {
    let folder = project(&[("a.py", F), ("b.py", F)]);
    for settings in ["allow-in = ['a.py']", "only-in = ['b.py']"] {
        let settings = format!("[rules.'copies/same-body']\n{settings}");
        for paths in [&[][..], &["b.py"], &["a.py", "b.py"]] {
            let report = check(folder.path(), &settings, paths);
            assert_eq!(found(&report), ["b.py copies/same-body"], "{settings}");
        }
        assert!(found(&check(folder.path(), &settings, &["a.py"])).is_empty());
    }
    // What the settings leave out of the project is not in it for these rules either.
    for settings in ["exclude = ['a.py']", "include = ['b.py']"] {
        assert!(found(&check(folder.path(), settings, &["b.py"])).is_empty());
    }
}

#[test]
fn an_exception_is_not_called_unused_when_another_file_can_not_be_read() {
    let folder = project(&[("a.py", "def f(:\n"), ("b.py", EXCEPTED)]);
    let whole = check(folder.path(), "", &[]);
    assert_eq!(found(&whole), ["a.py guardlint/syntax-error"]);
    assert_eq!(whole.notes, [""; 0]);
    let one = check(folder.path(), "", &["b.py"]);
    assert_eq!(found(&one), [""; 0]);
    assert_eq!(one.notes.len(), 1);
    assert!(one.notes[0].contains("could not read `a.py`"), "{one:?}");
}

#[test]
fn a_rule_can_say_that_it_could_not_check_a_file() {
    let unclear = format!("def f():\n    {UNCLEAR}\n");
    let folder = project(&[("a.py", &unclear), ("b.py", EXCEPTED)]);
    let whole = check(folder.path(), "", &[]);
    assert_eq!(found(&whole), ["a.py guardlint/not-checked"]);
    assert_eq!(whole.notes, [""; 0]);
    // Where the rule may not report, that is no finding either.
    let settings = "[rules.'copies/same-body']\nallow-in = ['a.py']";
    for (settings, paths) in [("", &["b.py"][..]), (settings, &[])] {
        let report = check(folder.path(), settings, paths);
        assert_eq!(found(&report), [""; 0]);
        assert_eq!(report.notes.len(), 1);
        assert!(report.notes[0].contains("could not read `a.py`"));
    }
}

#[test]
fn a_file_named_through_a_link_is_not_its_own_copy() {
    let folder = project(&[("a.py", F)]);
    #[cfg(unix)]
    std::os::unix::fs::symlink("a.py", folder.path().join("link.py")).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file("a.py", folder.path().join("link.py")).is_err() {
        return;
    }
    let report = check(folder.path(), "", &["link.py"]);
    assert_eq!(report.paths, ["link.py"]);
    assert!(found(&report).is_empty());
}

#[test]
fn each_example_is_a_project_of_its_own() {
    let copies = Copies {
        bad: &[
            "# file: a.py\ndef f():\n    pass\n# file: shop/b.py\ndef g():\n    pass\n",
            "def f():\n    pass\n",
        ],
        good: &[
            // The same as a part of the first one.
            "def f():\n    pass\n",
            "# file: a.py\nx = 1\ndef f():\n    pass\n# file: b.py\ndef g():\n    pass\n",
        ],
    };
    let folder = project(&[("a.py", "def f():\n    pass\n")]);
    let config = Config::from_table(toml::Table::new(), folder.path(), &[]).unwrap();
    let engine = Engine::new(config, &[Box::new(copies)], &[]).unwrap();
    let report = engine.test_examples().unwrap();
    assert_eq!(report.checked, 4);
    let problems: Vec<&str> = report.failures.iter().map(|it| &*it.problem).collect();
    assert_eq!(
        problems,
        [
            "this bad example was not flagged",
            "this good example was flagged on line 2 of a.py"
        ]
    );
}

#[test]
fn an_example_only_writes_files_in_its_project() {
    for name in ["../a.py", "/a.py", ""] {
        let snippet: &'static str = format!("# file: {name}\nx = 1\n").leak();
        let copies = Copies {
            bad: vec![snippet].leak(),
            good: &[],
        };
        let folder = project(&[]);
        let config = Config::from_table(toml::Table::new(), folder.path(), &[]).unwrap();
        let engine = Engine::new(config, &[Box::new(copies)], &[]).unwrap();
        let error = format!("{:#}", engine.test_examples().unwrap_err());
        assert!(error.contains("copies/same-body"), "{error}");
        assert!(error.contains("not the path of a file"), "{error}");
    }
}

#[test]
fn a_plugin_has_its_own_section() {
    let folder = project(&[("a.py", F), ("b.py", F)]);
    let settings = "[copies]\nmin-statements = 2";
    assert!(found(&check(folder.path(), settings, &[])).is_empty());
    // Another plugin's section is as unknown as a misspelt one.
    let error = Config::from_table(settings.parse().unwrap(), folder.path(), &["ban"]).unwrap_err();
    assert!(error.to_string().contains("unknown field `copies`"));
}

/// Reports the last line of a file if that makes a `Cart`.
struct MakesCart(RuleInfo);

impl Rule for MakesCart {
    fn info(&self) -> &RuleInfo {
        &self.0
    }

    fn compares_files(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if let Some(Stmt::Expr(last)) = file.module().body.last()
            && file.type_name(&last.value).as_deref() == Some("Cart")
        {
            report.report(last, "a cart");
        }
    }
}

struct OfTypes;

impl Plugin for OfTypes {
    fn name(&self) -> &'static str {
        "types"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let shop = "# file: shop/cart.py\nclass Cart: ...\n# file: main.py\n";
        Ok(vec![Box::new(MakesCart(RuleInfo {
            name: "cart".into(),
            default: true,
            bad: vec![format!("{shop}from shop.cart import Cart\nCart()\n")],
            good: vec![format!("{shop}from shop.basket import Cart\nCart()\n")],
            ..RuleInfo::default()
        }))])
    }
}

#[test]
fn imports_in_an_example_lead_to_its_own_files() {
    // The project has a module of the same name.
    let folder = project(&[("shop/cart.py", "Cart = int\n"), ("shop/__init__.py", "")]);
    let config = Config::from_table(toml::Table::new(), folder.path(), &[]).unwrap();
    let engine = Engine::new(config, &[Box::new(OfTypes)], &[]).unwrap();
    let report = engine.test_examples().unwrap();
    assert_eq!((report.checked, report.failures), (2, vec![]));
}

fn git(folder: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(arguments)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", folder.join("none"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_PREFIX")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// What is new since the last commit in some of the files, as [`found`] has it.
fn new_in(folder: &Path, settings: &str, paths: &[&str]) -> Vec<String> {
    let engine = engine(folder, settings);
    let paths: Vec<_> = paths.iter().map(|path| folder.join(path)).collect();
    let compared = Compared {
        new: engine.check(&paths).unwrap().into_findings(),
        ..Compared::default()
    };
    let commit = Commit::find(engine.root(), "HEAD", Trust::Trusted).unwrap();
    let new = compared.since(&engine, &commit).unwrap().new;
    new.iter()
        .map(|found| format!("{} {}", found.path, found.rule))
        .collect()
}

#[test]
fn old_code_is_compared_with_all_the_old_code() {
    let folder = project(&[("a.py", F), ("b.py", F), ("c.py", "x = 1\n")]);
    git(folder.path(), &["init", "--quiet"]);
    git(folder.path(), &["add", "."]);
    git(folder.path(), &["commit", "--quiet", "-m", "x"]);
    // Both halves were there. The other one has changed since, and moved.
    write(folder.path(), &[("a.py", &format!("y = 2\n{F}"))]);
    fs::rename(folder.path().join("a.py"), folder.path().join("d.py")).unwrap();
    for paths in [&["b.py"][..], &[]] {
        let new = new_in(folder.path(), "", paths);
        assert!(
            !new.contains(&"b.py copies/same-body".to_string()),
            "{new:?}"
        );
    }
    // This one was no copy of anything.
    write(folder.path(), &[("c.py", F)]);
    assert_eq!(
        new_in(folder.path(), "", &["b.py", "c.py"]),
        ["c.py copies/same-body"]
    );
    let settings = "[rules.'copies/same-body']\nallow-in = ['d.py', 'a.py']";
    assert!(new_in(folder.path(), settings, &["b.py"]).is_empty());
}
