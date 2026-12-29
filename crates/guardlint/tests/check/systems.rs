//! What Linux, macOS and Windows do differently: line endings, names of files, and links.

use std::fs;
use std::path::Path;

use super::hook::{COMMAND, commit, edit, hook};
use super::{BAN, PLUGIN, git, project, run};

const SETTINGS: &str = r#"
include = ["src"]
select = ["exceptions/no-silent-fallback", "comments"]
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
[[pattern]]
id = "empty"
match = """
if $X:
    pass
"""
message = "Write it."
[[text]]
id = "end"
regex = "end$"
message = "No."
[python-plugins]
paths = ["lint"]
"#;

const SOURCE: &str = r#""""About this.

This was changed to be faster.
"""
x = getattr(
    1,
    "a",
)
y = getattr(1, "a")  # guardlint: ignore[local/dynamic] a reason
# guardlint: ignore[local/dynamic] another reason
z = getattr(
    1, "a"
)
if x:
    pass
try:
    x = 1
except ValueError:
    x = None
text = """
the end
"""
"#;

fn with_windows_line_endings(text: &str) -> String {
    text.replace('\n', "\r\n")
}

#[test]
fn windows_line_endings_change_nothing() {
    let rule = PLUGIN.replace(
        "CODE",
        "yield from ((n, repr(line)) for n, line in enumerate(file.lines, 1) if 'x' in line)",
    );
    let unix = project(&[
        ("guardlint.toml", SETTINGS),
        ("lint/a.py", &rule),
        ("src/a.py", SOURCE),
    ]);
    let windows = project(&[
        ("guardlint.toml", &with_windows_line_endings(SETTINGS)),
        ("lint/a.py", &with_windows_line_endings(&rule)),
        ("src/a.py", &with_windows_line_endings(SOURCE)),
    ]);
    let expected = run(unix.path(), &["check"]);
    for rule in [
        "src/a.py:5:5: local/dynamic",
        "src/a.py:14:1: local/empty",
        "src/a.py:18:1: exceptions/no-silent-fallback",
        "src/a.py:21:5: local/end",
        "comments/",
        "python/noisy",
    ] {
        assert!(expected.out.contains(rule), "{rule}: {}", expected.out);
    }
    let found = run(windows.path(), &["check"]);
    assert_eq!(found.out, expected.out);
    assert_eq!(found.err, expected.err);

    // Git can change the line endings when it checks files out, so a record has to hold for both.
    let record = "guardlint-baseline.json";
    for (from, to) in [(&unix, &windows), (&windows, &unix)] {
        let outcome = run(from.path(), &["baseline", "--allow-more"]);
        assert_eq!(outcome.code, 0, "{}", outcome.err);
        let text = fs::read_to_string(from.path().join(record)).unwrap();
        fs::write(to.path().join(record), with_windows_line_endings(&text)).unwrap();
        let outcome = run(to.path(), &["check", "--exact-baseline"]);
        assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
        fs::remove_file(from.path().join(record)).unwrap();
        fs::remove_file(to.path().join(record)).unwrap();
    }
}

#[test]
fn line_endings_that_git_changes_are_not_new_code() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", "x = 1\ngetattr(\n    1, 'a'\n)\n"),
    ]);
    commit(folder.path());
    git(folder.path(), &["config", "core.autocrlf", "true"]);
    fs::remove_file(folder.path().join("a.py")).unwrap();
    git(folder.path(), &["checkout", "a.py"]);
    let text = fs::read_to_string(folder.path().join("a.py")).unwrap();
    assert!(text.contains("\r\n"), "{text:?}");
    let outcome = run(folder.path(), &["check", "--since", "HEAD"]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    assert_eq!(hook(folder.path(), None, COMMAND), (0, String::new()));

    let text = text + "getattr(1, 'new')\r\n";
    fs::write(folder.path().join("a.py"), text).unwrap();
    let outcome = run(folder.path(), &["check", "--since", "HEAD"]);
    assert!(outcome.out.contains("a.py:5:1"), "{}", outcome.out);
    assert!(outcome.out.contains("1 problem in"), "{}", outcome.out);
}

#[test]
fn folders_and_files_may_have_spaces_and_accents() {
    // The last one has the accent as a letter of its own, as macOS used to write it.
    for name in ["my project", "projet été", "projet e\u{301}te\u{301}"] {
        // One for each, because macOS takes the last two for the same name.
        let folder = project(&[]);
        let inside = folder.path().join(name);
        let file = format!("{name}.py");
        for (path, text) in [
            (
                "guardlint.toml",
                format!("{BAN}[python-plugins]\npaths = ['my lint']\n"),
            ),
            ("my lint/a rule.py", PLUGIN.replace("CODE", "yield 1, 'x'")),
            (&file, "x = 1\n".to_string()),
        ] {
            let path = inside.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        commit(&inside);
        let path = inside.join(&file);
        fs::write(&path, "getattr(1, 'a')\n").unwrap();
        // Without the name, since git on macOS may give it in the other form.
        let expected = ".py:1:1: local/dynamic";
        let checked = run(&inside, &["check"]);
        assert!(checked.out.contains(expected), "{}", checked.err);
        assert!(checked.out.contains(".py:1:1: python/noisy"));
        let since = run(&inside, &["check", "--since", "HEAD", "--select", "local"]);
        assert!(since.out.contains(expected), "{}", since.err);
        for input in [COMMAND, &edit(&path)] {
            let (code, err) = hook(&inside, Some(&inside), input);
            assert_eq!(code, 2, "{err}");
            assert!(err.contains(expected), "{err}");
        }
    }
}

/// Only Linux file systems keep such names.
#[cfg(target_os = "linux")]
#[test]
fn a_path_that_is_not_unicode_comes_with_advice_about_the_path() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    for (name, pattern) in [
        (&b"caf\xe9.py"[..], "caf*.py"),
        (b"caf\xe9/a.py", "caf*/a.py"),
    ] {
        let folder = project(&[("ok.py", "x = 1\n")]);
        let path = folder.path().join(OsStr::from_bytes(name));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x = 1\n").unwrap();
        let outcome = run(folder.path(), &["check"]);
        assert_eq!(outcome.code, 1, "{}", outcome.err);
        assert!(
            outcome.out.contains("Rename the file or folder"),
            "{}",
            outcome.out
        );
        assert!(
            !outcome.out.contains("Save the file as UTF-8"),
            "{}",
            outcome.out
        );
        assert_eq!(run(folder.path(), &["baseline"]).code, 2);

        // What the advice says to do works.
        let settings = format!("exclude = ['{pattern}']\n");
        fs::write(folder.path().join("guardlint.toml"), settings).unwrap();
        for command in ["check", "baseline"] {
            let outcome = run(folder.path(), &[command]);
            assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
        }
    }
}

/// On most Macs and on Windows, `Src` and `src` are the same folder.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_hook_finds_the_project_however_its_name_is_written() {
    let folder = project(&[
        ("Project/guardlint.toml", BAN),
        ("Project/Src/a.py", "getattr(1, 'a')\n"),
    ]);
    let (one, other) = (folder.path().join("Project"), folder.path().join("project"));
    for in_git in [false, true] {
        if in_git {
            commit(&one);
        }
        for (project, file) in [(&one, &other), (&other, &one)] {
            for name in ["src/a.py", "SRC/A.py"] {
                let (code, err) = hook(&one, Some(project), &edit(&file.join(name)));
                assert_eq!(code, 2, "{name} {in_git}: {err}");
                assert!(err.contains("local/dynamic"), "{err}");
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn paths_may_be_written_with_either_slash() {
    let settings = format!("exclude = ['src/old']\n{BAN}");
    let folder = project(&[
        ("guardlint.toml", &settings),
        ("src/a.py", "getattr(1, 'a')\n"),
        ("src/old/b.py", "getattr(1, 'a')\n"),
    ]);
    for path in ["src/a.py", r"src\a.py", r".\src", r"src\old\..\a.py"] {
        let outcome = run(folder.path(), &["check", path]);
        assert!(
            outcome.out.starts_with("src/a.py:1:1: ")
                && outcome.out.contains("1 problem in 1 file"),
            "{path}: {}{}",
            outcome.out,
            outcome.err
        );
    }
    let outcome = run(folder.path(), &["check", r"src\old\b.py"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);

    // Git Bash and some tools write whole paths like this too.
    let slashes = folder.path().to_str().unwrap().replace('\\', "/");
    let slashes = Path::new(&slashes);
    for project in [folder.path(), slashes] {
        for start in [folder.path(), slashes] {
            let input = edit(&start.join("src/a.py"));
            let (code, err) = hook(folder.path(), Some(project), &input);
            assert_eq!(code, 2, "{err}");
            assert!(err.contains("\nsrc/a.py:1:1: local/dynamic"), "{err}");
        }
    }
}

/// Windows lets everyone make these, unlike symbolic links.
#[cfg(windows)]
#[test]
fn a_junction_is_skipped_like_any_link() {
    let folder = project(&[
        ("guardlint.toml", BAN),
        ("a.py", "getattr(1, 'a')\n"),
        ("sub/b.py", "x = 1\n"),
    ]);
    // Back to the project, so that following it would never end.
    let done = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J", r"sub\back"])
        .arg(folder.path())
        .current_dir(folder.path())
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.out.ends_with("1 problem in 2 files\n"),
        "{}{}",
        outcome.out,
        outcome.err
    );
}

/// Makes `link` lead to the folder `to`. Windows lets everyone make a junction, unlike a symbolic link.
fn link_folder(to: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).unwrap();
    #[cfg(windows)]
    {
        // It takes a `/` in a path for the start of an option. The parts of a path are joined with `\`.
        let plain = |path: &Path| path.components().collect::<std::path::PathBuf>();
        let mut make = std::process::Command::new("cmd");
        make.args(["/C", "mklink", "/J"])
            .args([plain(link), plain(to)]);
        let done = make.output().unwrap();
        assert!(done.status.success(), "{done:?}");
    }
}

/// With `--config`, the root is written as in there, and the files as they were named.
#[test]
fn files_can_be_named_through_a_link_to_the_project() {
    let folder = project(&[
        ("real/src/app/__init__.py", ""),
        ("real/src/app/model/__init__.py", ""),
        ("real/src/app/model/page.py", ""),
        ("real/src/app/view/__init__.py", ""),
        ("real/src/app/view/old.py", "getattr(1, 'a')\n"),
        ("real/src/app/view/tool.py", "getattr(1, 'a')\n"),
        ("real/src/app/view/window.py", "import app.model.page\n"),
    ]);
    let (real, link) = (folder.path().join("real"), folder.path().join("link"));
    link_folder(&real, &link);
    let src = link.join("src");
    let settings = "exclude = ['src/app/view/old.py']\n\
                    [[layer]]\nid = 'model'\npaths = ['src/app/model']\nmay-import = []\n\
                    [[layer]]\nid = 'view'\npaths = ['src/app/view']\nmay-import = []\n\
                    [rules.'local/dynamic']\nallow-in = ['src/app/view/tool.py']\n";
    let includes = [
        String::new(),
        "include = ['src']\n".to_string(),
        format!("include = ['{}']\n", src.display()),
    ];
    let view = Path::new("src/app/view");
    let named = [
        vec![view.join("window.py")],
        vec![
            view.join("old.py"),
            view.join("tool.py"),
            view.join("window.py"),
        ],
        vec![view.to_path_buf()],
        vec![Path::new("src").to_path_buf()],
        vec![Path::new("").to_path_buf()],
    ];
    for include in includes {
        fs::write(
            real.join("guardlint.toml"),
            format!("{include}{settings}{BAN}").replace("select = []\n", ""),
        )
        .unwrap();
        for paths in &named {
            // The settings and the files, by either way.
            for (config, through) in [(&real, &link), (&link, &real), (&link, &link)] {
                let config = config.join("guardlint.toml");
                let mut args = vec!["check", "--select", "local", "--config"];
                args.push(config.to_str().unwrap());
                let paths: Vec<_> = paths.iter().map(|path| through.join(path)).collect();
                args.extend(paths.iter().map(|path| path.to_str().unwrap()));
                let outcome = run(&real, &args);
                assert!(
                    outcome.out.starts_with("src/app/view/window.py:1:8: ")
                        && outcome.out.contains("\n1 problem in ")
                        && outcome.err.is_empty(),
                    "{args:?} {include}: {}{}",
                    outcome.out,
                    outcome.err
                );
            }
        }
    }

    // The record and the older version have the paths in the project.
    commit(folder.path());
    let file = link.join("src/app/view/window.py");
    let check = [
        "check",
        "--config",
        "guardlint.toml",
        file.to_str().unwrap(),
    ];
    let outcome = run(&real, &[&check[..], &["--since", "HEAD"]].concat());
    assert!(
        outcome.out.contains("0 problems in 1 file, and 1 not new"),
        "{}{}",
        outcome.out,
        outcome.err
    );
    let outcome = run(&real, &["baseline", "--allow-more"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    let outcome = run(&real, &check);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
}

/// Only the way to the project is another one. What links inside it lead to stays a file of its own.
#[test]
fn links_inside_the_project_keep_their_names_through_a_link() {
    let folder = project(&[
        ("real/guardlint.toml", &format!("include = ['src']\n{BAN}")),
        ("real/src/a.py", "getattr(1, 'a')\n"),
        ("outside/b.py", "getattr(1, 'a')\n"),
    ]);
    let (real, link) = (folder.path().join("real"), folder.path().join("link"));
    link_folder(&real, &link);
    link_folder(&folder.path().join("outside"), &real.join("src/out"));
    link_folder(&real, &real.join("src/back"));
    for name in ["src/out/b.py", "src/back/src/a.py"] {
        for start in [&real, &link] {
            let file = start.join(name);
            let args = [
                "check",
                "--config",
                "guardlint.toml",
                file.to_str().unwrap(),
            ];
            let outcome = run(&real, &args);
            assert!(
                outcome.out.starts_with(&format!("{name}:1:1: ")),
                "{args:?}: {}{}",
                outcome.out,
                outcome.err
            );
        }
    }
    let outside = folder.path().join("outside/b.py");
    let args = [
        "check",
        "--config",
        "guardlint.toml",
        outside.to_str().unwrap(),
    ];
    let outcome = run(&real, &args);
    assert!(
        outcome.err.contains("1 file was named but not checked"),
        "{}{}",
        outcome.out,
        outcome.err
    );
    // An error has the path as it was named.
    let missing = link.join("src").join("missing.py");
    let missing = missing.to_str().unwrap();
    let outcome = run(&real, &["check", "--config", "guardlint.toml", missing]);
    assert!(
        outcome
            .err
            .contains(&format!("no such file or folder: {missing}")),
        "{}",
        outcome.err
    );
}

/// A project is often reached through a link, as in `/var` on macOS, which leads to `/private/var`.
#[cfg(unix)]
#[test]
fn settings_can_name_the_project_through_a_link() {
    let folder = project(&[
        ("real/src/app/__init__.py", ""),
        ("real/src/app/model/__init__.py", ""),
        ("real/src/app/model/page.py", ""),
        ("real/src/app/view/__init__.py", ""),
        ("real/src/app/view/window.py", "import app.model.page\n"),
    ]);
    std::os::unix::fs::symlink("real", folder.path().join("link")).unwrap();
    let real = folder.path().canonicalize().unwrap().join("real");
    let link = folder.path().join("link/src");
    let link = link.display();
    let layers = |view: &str| {
        format!(
            "select = []\n[[layer]]\nid = 'model'\npaths = ['src/app/model']\nmay-import = []\n\
             [[layer]]\nid = 'view'\npaths = ['{view}']\nmay-import = []\n"
        )
    };
    for config in [
        layers(&format!("{link}/app/view")),
        format!("src = ['{link}']\n{}", layers("src/app/view")),
    ] {
        fs::write(real.join("guardlint.toml"), &config).unwrap();
        // Naming the file is what pre-commit does.
        for args in [&["check"][..], &["check", "src/app/view/window.py"]] {
            let outcome = run(&real, args);
            assert!(
                outcome.out.contains("1 problem in"),
                "{args:?} {config}: {}{}",
                outcome.out,
                outcome.err
            );
        }
    }
}
