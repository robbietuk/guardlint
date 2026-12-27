//! What happens to old findings when people and agents change real code: files that move, code that gets
//! another block around it, merges, notebooks, and files with unusual bytes.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::{BAN, Outcome, bans, git, project, run};

const USE: &str = "def title(row):\n    return getattr(row, 'title')\n";

/// The person who commits, for the commands of git that need one.
const PERSON: [&str; 4] = ["-c", "user.name=a", "-c", "user.email=a@example.com"];

fn commit(folder: &Path) {
    git(folder, &["add", "-A"]);
    git(folder, &[&PERSON[..], &["commit", "-qm", "x"]].concat());
}

/// A repository with everything committed on `main`. A ban on `getattr` is its only rule.
fn repository(files: &[(&str, &str)]) -> TempDir {
    let folder = project(&[("guardlint.toml", BAN)]);
    for (path, text) in files {
        write(folder.path(), path, text);
    }
    git(folder.path(), &["init", "-q", "-b", "main"]);
    commit(folder.path());
    folder
}

fn write(folder: &Path, path: &str, text: impl AsRef<[u8]>) {
    let path = folder.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// `path:line` of each finding.
fn places(outcome: &Outcome) -> Vec<String> {
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .take_while(|line| !line.is_empty() && outcome.code == 1)
        .map(|line| line.split(':').take(2).collect::<Vec<_>>().join(":"))
        .collect()
}

fn new_since_main(folder: &Path) -> Vec<String> {
    places(&run(folder, &["check", "--since", "main"]))
}

fn record(folder: &Path) {
    let outcome = run(folder, &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
}

/// Checks which findings are new after an edit, for the record and for `--since`, which have to agree.
#[track_caller]
fn assert_new(before: &[(&str, &str)], after: &[(&str, &str)], expected: &[&str]) {
    let folder = repository(before);
    let folder = folder.path();
    record(folder);
    for (path, text) in after {
        write(folder, path, text);
    }
    let recorded = run(folder, &["check"]);
    assert_eq!(places(&recorded), expected, "recorded: {}", recorded.out);
    fs::remove_file(folder.join("guardlint-baseline.json")).unwrap();
    assert_eq!(new_since_main(folder), expected, "since main");
}

/// Gives a hook what Claude Code would: the exit code, and what the agent or the person sees.
fn hook(folder: &Path, input: &Value) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_guardlint"))
        .arg("hook")
        .current_dir(folder)
        .env_remove("VIRTUAL_ENV")
        .env_remove("CONDA_PREFIX")
        .env_remove("CLAUDE_PROJECT_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.to_string().as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let code = output.status.code().unwrap();
    (code, String::from_utf8(output.stderr).unwrap())
}

fn hook_after_command(folder: &Path) -> (i32, String) {
    let input = json!({"tool_name": "Bash", "tool_input": {"command": "..."}});
    hook(folder, &input)
}

/// A notebook with these code cells, and with an output below the first one.
fn notebook(cells: &[&str], output: &str) -> String {
    let cells: Vec<Value> = cells
        .iter()
        .enumerate()
        .map(|(index, source)| {
            let text = if index == 0 { output } else { "" };
            json!({
                "cell_type": "code",
                "execution_count": index,
                "metadata": {},
                "outputs": [{"name": "stdout", "output_type": "stream", "text": [text]}],
                "source": source.trim_end().split_inclusive('\n').collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 2}).to_string()
}

#[test]
fn code_that_gets_a_block_around_it_is_not_new() {
    for after in [
        "def title(row):\n    with lock:\n        return getattr(row, 'title')\n",
        "def title(row):\n    try:\n        return getattr(row, 'title')\n    \
         except KeyError:\n        raise\n    finally:\n        row.close()\n",
        "def title(row):\n    for row in rows:\n        if row:\n            \
         return getattr(row, \"title\")\n",
        "@cache\nasync def title(row: Row, *, short: bool = False) -> str:\n    \
         \"\"\"Says what it is.\"\"\"\n    log(row)\n    return getattr(row, 'title')  # as shown\n",
    ] {
        assert_new(&[("a.py", USE)], &[("a.py", after)], &[]);
    }
}

#[test]
fn code_that_goes_to_another_function_class_or_file_is_new() {
    let method = "class Page:\n    def title(row):\n        return getattr(row, 'title')\n";
    let inner = "def title(row):\n    def read():\n        return getattr(row, 'title')\n    \
                 return read()\n";
    let renamed = USE.replace("title(", "heading(");
    for (after, line) in [(method, "a.py:3"), (inner, "a.py:3"), (&renamed, "a.py:2")] {
        assert_new(&[("a.py", USE)], &[("a.py", after)], &[line]);
    }
    assert_new(
        &[("a.py", USE), ("b.py", "x = 1\n")],
        &[("a.py", "from b import title\n"), ("b.py", USE)],
        &["b.py:2"],
    );
}

#[test]
fn a_second_copy_of_a_function_makes_both_new() {
    // Nothing says which one was there.
    let twice = USE.repeat(2);
    assert_new(&[("a.py", USE)], &[("a.py", &twice)], &["a.py:2", "a.py:4"]);
}

#[test]
fn a_renamed_file_has_to_be_recorded_again() {
    let folder = repository(&[("a.py", USE)]);
    let folder = folder.path();
    record(folder);
    git(folder, &["mv", "a.py", "b.py"]);
    let outcome = run(folder, &["check"]);
    assert_eq!(places(&outcome), ["b.py:2"]);
    assert!(
        outcome.err.contains("1 recorded violation is gone"),
        "{}",
        outcome.err
    );
    assert!(outcome.err.contains("--allow-more"), "{}", outcome.err);
    // Those that were there before the change are not recorded either.
    let outcome = run(folder, &["check", "--since", "main"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(outcome.err.contains("--allow-more"), "{}", outcome.err);

    let refused = run(folder, &["baseline"]);
    assert_eq!(refused.code, 2, "{}", refused.out);
    assert!(refused.err.contains("  b.py: "), "{}", refused.err);
    let allowed = run(folder, &["baseline", "--allow-more", "local/dynamic"]);
    assert_eq!(allowed.code, 0, "{}", allowed.err);
    let outcome = run(folder, &["check", "--exact-baseline"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
}

#[test]
fn a_module_that_becomes_a_package_keeps_what_stays_in_it() {
    let rest = "def size(row):\n    return getattr(row, 'size')\n";
    let more = "# What a row has.\n".repeat(20);
    let folder = repository(&[("rows.py", &format!("{more}{rest}{USE}"))]);
    let folder = folder.path();
    fs::create_dir(folder.join("rows")).unwrap();
    git(folder, &["mv", "rows.py", "rows/__init__.py"]);
    assert_eq!(new_since_main(folder), [""; 0]);
    // One function goes on to a file of its own.
    let kept = format!("from .titles import title\n{more}{rest}");
    write(folder, "rows/__init__.py", kept);
    write(folder, "rows/titles.py", USE);
    git(folder, &["add", "-A"]);
    assert_eq!(new_since_main(folder), ["rows/titles.py:2"]);
}

#[test]
fn a_package_that_moves_into_src_is_still_the_same_package() {
    let folder = repository(&[
        ("guardlint.toml", &bans(&["shop.stock.load"])),
        ("shop/__init__.py", ""),
        ("shop/stock.py", "def load(): ...\n"),
        ("run.py", "from shop.stock import load\nload()\n"),
    ]);
    let folder = folder.path();
    fs::create_dir(folder.join("src")).unwrap();
    git(folder, &["mv", "shop", "src/shop"]);
    assert_eq!(places(&run(folder, &["check"])), ["run.py:2"]);
    assert_eq!(new_since_main(folder), [""; 0]);
}

#[test]
fn a_record_with_the_marks_of_a_merge_is_for_a_person() {
    let folder = repository(&[("a.py", USE)]);
    let folder = folder.path();
    let marks = "{\n<<<<<<< HEAD\n  \"violations\": {}\n=======\n>>>>>>> other\n}\n";
    write(folder, "guardlint-baseline.json", marks);
    for arguments in [&["check"][..], &["check", "--since", "main"], &["baseline"]] {
        let outcome = run(folder, arguments);
        assert_eq!(outcome.code, 2, "{arguments:?}: {}", outcome.out);
        assert!(
            outcome.err.contains("guardlint-baseline.json"),
            "{}",
            outcome.err
        );
    }
    assert_eq!(
        fs::read_to_string(folder.join("guardlint-baseline.json")).unwrap(),
        marks
    );
    let (code, err) = hook(folder, &json!({"tool_input": {"file_path": "a.py"}}));
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("guardlint-baseline.json"), "{err}");
}

#[test]
fn an_agent_hears_about_marks_of_a_merge_that_it_left_in_a_file() {
    let folder = repository(&[("a.py", USE)]);
    let folder = folder.path();
    git(folder, &["checkout", "-q", "-b", "other"]);
    write(folder, "a.py", USE.replace("title')", "name')"));
    commit(folder);
    git(folder, &["checkout", "-q", "main"]);
    write(folder, "a.py", USE.replace("title')", "label')"));
    commit(folder);
    // It fails, because both sides changed the same line.
    let merge = Command::new("git")
        .args(PERSON)
        .args(["merge", "-q", "other"])
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", folder.join("none"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let (code, err) = hook_after_command(folder);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("a.py:2:1: guardlint/syntax-error"), "{err}");
    // Solved with what `main` has already, or with what the other side brings.
    write(folder, "a.py", USE.replace("title')", "label')"));
    assert_eq!(new_since_main(folder), [""; 0]);
    write(folder, "a.py", USE.replace("title')", "name')"));
    assert_eq!(new_since_main(folder), ["a.py:2"]);
}

#[test]
fn what_is_on_disk_counts_and_not_what_is_staged() {
    let folder = repository(&[("a.py", "x = 1\n")]);
    let folder = folder.path();
    write(folder, "a.py", USE);
    git(folder, &["add", "a.py"]);
    write(folder, "a.py", "x = 2\n");
    assert_eq!(new_since_main(folder), [""; 0]);
    assert_eq!(hook_after_command(folder), (0, String::new()));
    // Back to what is staged.
    git(folder, &["checkout", "-q", "--", "a.py"]);
    assert_eq!(new_since_main(folder), ["a.py:2"]);
    assert_eq!(hook_after_command(folder).0, 2);
}

#[test]
fn work_that_is_put_aside_and_taken_back_is_told_again() {
    let folder = repository(&[("a.py", "x = 1\n")]);
    let folder = folder.path();
    write(folder, "a.py", USE);
    assert_eq!(hook_after_command(folder).0, 2);
    git(folder, &[&PERSON[..], &["stash", "-q"]].concat());
    assert_eq!(hook_after_command(folder).0, 0);
    git(folder, &["stash", "pop", "-q"]);
    let (code, err) = hook_after_command(folder);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("a.py:2:12: local/dynamic"), "{err}");
    commit(folder);
    assert_eq!(hook_after_command(folder), (0, String::new()));
}

#[test]
fn an_agent_hears_about_a_file_that_a_command_renamed_or_a_merge_brought() {
    let folder = repository(&[("a.py", USE)]);
    let folder = folder.path();
    git(folder, &["checkout", "-q", "-b", "other"]);
    write(folder, "b.py", USE);
    commit(folder);
    git(folder, &["checkout", "-q", "main"]);
    assert_eq!(hook_after_command(folder), (0, String::new()));
    let merge = ["merge", "-q", "--no-commit", "--no-ff", "other"];
    git(folder, &[&PERSON[..], &merge].concat());
    let (code, err) = hook_after_command(folder);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("b.py:2:"), "{err}");
    commit(folder);
    git(folder, &["mv", "a.py", "c.py"]);
    let (code, err) = hook_after_command(folder);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("c.py:2:"), "{err}");
    assert!(err.ends_with("1 problem in 1 file\n"), "{err}");
}

#[test]
fn a_notebook_can_get_other_cells_and_outputs() {
    let config = format!("include = [\"n.ipynb\"]\n{BAN}");
    let cells = ["import rows", USE, "getattr(rows, 'all')"];
    let folder = repository(&[
        ("guardlint.toml", &config),
        ("n.ipynb", &notebook(&cells, "1\n")),
    ]);
    let folder = folder.path();
    record(folder);
    let more = [
        "import rows",
        "%time rows.load()",
        "getattr(rows,  \"all\")",
        USE,
        "x = 1",
    ];
    write(folder, "n.ipynb", notebook(&more, "2\n3\n"));
    let outcome = run(folder, &["check", "--exact-baseline"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    fs::remove_file(folder.join("guardlint-baseline.json")).unwrap();
    assert_eq!(new_since_main(folder), [""; 0]);
    // The third cell now does something else.
    let changed = ["import rows", USE, "getattr(rows, 'some')"];
    write(folder, "n.ipynb", notebook(&changed, "1\n"));
    assert_eq!(new_since_main(folder), ["n.ipynb:4"]);
}

#[test]
fn an_agent_hears_about_the_notebook_that_it_edited() {
    let folder = repository(&[("n.ipynb", &notebook(&["x = 1"], ""))]);
    let folder = folder.path();
    let edit = |cells: &[&str]| {
        write(folder, "n.ipynb", notebook(cells, ""));
        let path = folder.join("n.ipynb");
        hook(
            folder,
            &json!({"tool_name": "NotebookEdit", "tool_input": {"notebook_path": path}}),
        )
    };
    let (code, err) = edit(&["!ls\nx = 1", "getattr(x, 'real')"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("n.ipynb:3:1: local/dynamic"), "{err}");
    assert_eq!(edit(&["!ls\nx = 1", "x.real"]), (0, String::new()));
}

#[test]
fn other_line_endings_do_not_make_old_code_new() {
    // Also where a line ends inside a string, and in a text rule that asks for the end of a line.
    let config = format!(
        "{BAN}[[text]]\nid = \"end\"\nregex = \"later$\"\nmessage = \"No.\"\n\
         [[text]]\nid = \"both\"\nin = \"strings\"\nregex = \"one\\\\s+two\"\nmessage = \"No.\"\n"
    );
    let code = "x = 1  # later\ny = getattr(\n    x,\n    'real',\n)\nz = '''one\ntwo'''\n";
    let folder = repository(&[("guardlint.toml", &config), ("a.py", code)]);
    let folder = folder.path();
    let lines = ["a.py:1", "a.py:2", "a.py:6"];
    assert_eq!(places(&run(folder, &["check"])), lines);
    record(folder);
    for ending in ["\r\n", "\r"] {
        let code = code.replace('\n', ending);
        write(folder, "a.py", &code);
        let outcome = run(folder, &["check", "--exact-baseline"]);
        assert_eq!(outcome.code, 0, "{ending:?} {}{}", outcome.out, outcome.err);
        let more = format!("{code}getattr(z, 'real'){ending}");
        write(folder, "a.py", more);
        assert_eq!(places(&run(folder, &["check"])), ["a.py:8"], "{ending:?}");
    }
}

#[test]
fn a_file_that_is_saved_in_another_encoding_has_the_same_code() {
    let folder = repository(&[]);
    let folder = folder.path();
    let latin = b"# coding: latin-1\ngetattr(x, '\xe9')\n";
    write(folder, "a.py", latin);
    commit(folder);
    write(folder, "a.py", "# coding: utf-8\ngetattr(x, '\u{e9}')\n");
    assert_eq!(new_since_main(folder), [""; 0]);
    write(
        folder,
        "a.py",
        [latin, &b"getattr(x, '\xe8')\n"[..]].concat(),
    );
    assert_eq!(new_since_main(folder), ["a.py:3"]);
}

#[test]
fn a_page_break_between_functions_is_not_a_line() {
    let code = format!("x = 1\n\x0c\n{USE}\n\x0cclass A:\n    y = getattr(x, 'y')\n");
    let folder = repository(&[("a.py", &code)]);
    let folder = folder.path();
    assert_eq!(places(&run(folder, &["check"])), ["a.py:4", "a.py:7"]);
    record(folder);
    write(folder, "a.py", code.replace('\x0c', ""));
    let outcome = run(folder, &["check", "--exact-baseline"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
}

#[test]
fn a_file_with_nothing_in_it_is_a_file_without_problems() {
    let folder = repository(&[
        ("empty.py", ""),
        ("mark.py", "\u{feff}"),
        ("blank.py", "\n \n\n"),
        ("comment.py", "# Nothing yet"),
        ("a.py", USE),
    ]);
    let folder = folder.path();
    record(folder);
    // Emptied, as is common for an `__init__.py`.
    write(folder, "a.py", "");
    let outcome = run(folder, &["check"]);
    assert_eq!(outcome.out, "0 problems in 5 files\n");
    assert!(outcome.err.contains("is gone"), "{}", outcome.err);
    assert_eq!(run(folder, &["baseline"]).code, 0);
    assert_eq!(run(folder, &["check"]).err, "");
}

#[test]
fn a_very_long_line_is_one_line() {
    let table = |last: &str| format!("x = [{}getattr(1, '{last}')]\n", "1, ".repeat(100_000));
    let folder = repository(&[("a.py", &table("a"))]);
    let folder = folder.path();
    let outcome = run(folder, &["check"]);
    assert!(
        outcome.out.starts_with("a.py:1:300006: "),
        "{:.300}",
        outcome.out
    );
    record(folder);
    let saved = fs::read_to_string(folder.join("guardlint-baseline.json")).unwrap();
    assert!(saved.len() < 500, "{} bytes", saved.len());
    write(folder, "a.py", format!("import os\n{}", table("a")));
    assert_eq!(run(folder, &["check"]).code, 0);
    write(folder, "a.py", table("b"));
    assert_eq!(run(folder, &["check"]).code, 1);
}

#[test]
fn bytes_that_are_no_code_are_reported_for_that_file_only() {
    let folder = repository(&[("good.py", USE), ("zero.py", "x = 1\0\n")]);
    let folder = folder.path();
    // As a Windows editor or a redirect in PowerShell may save it.
    let wide: Vec<u8> = "\u{feff}x = 1\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    write(folder, "wide.py", wide);
    let outcome = run(folder, &["check"]);
    assert_eq!(places(&outcome), ["good.py:2", "wide.py:1", "zero.py:1"]);
    for line in ["wide.py:1:1: guardlint/", "zero.py:1:1: guardlint/"] {
        assert!(outcome.out.contains(line), "{}", outcome.out);
    }
}

#[test]
fn a_notebook_that_does_not_say_its_language_is_for_python() {
    let folder = repository(&[]);
    let folder = folder.path();
    let check = |details: &Value| {
        let text = notebook(&["getattr(x, 'real')"], "");
        let mut content: Value = serde_json::from_str(&text).unwrap();
        content["metadata"] = details.clone();
        write(folder, "n.ipynb", content.to_string());
        run(folder, &["check", "n.ipynb"])
    };
    for details in [
        json!({}),
        json!({"kernelspec": {"name": "python3", "display_name": "Python 3"}}),
        json!({"kernelspec": {"name": "x", "display_name": "x", "language": ""}}),
        json!({"language_info": {"name": "ipython"}}),
        json!({"language_info": {"name": "pyspark"}}),
        json!({"kernelspec": {"name": "x", "display_name": "x", "language": "R"},
               "language_info": {"name": "python"}}),
    ] {
        let outcome = check(&details);
        assert_eq!(places(&outcome), ["n.ipynb:1"], "{details}");
        assert_eq!(outcome.err, "", "{details}");
    }
    let outcome = check(&json!({"language_info": {"name": "julia"}}));
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(
        outcome.err.contains("n.ipynb was not checked") && outcome.err.contains("julia"),
        "{}",
        outcome.err
    );
    let outcome = check(&json!({"language_info": {"name": "R\u{1b}[2K"}}));
    assert!(!outcome.err.contains('\u{1b}'), "{:?}", outcome.err);
    let input = json!({"tool_input": {"notebook_path": "n.ipynb"}});
    assert_eq!(hook(folder, &input), (0, String::new()));
}

#[test]
fn a_notebook_that_cannot_be_read_gets_advice_for_a_notebook() {
    let old = json!({"nbformat": 3, "nbformat_minor": 0, "metadata": {}, "worksheets": []});
    let folder = repository(&[
        ("old.ipynb", &old.to_string()),
        ("cut.ipynb", "{\"cells\": ["),
    ]);
    for name in ["old.ipynb", "cut.ipynb"] {
        let outcome = run(folder.path(), &["check", name]);
        assert_eq!(places(&outcome), [format!("{name}:1")]);
        assert!(outcome.out.contains("in Jupyter"), "{}", outcome.out);
        assert!(!outcome.out.contains("UTF-8"), "{}", outcome.out);
    }
}

#[test]
fn the_record_can_shrink_once_every_file_can_be_checked() {
    let folder = repository(&[("a.py", USE)]);
    let folder = folder.path();
    record(folder);
    write(folder, "a.py", "x = 1\n");
    write(folder, "d.py", "x = (\n");
    let outcome = run(folder, &["check"]);
    assert!(
        outcome.err.contains("once every file can be checked"),
        "{}",
        outcome.err
    );
    assert_eq!(run(folder, &["baseline"]).code, 2);
    // An exception that nothing needs does not stand in the way.
    let unused = "x = 1  # guardlint: ignore[local/dynamic] it was needed\n";
    write(folder, "d.py", unused);
    let outcome = run(folder, &["check"]);
    assert_eq!(places(&outcome), ["d.py:1"]);
    assert!(
        outcome.err.contains("gone. Run `guardlint baseline`"),
        "{}",
        outcome.err
    );
    assert_eq!(run(folder, &["baseline"]).code, 0);
}
