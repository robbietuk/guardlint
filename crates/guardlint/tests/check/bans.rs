//! Bans on names, methods and modules: which uses are found, and which look-alikes are not.

use std::time::Instant;

use serde_json::Value;

use super::{BAN, Command, bans, check_marks_among, findings, marked_lines, project, run};

#[test]
fn a_ban_follows_the_name_through_aliases_but_not_look_alikes() {
    let source = r#"import builtins
from builtins import getattr as g
class Box:
    def getattr(self, name): return name
getattr(1, "a")
builtins.getattr(1, "a")
g(1, "a")
look = getattr
Box().getattr("a")
"getattr(1)"
def inner():
    def getattr(a, b): return b
    return getattr(1, 2)
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN), ("a.py", source)]),
        [
            "5 local/dynamic",
            "6 local/dynamic",
            "7 local/dynamic",
            "8 local/dynamic"
        ]
    );
}

#[test]
fn a_ban_follows_a_name_re_exported_under_another_name() {
    assert_eq!(
        findings(&[
            ("guardlint.toml", BAN),
            ("compat.py", "from builtins import getattr as read\n"),
            ("a.py", "from compat import read\nread(1, 'a')\n"),
        ]),
        ["2 local/dynamic"]
    );
}

#[test]
fn a_ban_follows_imports_through_several_files() {
    // guardlint skips the files whose imports can't lead to the banned name, going by their text.
    let one: [&str; 8] = [
        "from builtins import getattr as read\n",
        "from builtins import len, getattr as read; x = 1\n",
        "from builtins import (\n    len,  # not ) the end\n    getattr as read,\n)\n",
        "from builtins import \\\n    getattr \\\n    as read\n",
        "from builtins import(getattr as read)\r\n",
        "try:\n    from missing import read\nexcept ImportError:\n    from builtins import getattr as read\n",
        "from .two import *\n",
        "from .two import read as read\n",
    ];
    for source in one {
        let found = findings(&[
            ("guardlint.toml", BAN),
            ("pkg/__init__.py", "from .one import read as look\n"),
            ("pkg/one.py", source),
            ("pkg/two.py", "from builtins import getattr as read\n"),
            ("a.py", "from pkg import look\nlook(1, 'a')\n"),
        ]);
        assert_eq!(found, ["2 local/dynamic"], "{source}");
    }
}

#[test]
fn a_ban_holds_for_a_name_that_was_assigned_the_same_function() {
    // The type stubs say `open = builtins.open` in `io`, and `error = OSError` in `socket`.
    let source = r#"import _io
import io
import io as files
from io import open
from io import open as look
open("x")  # bad
look("x")  # bad
io.open("x")  # bad
_io.open("x")  # bad
files.open("x")  # bad
read = io.open  # bad
io.open_code("x")
io.StringIO().read()
class Shop:
    def open(self): ...
Shop().open()
"#;
    check_marks_among("builtins.open", &[], source);
    let source = "import _io\ndef f(x: _io.BlockingIOError): ...  # bad\n";
    check_marks_among("builtins.BlockingIOError", &[], source);
    let source = r"import _io
from socket import error, timeout
from os import error as other
def f(x: other): ...  # bad
def g(x: 'other', y: 'timeout'): ...  # bad
def i(x: _io.BlockingIOError | None): ...
def h():
    raise error  # bad
    raise error('This never runs')  # bad
raise timeout
";
    check_marks_among("builtins.OSError", &[], source);
}

#[test]
fn a_ban_holds_for_a_name_that_a_module_of_the_project_assigned() {
    let compat = r"import codecs, builtins
if codecs:
    open = first = builtins.open  # the plain one
fetch = open
typed: object = builtins.open
Other = codecs.open
";
    let source = r#"import compat
import passed
from compat import fetch, first, typed, Other
from passed import get
compat.open("x")  # bad
passed.open("x")  # bad
fetch("x")  # bad
first("x")  # bad
typed("x")  # bad
get("x")  # bad
Other("x")
def f():
    from passed import open
    open("x")  # bad
"#;
    let passed = "from compat import *
from compat import fetch as get
";
    let library = [("compat.py", compat), ("passed.py", passed)];
    check_marks_among("builtins.open", &library, source);
    let source = "from passed import *
first('x')  # bad
Other('x')
";
    check_marks_among("builtins.open", &library, source);
}

#[test]
fn a_ban_holds_for_an_attribute_of_a_module_with_another_name() {
    let source = r#"import socket
import socket as net
import compat, package.inner
from package import inner, compat as passed
import package.inner as deep
try:
    socket.error  # bad
except (socket.error, ValueError):  # bad
    raise net.error("x")  # bad
def f(x: socket.error): ...  # bad
def f(x: "net.error | None", y: "socket.timeout"): ...  # bad
class Mine(socket.error): ...  # bad
raise compat.Failure  # bad
raise compat.Again  # bad
raise compat.Failure.errno  # bad
raise package.inner.Failure  # bad
raise inner.Failure  # bad
raise deep.Failure  # bad
raise passed.Failure  # bad
raise compat.Other
raise compat.Late
raise socket.timeout
compat.Failure = ValueError
def g(socket, compat):
    raise socket.error
def h():
    compat = ValueError
    raise compat.Failure
def i():
    raise ValueError
    raise socket.error  # bad
    raise compat.Other
def j(socket):
    raise ValueError
    raise socket.error
"#;
    let compat = "Failure = OSError
from builtins import OSError as Again
Other = ValueError
Late = OSError
Late = ValueError
";
    let library = [
        ("compat.py", compat),
        ("package/__init__.py", ""),
        ("package/inner.py", "from compat import Failure\n"),
        ("package/compat.py", "from .inner import *\n"),
    ];
    check_marks_among("builtins.OSError", &library, source);
    let source = "from package import *
raise inner.Failure  # bad
raise inner.Other
";
    let library = [
        ("package/__init__.py", "from . import inner\n"),
        ("package/inner.py", "Failure = OSError\nOther = KeyError\n"),
    ];
    check_marks_among("builtins.OSError", &library, source);
}

#[test]
fn an_exception_where_a_module_renames_the_target_does_not_cover_the_uses() {
    let compat = "fetch = getattr  # guardlint: ignore[local/dynamic] the only place for it\n";
    let source = "import compat
from compat import fetch
compat.fetch(1, 'a')
fetch(1, 'a')
";
    assert_eq!(
        findings(&[
            ("guardlint.toml", BAN),
            ("compat.py", compat),
            ("a.py", source),
        ]),
        ["3 local/dynamic", "4 local/dynamic"]
    );
}

#[test]
fn a_name_in_a_module_that_was_assigned_something_else_is_not_the_banned_one() {
    let compat = r"import builtins, codecs
def make(): ...
open = codecs.open
fetch = make
write = builtins.open
write = make
read = builtins.open
def read(): ...
look = builtins.open
from starred import *
";
    let source = r#"import io
import compat
from compat import fetch, look, open as other, read, write
compat.open("x")
read("x")
write("x")
other("x")
fetch("x")
look("x")
io.open = compat.open
"#;
    let starred = "def look(): ...\n";
    let library = [("compat.py", compat), ("starred.py", starred)];
    check_marks_among("builtins.open", &library, source);
}

#[test]
fn the_module_that_a_function_was_assigned_from_is_the_one_imported_there() {
    let compat = r"import sys
if sys.version_info[0] < 3:
    import json
else:
    import simple as json
loads = json.loads
del json

import json as replaced
class replaced:
    loads = print
taken = replaced.loads

import json as made
made = object()
other = made.loads

import json as again
import simple as again
second = again.loads

try:
    import nothere as js
except ImportError:
    import json as js
found = js.loads

import json as early
before = early.loads
import simple as early

import package.json, package.other, package.real
from package import json as own, other as mine, real
wrong = package.json.loads
wrong_too = own.loads
right = package.real.loads
right_too = real.loads

import json as looped
for again in range(2):
    import json as inside
    first = inside.loads
    import simple as inside
    last = looped.loads
    import simple as looped

if sys.version_info[0] >= 3:
    from simple import loads as open
opened = open
";
    let library = [
        ("compat.py", compat),
        ("simple.py", "def loads(text): ...\n"),
        (
            "package/__init__.py",
            "import simple as json\nfrom . import real\n",
        ),
        ("package/json.py", "from json import loads\n"),
        ("package/real.py", "from json import loads\n"),
    ];
    let source = r#"import compat
from compat import before, first, found, last, loads, other, right, right_too, second, taken, wrong, wrong_too
loads("x")
compat.loads("x")
taken("x")
other("x")
second("x")
last("x")
first("x")  # bad
found("x")  # bad
before("x")  # bad
wrong("x")
wrong_too("x")
right("x")  # bad
right_too("x")  # bad
"#;
    check_marks_among("json.loads", &library, source);
    let source = "from compat import opened\nopened('x')\n";
    check_marks_among("builtins.open", &library, source);
}

#[test]
fn a_name_that_is_the_banned_function_on_one_system_only_is_not_reported() {
    // For Windows, the type stubs say `TemporaryFile = NamedTemporaryFile`.
    let source = r#"import tempfile
from tempfile import TemporaryFile, NamedTemporaryFile as named
from passed import TemporaryFile as other
TemporaryFile()
other()
tempfile.TemporaryFile()
make = TemporaryFile
def f(x: TemporaryFile, y: "TemporaryFile"): ...
named()  # bad
"#;
    let passed = [("passed.py", "from tempfile import *\n")];
    check_marks_among("tempfile.NamedTemporaryFile", &passed, source);
    // For other systems, those of `ntpath` say `realpath = abspath`.
    let source = r#"import ntpath, os
from os.path import realpath, abspath
from ntpath import realpath as other
realpath("x")
other("x")
os.path.realpath("x")
ntpath.realpath("x")
abspath("x")  # bad
"#;
    check_marks_among("os.path.abspath", &[], source);
    // The same goes for a name of the project that takes its value from one of those.
    let compat = "import os, tempfile
from os import path
realpath = os.path.realpath
again = realpath
other = path.realpath
TemporaryFile = tempfile.TemporaryFile
absolute = path.abspath
named = tempfile.NamedTemporaryFile
";
    let library = [("compat.py", compat)];
    let source = r#"import compat
from compat import TemporaryFile, absolute, again, named, other, realpath
realpath("x")
again("x")
other("x")
compat.realpath("x")
absolute("x")  # bad
TemporaryFile()
named()
"#;
    check_marks_among("os.path.abspath", &library, source);
    let source = "from compat import TemporaryFile, named
TemporaryFile()
named()  # bad
";
    check_marks_among("tempfile.NamedTemporaryFile", &library, source);
    let library = r#"import builtins, sys
if sys.platform == "win32":
    fetch = builtins.open
    same = builtins.open
    if sys.version_info >= (3, 0):
        old = builtins.open
    else:
        def old(): ...
else:
    from codecs import open as fetch
    same = builtins.open
"#;
    let source = r#"from library import fetch, old, same
fetch("x")
same("x")  # bad
old("x")  # bad
"#;
    check_marks_among("builtins.open", &[("library.pyi", library)], source);
}

#[test]
fn a_ban_follows_names_that_were_assigned_one_after_the_other() {
    let compat = r"import builtins, codecs, sys
from more import *
from more import start as begin
import io as files
value = builtins.open
early = value
value = codecs.open
late = value
if sys.version_info >= (3, 0):
    chosen = builtins.open
else:
    chosen = codecs.open
picked = chosen
if sys.version_info >= (3, 0):
    old = codecs.open
else:
    old = builtins.open
unpicked = old
passed = begin
starred = start
filed = files.open
open = open
";
    let more = "import compat
start = compat.early
";
    let source = r#"from compat import chosen, early, filed, late, old, open, passed, picked, starred, unpicked
early("x")  # bad
late("x")
chosen("x")  # bad
picked("x")  # bad
old("x")
unpicked("x")
passed("x")  # bad
starred("x")  # bad
filed("x")  # bad
open("x")  # bad
"#;
    let library = [("compat.py", compat), ("more.py", more)];
    check_marks_among("builtins.open", &library, source);
    // `IOError` is another name for `OSError`.
    let library = [("compat.py", "Failure = IOError\nOther = ValueError\n")];
    let source = "from compat import Failure, Other
raise Failure  # bad
raise Other
";
    check_marks_among("builtins.OSError", &library, source);
    // These two take their values from each other.
    let one = "import two
if input():
    a = two.b
else:
    a = open
";
    let two = "import one
b = one.a
";
    let source = "from one import a
from two import b
a('x')  # bad
b('x')  # bad
";
    let library = [("one.py", one), ("two.py", two)];
    check_marks_among("builtins.open", &library, source);
    // A chain may be long.
    let mut chain = "n0 = open\n".to_string();
    for number in 1..3000 {
        chain += &format!("n{number} = n{}\n", number - 1);
    }
    let source = "from chain import n2999\nn2999('x')  # bad\n";
    check_marks_among("builtins.open", &[("chain.py", &chain)], source);
    let same = "same = open\n".to_string() + &"same = same\n".repeat(6000);
    let source = "from same import same\nsame('x')  # bad\n";
    check_marks_among("builtins.open", &[("same.py", &same)], source);
}

#[test]
fn a_function_that_was_assigned_may_come_from_either_module() {
    let source = r#"try:
    import codecs as files
except ImportError:
    import io as files
files.open("x")  # bad
"#;
    check_marks_among("builtins.open", &[], source);
}

#[test]
fn a_ban_ends_where_two_files_import_from_each_other() {
    let found = findings(&[
        ("guardlint.toml", BAN),
        ("one.py", "from two import read\n"),
        ("two.py", "from one import read\n"),
        ("a.py", "from one import read\nread(1, 'a')\n"),
    ]);
    assert_eq!(found, [""; 0]);
}

#[test]
fn a_method_ban_follows_the_type() {
    let config = r#"
select = []
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use the transaction helper."
"#;
    let source = r#"import sqlite3
class Mine(sqlite3.Connection): ...
class Repo:
    def commit(self): ...
def f(a: sqlite3.Connection, b: Mine, c: Repo, d, e: sqlite3.Connection | None):
    a.commit()
    b.commit()
    c.commit()
    d.commit()
    if e: e.commit()
sqlite3.connect("x").commit()
"#;
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        [
            "6 local/commit",
            "7 local/commit",
            "9 local/commit",
            "10 local/commit",
            "11 local/commit"
        ]
    );
    let relaxed = config.replace("message", "unknown = \"ignore\"\nmessage");
    assert_eq!(
        findings(&[("guardlint.toml", &relaxed), ("a.py", source)]),
        [
            "6 local/commit",
            "7 local/commit",
            "10 local/commit",
            "11 local/commit"
        ]
    );
}

#[test]
fn a_module_ban_covers_every_way_to_import_it() {
    let config = r#"
select = []
[[ban]]
id = "xml"
names = ["xml.etree"]
message = "Use defusedxml."
"#;
    let source = "import xml.etree.ElementTree as E\nfrom xml.etree import ElementTree\n\
                  from xml import etree\nimport xml.dom\nfrom . import etree\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/xml", "2 local/xml", "3 local/xml"]
    );
}

#[test]
fn a_ban_on_a_package_that_is_not_installed_uses_import_names_and_says_so() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[[ban]]\nid = 'web'\nnames = ['nosuchpkg.api.get']\nmessage = 'No.'\n",
        ),
        (
            "a.py",
            "import nosuchpkg.api\nimport nosuchpkg.api as n\nfrom nosuchpkg.api import get as g\n\
             nosuchpkg.api.get()\nn.get()\ng()\nn.post()\n",
        ),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome.err.contains("`nosuchpkg` is not installed"),
        "{}",
        outcome.err
    );
    assert!(outcome.out.contains("3 problems"), "{}", outcome.out);
}

#[test]
fn a_folder_with_the_name_of_a_package_is_not_the_package() {
    let config = r#"
select = []
[[ban]]
id = "client"
names = ["docker.from_env", "docker.errors.APIError", "acme.other.Client.get"]
message = "Do not."
"#;
    let source = "import docker, acme.other
docker.from_env()
raise docker.errors.APIError()
acme.other.Client.get()
";
    let mut files = vec![
        ("guardlint.toml", config),
        ("docker/Dockerfile", "FROM scratch\n"),
        ("acme/mine/__init__.py", "def f(): ...\n"),
        ("a.py", source),
    ];
    let folder = project(&files);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.err);
    assert!(outcome.out.contains("3 problems"), "{}", outcome.out);
    for warning in [
        "nothing in it is called `docker.from_env` or `docker.errors.APIError`",
        "nothing in it is called `acme.other.Client.get`",
    ] {
        assert!(outcome.err.contains(warning), "{}", outcome.err);
    }

    // Where there is a module, a name that is not in it is a mistake.
    let config = config.replace("acme.other.Client.get", "acme.mine.g");
    files[0].1 = &config;
    let outcome = run(project(&files).path(), &["check"]);
    assert_eq!(outcome.code, 2, "{}", outcome.err);
    assert!(
        outcome.err.contains("`acme.mine.g` does not exist"),
        "{}",
        outcome.err
    );
}

#[test]
fn a_package_somewhere_in_the_project_is_found_once_src_names_its_folder() {
    let ban = "[[ban]]\nid = 'old'\nnames = ['billing.api.Client.send']\nmessage = 'No.'\n";
    let config = format!("select = []\n{ban}");
    let mut files = vec![
        ("guardlint.toml", config.as_str()),
        ("packages/billing/src/billing/__init__.py", ""),
        ("tests/billing.py", ""),
        (
            "packages/billing/src/billing/api.py",
            "class Client:\n    def send(self): ...\ndef make() -> Client: ...\n",
        ),
        (
            "packages/web/src/web.py",
            "from billing.api import make\nmake().send()\n",
        ),
    ];
    let folder = project(&files);
    let outcome = run(folder.path(), &["check"]);
    assert!(
        outcome
            .err
            .contains("add \"packages/billing/src\" to `src`"),
        "{}",
        outcome.err
    );
    let config = format!("src = [\"packages/billing/src\"]\n{config}");
    files[0].1 = &config;
    let outcome = run(project(&files).path(), &["check"]);
    assert_eq!(outcome.err, "");
    assert!(outcome.out.contains("web.py:2:"), "{}", outcome.out);
}

#[test]
fn a_misspelt_name_in_a_package_that_src_has_gets_no_advice_about_src() {
    let folder = project(&[
        ("guardlint.toml", &bans(&["billing.data.laod"])),
        ("billing/__init__.py", ""),
        ("billing/data/x.py", "def load(): ...\n"),
    ]);
    let err = run(folder.path(), &["check"]).err;
    assert!(err.contains("Check the spelling."), "{err}");
    assert!(!err.contains("to `src`"), "{err}");
}

#[test]
fn a_ban_on_a_package_in_the_project_environment_follows_types() {
    let config =
        "select = []\n[[ban]]\nid = 'web'\nnames = ['webby.Session.get']\nmessage = 'No.'\n";
    let library = "class Session:\n    def get(self): ...\ndef open() -> Session: ...\n";
    let packages = if cfg!(windows) {
        ".venv/Lib/site-packages/webby/__init__.py"
    } else {
        ".venv/lib/python3.12/site-packages/webby/__init__.py"
    };
    let python = if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    };
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            (".venv/pyvenv.cfg", "home = .\nversion = 3.12.0\n"),
            (python, ""),
            (packages, library),
            ("a.py", "import webby\nwebby.open().get()\n"),
        ]),
        ["2 local/web"]
    );
}

/// The path of a module in an environment made by `venv`, or by conda.
fn installed(environment: &str, module: &str) -> String {
    let packages = if cfg!(windows) {
        "Lib/site-packages"
    } else {
        "lib/python3.12/site-packages"
    };
    format!("{environment}/{packages}/{module}")
}

#[test]
fn a_hook_of_pre_commit_also_finds_packages_in_the_active_conda_environment() {
    let config = |more: &str| {
        format!(
            "{more}\nselect = []\n[[ban]]\nid = 'web'\nnames = ['webby.Session.get']\nmessage = 'No.'\n"
        )
    };
    let library = "class Session:\n    def get(self): ...\ndef open() -> Session: ...\n";
    // One where the ban's method is found in no use, to see which package counts.
    let other = "class Session:\n    def get(self): ...\ndef open() -> int: ...\n";
    let venv = "home = .\nversion = 3.12.0\n";
    let hook = "cache/py_env-python3.12";
    let prek = "cache/python-abc";
    let conda = "conda/envs/work";
    let files = [
        ("a.py", "import webby\nwebby.open().get()\n".to_string()),
        ("cache/py_env-python3.12/pyvenv.cfg", venv.to_string()),
        ("cache/python-abc/pyvenv.cfg", venv.to_string()),
        ("cache/python-abc/.prek-hook.json", "{}".to_string()),
        ("mine/pyvenv.cfg", venv.to_string()),
    ];
    let check = |settings: &str, more: &[(String, &str)], variables: &[(&str, &str)]| {
        let settings = config(settings);
        let empty = ["cache/py_env-python3.12", "cache/python-abc", "mine"]
            .map(|environment| (installed(environment, "other.py"), ""));
        let mut all: Vec<(&str, &str)> = vec![("guardlint.toml", &settings)];
        all.extend(files.iter().map(|(path, text)| (*path, text.as_str())));
        all.extend(empty.iter().map(|(path, text)| (path.as_str(), *text)));
        all.extend(more.iter().map(|(path, text)| (path.as_str(), *text)));
        let folder = project(&all);
        let mut command = Command::new(env!("CARGO_BIN_EXE_guardlint"));
        command.args(["check", "a.py"]).current_dir(folder.path());
        for name in [
            "VIRTUAL_ENV",
            "CONDA_PREFIX",
            "CONDA_DEFAULT_ENV",
            "_CONDA_ROOT",
            "PRE_COMMIT",
        ] {
            command.env_remove(name);
        }
        for (name, value) in variables {
            if ["VIRTUAL_ENV", "CONDA_PREFIX", "_CONDA_ROOT"].contains(name) {
                command.env(name, folder.path().join(value));
            } else {
                command.env(name, value);
            }
        }
        let output = command.output().unwrap();
        let out = String::from_utf8(output.stdout).unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        (out.contains("a.py:2:"), err)
    };
    let in_conda = [(installed(conda, "webby/__init__.py"), library)];
    let started = [
        ("PRE_COMMIT", "1"),
        ("VIRTUAL_ENV", hook),
        ("CONDA_PREFIX", conda),
        ("CONDA_DEFAULT_ENV", "work"),
    ];
    // What differs from that, and whether the package in conda is found.
    let cases: [(&[(&str, &str)], bool); 7] = [
        (&[], true),
        (&[("VIRTUAL_ENV", prek)], true),
        // An environment that the user chose, as with `language: system`.
        (&[("VIRTUAL_ENV", "mine")], false),
        (&[("CONDA_DEFAULT_ENV", "base")], false),
        (&[("_CONDA_ROOT", conda)], false),
        (&[("CONDA_PREFIX", "nowhere")], false),
        // One that holds only tools.
        (&[("CONDA_PREFIX", "cache")], false),
    ];
    for (changed, expected) in cases {
        let variables = [&started, changed].concat();
        let (found, err) = check("", &in_conda, &variables);
        assert_eq!(found, expected, "{changed:?}: {err}");
        assert_eq!(err.contains("is not installed"), !expected, "{err}");
        assert!(!err.contains("conda environment"), "{err}");
    }
    let (found, _) = check("", &in_conda, &started[1..]);
    assert!(!found, "pre-commit did not start it");

    // It says where it looked.
    let (_, err) = check("", &[(installed(conda, "other.py"), "")], &started);
    assert!(
        err.contains("py_env-python3.12 and in the active conda environment "),
        "{err}"
    );

    // What pre-commit installed for the hook comes first, and the project's own environment before both.
    let both = [
        &in_conda[..],
        &[(installed(hook, "webby/__init__.py"), other)],
    ]
    .concat();
    assert!(!check("", &both, &started).0);
    let own = [
        &in_conda[..],
        &[
            (".venv/pyvenv.cfg".to_string(), venv),
            (installed(".venv", "other.py"), ""),
        ],
    ]
    .concat();
    let (found, err) = check("", &own, &started);
    assert!(!found && err.contains(".venv), so"), "{err}");
    let (found, err) = check("python = 'mine'", &in_conda, &started);
    assert!(!found && err.contains("mine), so"), "{err}");
}

#[test]
fn code_that_cannot_run_here_is_still_checked() {
    let config = r#"
select = ["typing"]
[[ban]]
id = "no-run"
names = ["subprocess.run"]
message = "Use our wrapper."
"#;
    let source = r#"import subprocess, sys
import typing as t
if sys.version_info < (3, 0):
    x: t.Any = 1
if sys.platform == "nowhere":
    subprocess.run("x")
def f():
    return 1
    y: t.Any = 1
"#;
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["4 typing/no-any", "6 local/no-run", "9 typing/no-any"]
    );
}

#[test]
fn a_method_on_a_partly_known_object_is_reported_as_possible() {
    let config = r#"
select = []
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use the transaction helper."
"#;
    let source = r"class Repo:
    def commit(self): ...
def f(a, b=None, c: Repo | None = None):
    if a: a.commit()
    b.commit()
    if a is not None:
        a.commit()
    if c: c.commit()
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["4 local/commit", "5 local/commit", "7 local/commit"]
    );
}

/// Crosses the types that a type variable stands for with the checks before a use. The use is certain if
/// every type that is left has the banned method, possible if some have it, and nothing if none has.
#[test]
fn a_method_on_a_type_variable_follows_the_types_that_a_check_leaves() {
    // One object can't have two of the classes that are final.
    const CLASSES: &str = "
from typing import final
class Dog:
    tag: str
    def go(self) -> None: ...
@final
class Puppy(Dog): ...
@final
class Wolf(Dog):
    def go(self) -> None: ...
@final
class Cat:
    tag: str
    def go(self) -> None: ...
REX = Dog()
TOM = Cat()
";
    const TYPES: [&str; 5] = ["Dog", "Puppy", "Wolf", "Cat", "None"];
    const BANNED: [&str; 2] = ["Dog", "Puppy"];
    // The code before a use, and the types that it rules out.
    let checks: [(&str, &[&str]); 15] = [
        ("if x.tag == 'a': USE", &[]),
        ("if x == REX: return; USE", &[]),
        ("if x == TOM: return; USE", &[]),
        ("if x: USE", &["None"]),
        ("if x is not None: USE", &["None"]),
        ("if isinstance(x, Dog): USE", &["Cat", "None"]),
        ("if isinstance(x, Cat): return; USE", &["Cat"]),
        ("if not isinstance(x, Dog): USE", &["Dog", "Puppy", "Wolf"]),
        ("if isinstance(x, (Dog, Cat)): USE", &["None"]),
        (
            "if isinstance(x, Dog) or isinstance(x, Cat): USE",
            &["None"],
        ),
        (
            "if not isinstance(x, (Dog, Cat)): raise ValueError; USE",
            &["None"],
        ),
        (
            "if isinstance(x, Dog): print(1); elif isinstance(x, Cat): print(2); else: return; USE",
            &["None"],
        ),
        (
            "if x is None or isinstance(x, Cat): return; USE",
            &["Cat", "None"],
        ),
        ("if isinstance(x, (Wolf, Cat)): USE", &["Puppy", "None"]),
        ("if isinstance(x, (Puppy, Cat)): USE", &["Wolf", "None"]),
    ];
    let mut groups = Vec::new();
    for (at, first) in TYPES.into_iter().enumerate() {
        for (other, second) in TYPES.into_iter().enumerate() {
            if other != at {
                groups.push(vec![first, second]);
            }
            let after = TYPES.into_iter().skip(other + 1);
            groups.extend(
                after
                    .filter(|_| at < other)
                    .map(|third| vec![first, second, third]),
            );
        }
    }
    let mut source = CLASSES.to_string();
    for group in &groups {
        let has_dog = group.contains(&"Dog");
        let has_child = group.contains(&"Puppy") || group.contains(&"Wolf");
        for (check, ruled_out) in checks {
            // After these checks, a `Dog` may be the other kind of `Dog`.
            let asks_for_child = check.contains("(Wolf") || check.contains("(Puppy");
            if has_dog && asks_for_child {
                continue;
            }
            let left = group.iter().filter(|name| !ruled_out.contains(name));
            let uses: Vec<bool> = left.map(|name| BANNED.contains(name)).collect();
            if uses.is_empty() {
                continue;
            }
            let mark = match (uses.contains(&true), uses.contains(&false)) {
                (true, false) => "  # bad",
                (true, true) => "  # possible",
                _ => "",
            };
            let body = check
                .replace("USE", &format!("x.go(){mark}"))
                .replace("; ", "\n    ");
            for separator in [", ", " | "] {
                // `Dog | Puppy` is the same as `Dog`.
                if separator == ", " || !(has_dog && has_child) {
                    let names = group.join(separator);
                    source += &format!("def use[T: ({names})](x: T) -> None:\n    {body}\n");
                }
            }
        }
    }
    let config = bans(&["a.Dog.go"]);
    let folder = project(&[("guardlint.toml", &config), ("a.py", &source)]);
    // The text shows only some of the possible findings.
    let outcome = run(folder.path(), &["check", "--format", "json"]);
    let found: Vec<Value> = serde_json::from_str(&outcome.out).unwrap();
    let found: Vec<String> = found
        .iter()
        .map(|it| {
            let possible = if it["certain"] == true {
                ""
            } else {
                " possible"
            };
            format!("{}{possible}", it["line"])
        })
        .collect();
    assert_eq!(found, marked_lines(&source), "{source}");
}

#[test]
fn a_module_ban_follows_relative_imports() {
    let config = r#"
select = []
[[ban]]
id = "internal"
names = ["app.internal"]
message = "Use app.api."
"#;
    let found = findings(&[
        ("guardlint.toml", config),
        ("app/__init__.py", ""),
        ("app/internal.py", "x = 1\n"),
        ("app/other.py", ""),
        (
            "app/a.py",
            "from . import internal\nfrom .internal import x\nfrom . import other\n",
        ),
        ("app/sub/__init__.py", "from ..internal import x\n"),
    ]);
    assert_eq!(
        found,
        ["1 local/internal", "2 local/internal", "1 local/internal"]
    );
}

#[test]
fn a_package_that_is_not_installed_is_followed_through_every_import_of_a_name() {
    let config = r#"
select = []
[[ban]]
id = "loads"
names = ["notinstalled.loads"]
message = "Use json."
"#;
    let source = "try:\n    import notinstalled as j\nexcept ImportError:\n    import json as j\nj.loads('1')\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["5 local/loads"]
    );
}

const MISSING: &str = "select = []\n[[ban]]\nid = 'web'\nnames = ['nosuchpkg.get', 'nosuchpkg.api.post']\n\
                       message = 'No.'\n";

/// Checks `a.py` in a project whose other modules import from a package that is not installed.
fn check_re_exports(modules: &[(&str, &str)], source: &str) {
    let mut files = vec![("guardlint.toml", MISSING)];
    files.extend(modules);
    files.push(("a.py", source));
    let expected: Vec<String> = marked_lines(source)
        .iter()
        .map(|line| format!("{line} local/web"))
        .collect();
    assert_eq!(findings(&files), expected, "{modules:?}\n{source}");
}

#[test]
fn a_function_of_a_package_that_is_not_installed_is_followed_through_re_exports() {
    let every_way = "import compat\nimport compat as c\nfrom compat import get\nfrom compat import get as g\n\
                     get('x')  # bad\ng('x')  # bad\ncompat.get('x')  # bad\nc.get('x')  # bad\n\
                     compat.other('x')\nread = get  # bad\ndef f(get): get()\ndef h(x: 'get'): ...  # bad\n";
    check_re_exports(
        &[("compat.py", "from nosuchpkg import get, other\n")],
        every_way,
    );
    let sources = [
        "from nosuchpkg import *\n",
        "from nosuchpkg import (\n    other,\n    get,\n)\n",
        "try:\n    from nosuchpkg import get\nexcept ImportError:\n    get = None\n",
        "try:\n    from nosuchpkg import *\nexcept ImportError:\n    get = None\n",
        "from two import get\n",
        "from two import fetch as get\n",
        "from two import *\n",
        "get = None\nfrom two import *\n",
    ];
    for source in sources {
        check_re_exports(
            &[
                ("compat.py", source),
                (
                    "two.py",
                    "from nosuchpkg import get, get as fetch\n__all__ = ['get', 'fetch']\n",
                ),
            ],
            "from compat import get\nget('x')  # bad\n",
        );
    }
}

#[test]
fn a_name_from_a_star_import_in_the_project_counts_until_it_is_surely_replaced() {
    let cases = [
        "import functools\nget = functools.partial(get, timeout=3)  # bad\nget()\n",
        "get()  # bad\ndef get(): ...\nget()\n",
        "class A:\n    get = get  # bad\n",
        "class A:\n    @get  # bad\n    def get(self): ...\n",
        "def f(): get()  # bad\nf()\ndef get(): ...\n",
        "import sys\nif x:\n    get = 1\nelse:\n    sys.exit()\nget()\n",
        "if x:\n    get = 1\nget()  # bad\n",
        "if x:\n    get = 1\nelse:\n    get = 2\nget()\n",
        "with open('a') as get: ...\nget()\n",
        "for get in x:\n    get()\n",
        "get: int = 3\nget()\n",
        "(get := 3)\nget()\n",
        "def f(get): get()\n",
        "def f(x: 'get'): ...  # bad\n",
        "def f(x: 'get'): ...\nclass get: ...\n",
    ];
    for source in cases {
        check_re_exports(
            &[("m.py", "from nosuchpkg import *\n")],
            &format!("from m import *\n{source}"),
        );
    }
}

#[test]
fn re_exports_from_a_missing_package_are_followed_through_packages_and_modules() {
    let package = [
        (
            "pkg/__init__.py",
            "from .web import fetch\nfrom . import web as w\n",
        ),
        (
            "pkg/web.py",
            "import nosuchpkg\nimport nosuchpkg.api as api\nfrom nosuchpkg import get as fetch\n",
        ),
    ];
    check_re_exports(
        &package,
        "import pkg.web\nfrom pkg import fetch, w\nfrom pkg.web import *\n\
         pkg.fetch()  # bad\nfetch()  # bad\npkg.web.fetch()  # bad\nw.fetch()  # bad\nw.api.post()  # bad\n\
         w.nosuchpkg.get()  # bad\nw.nosuchpkg.api.post()  # bad\napi.post()  # bad\napi.get()\n",
    );
    let nested = [
        ("pkg/__init__.py", "from .get import get\n"),
        ("pkg/get.py", "from nosuchpkg import get\n"),
    ];
    check_re_exports(&nested, "from pkg import get\nget()  # bad\n");
}

#[test]
fn a_name_that_a_module_does_not_pass_on_is_not_from_the_missing_package() {
    let sources = [
        "from nosuchpkg import get\ndef get(): ...\n",
        "from nosuchpkg import *\ndef get(): ...\n",
        "from nosuchpkg import get\ndel get\n",
        "def f():\n    from nosuchpkg import get\ndef get(): ...\n",
        "class Box:\n    from nosuchpkg import get\nget = Box\n",
        "import nosuchpkg\ndef get(): return nosuchpkg.other()\n",
        "from nosuchpkg import other as get\n",
    ];
    for source in sources {
        check_re_exports(
            &[("compat.py", source)],
            "import compat\nfrom compat import get\nget()\ncompat.get()\n",
        );
    }
    // A star import brings only what the module exports.
    let sources = [
        ("from nosuchpkg import get as open\n", "open()  # bad\n"),
        (
            "from nosuchpkg import get as open\n__all__ = ['x']\n",
            "open()\n",
        ),
        ("from nosuchpkg import get as _g\n", "_g()\n"),
        (
            "from nosuchpkg import get as _g\n__all__ = ['_g']\n",
            "_g()  # bad\n",
        ),
        ("from two import *\n", "fetch()  # bad\n_g()\n"),
        (
            "from two import *\n__all__ = ['_g']\n",
            "fetch()\n_g()  # bad\n",
        ),
    ];
    let two = "from nosuchpkg import get as fetch, get as _g\n__all__ = ['fetch', '_g']\n";
    for (module, code) in sources {
        check_re_exports(
            &[("compat.py", module), ("two.py", two)],
            &format!("from compat import *\n{code}"),
        );
    }
}

/// A project where `count` modules and their package import everything from each other. Each module
/// uses `get`, and the first one starts with `first`, which brings it.
fn modules_in_a_circle(count: usize, first: &str) -> tempfile::TempDir {
    let stars: String = (0..count)
        .map(|i| format!("from .m{i} import *\n"))
        .collect();
    let mut files = vec![
        ("guardlint.toml".to_string(), MISSING.to_string()),
        ("pkg/__init__.py".to_string(), stars),
    ];
    for i in 0..count {
        let own: String = (0..20).map(|j| format!("def f{i}_{j}(): ...\n")).collect();
        let first = if i == 0 { first } else { "" };
        let source = format!("{first}from pkg import *\n{own}get()\n");
        files.push((format!("pkg/m{i}.py"), source));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (&**path, &**text))
        .collect();
    project(&files)
}

#[test]
fn a_name_is_followed_through_star_imports_in_a_circle() {
    for first in ["from nosuchpkg import get\n", "from nosuchpkg import *\n"] {
        let folder = modules_in_a_circle(8, first);
        let outcome = run(folder.path(), &["check"]);
        assert!(
            outcome.out.contains("8 problems in 9 files"),
            "{first}{}",
            outcome.out
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn star_imports_in_a_circle_do_not_take_all_the_memory() {
    // This took 1 GB when guardlint worked out the types in these files, and more than 13 GB for
    // three times as many. Without that, it takes 0.25 GB.
    let folder = modules_in_a_circle(50, "from nosuchpkg import get\n");
    let measure = "import resource, subprocess, sys\n\
                   done = subprocess.run([sys.argv[1], 'check'], stdout=subprocess.PIPE, text=True)\n\
                   print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)\n\
                   print(done.stdout)";
    let output = std::process::Command::new("python3")
        .args(["-c", measure, env!("CARGO_BIN_EXE_guardlint")])
        .current_dir(folder.path())
        .output()
        .unwrap();
    let out = String::from_utf8(output.stdout).unwrap();
    let (kilobytes, findings) = out.split_once('\n').unwrap();
    assert!(findings.contains("50 problems in 51 files"), "{findings}");
    let kilobytes: usize = kilobytes.parse().unwrap();
    assert!(kilobytes < 500_000, "{kilobytes} KB");
}

#[test]
fn following_re_exports_from_a_missing_package_ends() {
    let circles = [
        [
            ("one.py", "from two import get\n"),
            ("two.py", "from one import get\n"),
        ],
        [
            ("one.py", "from two import *\n"),
            ("two.py", "from one import *\n"),
        ],
        // Neither of these can run. Each step makes the name longer.
        [("one.py", "from one.get import get\n"), ("two.py", "")],
        [
            ("one.py", "from two.get import get\n"),
            ("two.py", "from one.get import get\n"),
        ],
    ];
    for modules in circles {
        check_re_exports(&modules, "from one import get\nget()\n");
    }
    let way_out = [
        ("one.py", "from two import get\n"),
        (
            "two.py",
            "try:\n    from one import get\nexcept ImportError:\n    from nosuchpkg import get\n",
        ),
    ];
    let source = "import one, two\none.get()  # bad\ntwo.get()  # bad\n";
    check_re_exports(&way_out, source);
}

#[test]
fn a_name_that_may_be_either_of_two_banned_functions_is_both() {
    let config = r#"
select = []
[[ban]]
id = "either"
names = ["builtins.open", "os.open"]
message = "Use the storage helper."
"#;
    let source = "import builtins, sys
from os import open
if sys.argv:
    open = builtins.open
open('x')
";
    let folder = project(&[("guardlint.toml", config), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    let last: Vec<&str> = outcome
        .out
        .lines()
        .filter(|line| line.starts_with("a.py:5:"))
        .collect();
    assert_eq!(last.len(), 2, "{}", outcome.out);
}

#[test]
fn a_ban_holds_where_the_file_gives_the_name_another_meaning() {
    let cases: [(&str, &[usize]); 21] = [
        (
            "import functools\ngetattr = functools.partial(getattr, 1)\ngetattr('x')\n",
            &[2],
        ),
        ("getattr = getattr\ngetattr(1, 'x')\n", &[1, 2]),
        ("class A:\n    getattr = getattr\n", &[2]),
        ("getattr(1, 'x')\ngetattr = None\n", &[1]),
        // Either one may be meant after the `if`.
        (
            "import sys\nif sys.argv:\n    getattr = len\ngetattr(1, 'x')\n",
            &[4],
        ),
        (
            "def f(getattr=getattr):\n    return getattr(1, 'x')\n",
            &[1, 2],
        ),
        // Code that never runs here has no types, so what the name was assigned decides.
        (
            "import sys\ngetattr = getattr\nif sys.version_info < (3, 0):\n    getattr(1, 'x')\n",
            &[2, 4],
        ),
        (
            "import sys\nif sys.version_info < (3, 0):\n    getattr = getattr\n    getattr(1, 'x')\n",
            &[3, 4],
        ),
        (
            "import sys\ndef getattr(a, b): ...\nif sys.version_info < (3, 0):\n    getattr(1, 'x')\n",
            &[],
        ),
        (
            "import sys\ngetattr = len\nif sys.version_info < (3, 0):\n    getattr('x')\n",
            &[],
        ),
        // ty gives both uses the same type, so the last one is reported too, to not miss the first.
        (
            "def f():\n    global getattr\n    getattr(1, 'x')\n    getattr = len\n    getattr('x')\n",
            &[3, 5],
        ),
        // These are never the builtin.
        ("def getattr(a, b): ...\ngetattr(1, 'x')\n", &[]),
        ("def f(getattr):\n    getattr(1, 'x')\n", &[]),
        ("def f():\n    getattr = len\n    getattr('x')\n", &[]),
        ("def f(*getattr):\n    getattr(1, 'x')\n", &[]),
        ("f = lambda getattr: getattr(1, 'x')\n", &[]),
        ("class getattr: ...\ngetattr(1, 'x')\n", &[]),
        ("import os as getattr\ngetattr(1, 'x')\n", &[]),
        ("for getattr in [len]:\n    getattr('x')\n", &[]),
        (
            "def f(x):\n    match x:\n        case [*getattr]:\n            getattr(1, 'x')\n",
            &[],
        ),
        (
            "try: ...\nexcept OSError as getattr:\n    getattr(1, 'x')\n",
            &[],
        ),
    ];
    for (source, lines) in cases {
        let found = findings(&[("guardlint.toml", BAN), ("a.py", source)]);
        let expected: Vec<String> = lines
            .iter()
            .map(|line| format!("{line} local/dynamic"))
            .collect();
        assert_eq!(found, expected, "{source}");
    }
}

#[test]
fn what_replaced_an_imported_name_is_not_the_banned_one() {
    let sources = [
        r#"import json
from json import JSONEncoder
class JSONEncoder(JSONEncoder):  # bad
    first = JSONEncoder  # bad
    def default(self, o): return super(JSONEncoder, self).default(o)
    def copy(self) -> "JSONEncoder": return JSONEncoder()
    def other(self) -> JSONEncoder: ...  # bad
json.dumps(1, cls=JSONEncoder)
def dump(x: JSONEncoder, y: "JSONEncoder"): return json.dumps(1, cls=JSONEncoder)
"#,
        "from json import JSONEncoder\nfrom lib import JSONEncoder\nJSONEncoder()\ndef f(): JSONEncoder()\n",
        "from json import *\nfrom lib import JSONEncoder\nJSONEncoder()\n",
        "from json import JSONEncoder as E\ndef E(): ...\nE()\nx = [E() for _ in 'a']\n",
        "def f():\n    from json import JSONEncoder\n    class JSONEncoder: ...\n    JSONEncoder()\n    return lambda: JSONEncoder()\n",
        "class JSONEncoder: ...\nJSONEncoder()\nfrom json import JSONEncoder\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\nJSONEncoder = None\nJSONEncoder\ndef f(): JSONEncoder\n",
    ];
    let library = "class JSONEncoder: ...\n";
    for source in sources {
        check_marks("json.JSONEncoder", library, source);
    }

    // The same without the package.
    let source = r"from nosuchpkg import get
get()  # bad
def get(): ...
get()
def f(): get()  # bad
get = undefined(get)
get()  # bad
";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));
    let source = "import nosuchpkg\nimport nosuchpkg.other\nnosuchpkg.get()  # bad\n";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));

    let source = "from typing import Callable\ndef a(x: Callable): ...  # bad\n\
                  from collections.abc import Callable\nx: Callable\n";
    assert_eq!(
        banned_lines("typing.Callable", source),
        marked_lines(source)
    );
}

#[test]
fn an_imported_name_that_may_not_be_replaced_still_counts() {
    let sources = [
        "try:\n    from json import JSONEncoder\nexcept ImportError:\n    class JSONEncoder: ...\n\
         JSONEncoder()  # bad\ndef f(): JSONEncoder()  # bad\n",
        "from json import JSONEncoder\ntry:\n    from lib import JSONEncoder\nexcept ImportError: ...\n\
         JSONEncoder()  # bad\n",
        "from json import JSONEncoder\nimport sys\nif sys.version_info > (3, 0):\n    \
         class JSONEncoder: ...\n    JSONEncoder()\nJSONEncoder()  # bad\n",
        // The type says what is there for a type checker, not what runs.
        "from json import JSONEncoder\nfrom typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    \
         class JSONEncoder: ...\nJSONEncoder()  # bad\n",
        "from typing import TYPE_CHECKING\nclass JSONEncoder: ...\nif not TYPE_CHECKING:\n    \
         from json import JSONEncoder\n    while JSONEncoder:  # bad\n        JSONEncoder = 1\n\
         JSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfrom contextlib import suppress\nwith suppress(ImportError):\n    \
         from lib import JSONEncoder\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\ntry:\n    print()\n    JSONEncoder = 1\nfinally:\n    \
         JSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfor _ in 'ab':\n    JSONEncoder()  # bad\n    def JSONEncoder(): ...\n",
        // Both functions may be called before the name is replaced, or after it is imported again.
        "from json import JSONEncoder\ndef f(): JSONEncoder()  # bad\nf()\nclass JSONEncoder: ...\n",
        "class JSONEncoder: ...\ndef f(): JSONEncoder()  # bad\nx = (JSONEncoder for _ in 'a')  # bad\n\
         from json import JSONEncoder\n",
        "from json import JSONEncoder\ndef load():\n    global JSONEncoder\n    \
         from json import JSONEncoder\nclass JSONEncoder: ...\nload()\ndef f(): return JSONEncoder  # bad\n",
        "from json import JSONEncoder\nclass JSONEncoder:\n    def make(): return JSONEncoder()  # bad\n    \
         x = make()\n    @undefined\n    def other(): return JSONEncoder()  # bad\n",
        "from json import JSONEncoder\n@undefined\ndef JSONEncoder(): return JSONEncoder()  # bad\n",
        // A method does not see what the body of its class binds.
        "from json import JSONEncoder\nclass A:\n    JSONEncoder()  # bad\n    \
         def JSONEncoder(self): return JSONEncoder()  # bad\n    JSONEncoder()\n",
        // What a value holds is not worked out, unless it is a literal.
        "from functools import partial\nfrom json import JSONEncoder\n\
         JSONEncoder = partial(JSONEncoder, 1)  # bad\nif isinstance(JSONEncoder, partial):  # bad\n    \
         JSONEncoder = JSONEncoder.func  # bad\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\ndef mine(): ...\nJSONEncoder = mine\nJSONEncoder()  # bad\n",
        // Nothing says what is in that package, here or in another module.
        "from json import JSONEncoder\nclass JSONEncoder: ...\ntry:\n    from nosuchpkg import *\n\
         except ImportError: ...\nJSONEncoder()  # bad\ndef f(): JSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfrom lib import Fallback as JSONEncoder\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfrom starred import JSONEncoder\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfrom changed import JSONEncoder\nJSONEncoder()  # bad\n",
        // These may give back what they get.
        "from json import JSONEncoder\nJSONEncoder = undefined(JSONEncoder)  # bad\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\ndef same(x: object) -> object: return x\n\
         JSONEncoder = same(JSONEncoder)  # bad\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\nJSONEncoder, x = JSONEncoder, 1  # bad\nJSONEncoder()  # bad\n",
        "import json, sys\nfrom json import JSONEncoder\nJSONEncoder = json.JSONEncoder if sys.argv else 1  # bad\n\
         JSONEncoder()  # bad\n",
        // So may a decorator, here and in another module.
        "from json import JSONEncoder\ndef prefer(native): return lambda own: native or own\n\
         @prefer(JSONEncoder)  # bad\nclass JSONEncoder: ...\nJSONEncoder()  # bad\n\
         def f(): JSONEncoder()  # bad\n",
        "from json import JSONEncoder\ndef other(own): return JSONEncoder  # bad\n\
         @other\ndef JSONEncoder(): ...\nJSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfrom lib import Decorated as JSONEncoder\nJSONEncoder()  # bad\n",
        // ty leaves out the second import.
        "from lib import JSONEncoder\nfrom typing import TYPE_CHECKING\nimport sys\n\
         if not TYPE_CHECKING:\n    from json import JSONEncoder\nif sys.argv:\n    JSONEncoder = 1\n\
         JSONEncoder()  # bad\n",
        // ty gives the last `JSONEncoder` the type of the function.
        "def JSONEncoder(): ...\nfrom json import JSONEncoder\nJSONEncoder = JSONEncoder  # bad\n\
         JSONEncoder()  # bad\n",
        "from json import JSONEncoder\nfrom nosuchpkg import JSONEncoder\nJSONEncoder()  # bad\n",
    ];
    let library = "import json\nclass JSONEncoder: ...\n@(lambda own: json.JSONEncoder)\n\
                   class Decorated: ...\n\
                   try:\n    from nosuchpkg import Fallback\nexcept ImportError:\n    class Fallback: ...\n";
    let starred = "class JSONEncoder: ...\nfrom nosuchpkg import *\n";
    let changed = "class JSONEncoder: ...\ndef load():\n    global JSONEncoder\n    \
                   import json\n    JSONEncoder = json.JSONEncoder\n";
    let modules = [
        ("lib.py", library),
        ("starred.py", starred),
        ("changed.py", changed),
    ];
    for source in sources {
        check_marks_among("json.JSONEncoder", &modules, source);
    }

    let source = "from builtins import print\ndef print(): ...\nprint()\ndel print\nprint()  # bad\n\
                  def f(): print()  # bad\n";
    assert_eq!(banned_lines("builtins.print", source), marked_lines(source));

    let source = "from nosuchpkg import get\nget = undefined(get)  # bad\nget()  # bad\n";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));
    let source = "from nosuchpkg import get\n@undefined\ndef get(): ...\nget()  # bad\n";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));
    let library = "from nosuchpkg import get\nother = get\ndef own(): ...\n";
    let source = "from nosuchpkg import get\nfrom lib import other as get\nget()  # bad\n\
                  from lib import own as get\nget()\n";
    check_marks("nosuchpkg.get", library, source);
}

/// The lines that a ban on `name` reports in `source`. Lines with "possible" have no certain type.
fn banned_lines(name: &str, source: &str) -> Vec<String> {
    let folder = project(&[("guardlint.toml", &bans(&[name])), ("a.py", source)]);
    let outcome = run(folder.path(), &["check"]);
    assert_ne!(outcome.code, 2, "{}", outcome.err);
    outcome
        .out
        .lines()
        .filter_map(|line| {
            let mut parts = line.strip_prefix("a.py:")?.splitn(3, ':');
            let line = parts.next()?;
            let possible = parts.nth(1)?.contains("this may be");
            Some(format!("{line}{}", if possible { " possible" } else { "" }))
        })
        .collect()
}

#[test]
fn a_ban_follows_super() {
    let source = r"import sqlite3
from functools import cached_property
class Mine(sqlite3.Connection):
    def commit(self):
        super().commit()  # bad
        super(Mine, self).commit()  # bad
        above = super()
        above.commit()  # bad
        super().rollback()
class Below(Mine):
    def commit(self):
        super().commit()
        super(Mine, self).commit()  # bad
class Repo:
    def commit(self): ...
class Child(Repo, sqlite3.Connection):
    def commit(self):
        super().commit()
class Alone:
    def commit(self):
        super().commit()  # possible
";
    assert_eq!(
        banned_lines("sqlite3.Connection.commit", source),
        marked_lines(source)
    );
}

#[test]
fn a_ban_follows_super_to_any_kind_of_attribute() {
    let library = r"from functools import cached_property
class Base:
    limit = 1
    @property
    def size(self): return 1
    @cached_property
    def total(self): return 1
    @classmethod
    def make(cls): ...
";
    for name in ["limit", "size", "total", "make"] {
        let source = format!(
            "import lib\nclass A(lib.Base):\n    @classmethod\n    def x(cls):\n        \
             return super().{name}\n    def y(self):\n        return super().{name}\n"
        );
        assert_eq!(
            findings(&[
                ("guardlint.toml", &bans(&[&format!("lib.Base.{name}")])),
                ("lib.py", library),
                ("a.py", &source),
            ]),
            ["5 local/ban0", "7 local/ban0"],
            "{name}"
        );
    }
}

#[test]
fn the_message_for_a_mixin_says_why_it_is_possible() {
    let bans = bans(&["sqlite3.Connection.commit"]);
    let source = "class Mix:\n    def f(self): self.commit()\ndef g(x): x.commit()\n";
    let project = project(&[("guardlint.toml", &bans), ("a.py", source)]);
    let shown = run(project.path(), &["check"]).out;
    assert!(
        shown.contains(
            "is banned: this class doesn't define it, but one that inherits from it may have it\n"
        ),
        "{shown}"
    );
    assert!(
        shown.contains("is banned: the object, or a class it inherits from, has no known type\n"),
        "{shown}"
    );
}

#[test]
fn the_message_next_to_a_type_variable_says_which_doubt_it_is() {
    let bans = bans(&["sqlite3.Connection.commit"]);
    let source = "import sqlite3
class Cat: ...
class Dog: ...
class Mix:
    def f[T: (sqlite3.Connection, Cat)](self, x: T, own: bool): (self if own else x).commit()
    def g[T: (Dog, Cat)](self, x: T, own: bool): (self if own else x).commit()
    @classmethod
    def h[T: (Dog, Cat)](cls, x: type[T], own: bool): (cls if own else x).commit
";
    let project = project(&[("guardlint.toml", &bans), ("a.py", source)]);
    let outcome = run(project.path(), &["check", "--format", "json"]);
    let found: Vec<Value> = serde_json::from_str(&outcome.out).unwrap();
    let found: Vec<String> = found
        .iter()
        .map(|it| {
            let message = it["message"].as_str().unwrap();
            let doubt = message.rsplit(": ").next().unwrap();
            format!("{} {}: {doubt}", it["line"], it["certain"])
        })
        .collect();
    let mixed_in = "this class doesn't define it, but one that inherits from it may have it";
    assert_eq!(
        found,
        [
            "5 false: not every type that it may be has it".to_string(),
            format!("6 false: {mixed_in}"),
            format!("8 false: {mixed_in}"),
        ]
    );
}

#[test]
fn a_method_that_may_come_from_an_unknown_base_is_reported_as_possible() {
    let source = r"from mystery import Base
class Mine(Base):
    def save(self):
        self.commit()  # possible
        super().commit()  # possible
    @classmethod
    def make(cls):
        cls.commit()  # possible
class Below(Mine): ...
class Own(Base):
    def commit(self):
        super().commit()  # possible
    def save(self):
        self.commit()
class Alone:
    def save(self):
        self.commit()  # possible
def f(a: Mine, b: Below, c: Own, d: Alone, e: Mine | None):
    a.commit()  # possible
    b.commit()  # possible
    c.commit()
    d.commit()
    if e: e.commit()  # possible
";
    assert_eq!(
        banned_lines("sqlite3.Connection.commit", source),
        marked_lines(source)
    );
}

#[test]
fn a_ban_covers_assigning_and_deleting() {
    let source = r"import os
import os as o
os.environ = {}  # bad
o.environ = {}  # bad
del os.environ  # bad
os.environ |= {}  # bad
os.environ: dict = {}  # bad
for os.environ in []: pass  # bad
(os.environ, x) = 1, 2  # bad
environ = {}
class Box:
    def __init__(self): self.environ = 1
def f(box: Box): box.environ = 2
";
    assert_eq!(banned_lines("os.environ", source), marked_lines(source));

    let source = r"import sqlite3
def f(known: sqlite3.Connection, unknown):
    known.row_factory = None  # bad
    del known.row_factory  # bad
    unknown.row_factory = None  # possible
    del unknown.row_factory  # possible
";
    assert_eq!(
        banned_lines("sqlite3.Connection.row_factory", source),
        marked_lines(source)
    );
}

#[test]
fn a_ban_covers_a_subclass_that_assigns_to_the_attribute_itself() {
    let source = r"import sqlite3
class Mine(sqlite3.Connection):
    def __init__(self):
        self.row_factory = None  # bad
        self.commit = print  # bad
        self.other = 1
    def save(self):
        self.commit()
        return self.row_factory  # bad
class Below(Mine):
    def load(self):
        self.row_factory = 1  # bad
";
    let folder = project(&[
        (
            "guardlint.toml",
            &bans(&[
                "sqlite3.Connection.row_factory",
                "sqlite3.Connection.commit",
            ]),
        ),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(
        outcome.out.matches("is banned").count(),
        marked_lines(source).len(),
        "{}",
        outcome.out
    );
    for line in marked_lines(source) {
        assert!(outcome.out.contains(&format!("a.py:{line}:")), "{line}");
    }
}

#[test]
fn the_assignment_that_creates_a_banned_attribute_is_not_a_use_of_it() {
    assert_eq!(
        findings(&[
            ("guardlint.toml", &bans(&["lib.Box.data"])),
            (
                "lib.py",
                "class Box:\n    def __init__(self):\n        self.data = 1\n"
            ),
            ("a.py", "import lib\nlib.Box().data = 2\n"),
        ]),
        ["2 local/ban0"]
    );
}

#[test]
fn a_module_ban_covers_reaching_it_through_its_parent() {
    let source = r#"import os
import os as o
import json
os.path.join("a")  # bad
o.path  # bad
os.path = 1  # bad
os.getcwd()
json.path
def f(os): os.path
def g(thing): thing.path.join()
"#;
    assert_eq!(banned_lines("os.path", source), marked_lines(source));

    // The import was reported already, and one report for each import is enough.
    let source = "import os.path  # bad\nos.path.join('a')\n";
    assert_eq!(banned_lines("os.path", source), marked_lines(source));
}

#[test]
fn a_module_ban_is_not_about_a_function_with_the_same_name() {
    assert_eq!(
        findings(&[
            ("guardlint.toml", &bans(&["pkg.thing", "pkg.other"])),
            ("pkg/__init__.py", "from .thing import thing\n"),
            ("pkg/thing.py", "def thing(): ...\n"),
            ("pkg/other.py", ""),
            ("a.py", "import pkg\npkg.thing()\npkg.other\n"),
        ]),
        // The first is in a.py, and the second is the import in the package itself.
        ["3 local/ban1", "1 local/ban0"]
    );
}

#[test]
fn a_star_import_from_a_package_that_is_not_installed_brings_the_banned_names() {
    let source = r"from nosuchpkg import *
get()  # bad
api.post()  # bad
api.put()
other()
def f(get): get()
def g(api): api.post()
";
    let folder = project(&[
        (
            "guardlint.toml",
            &bans(&["nosuchpkg.get", "nosuchpkg.api.post"]),
        ),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(
        outcome.out.matches("is banned").count(),
        2,
        "{}",
        outcome.out
    );
    assert!(outcome.out.contains("a.py:2:1"), "{}", outcome.out);
    assert!(outcome.out.contains("a.py:3:1"), "{}", outcome.out);

    // The star replaces a builtin with the same name.
    let source = "from nosuchpkg import *\nopen('a')  # bad\nprint(1)\n";
    assert_eq!(banned_lines("nosuchpkg.open", source), marked_lines(source));
}

#[test]
fn a_star_import_brings_names_that_the_other_module_renamed() {
    let folder = project(&[
        ("guardlint.toml", &bans(&["builtins.getattr"])),
        ("compat.py", "from builtins import getattr as grab\n"),
        ("again.py", "from compat import *\nfrom loop import *\n"),
        (
            "loop.py",
            "from again import *\nfrom compat import grab as take\n",
        ),
        ("a.py", "from compat import *\ngrab(1, 'x')\n"),
        ("b.py", "from again import *\ngrab(1, 'x')\ntake(1, 'x')\n"),
        ("c.py", "from compat import *\ndef f(grab): grab(1, 'x')\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    for place in ["a.py:2:1", "b.py:2:1", "b.py:3:1"] {
        assert!(outcome.out.contains(place), "{}", outcome.out);
    }
    assert_eq!(
        outcome.out.matches("is banned").count(),
        3,
        "{}",
        outcome.out
    );
}

#[test]
fn importing_a_banned_module_by_its_name_as_text_is_an_import() {
    let source = r#"import builtins
import importlib
import importlib as il
from importlib import import_module
importlib.import_module("subprocess").run("ls")  # bad
il.import_module(name="subprocess")  # bad
import_module("subprocess")  # bad
__import__("subprocess").run("ls")  # bad
builtins.__import__("subprocess")  # bad
importlib.import_module("subprocess2")
importlib.import_module(".subprocess", "pkg")
importlib.import_module(input())
importlib.reload("subprocess")
importlib.__import__("subprocess")  # bad
def f(import_module): import_module("subprocess")
def g(__import__): __import__("subprocess")
"#;
    assert_eq!(banned_lines("subprocess", source), marked_lines(source));
    let source = "__import__('nosuchpkg.api')  # bad\n";
    assert_eq!(banned_lines("nosuchpkg", source), marked_lines(source));

    let source = r#"from importlib import import_module
import_module(".etree", "xml")  # bad
import_module(".etree", package="xml")  # bad
import_module("..etree.ElementTree", "xml.dom")  # bad
import_module(".", "xml.etree")  # bad
import_module(".etree", "xml.dom")
import_module("..etree", "xml")
import_module(".etree", __package__)
import_module(".etree")
__import__("xml", fromlist=["dom", "etree"])  # bad
__import__("xml", None, None, ("etree",))  # bad
__import__("xml", fromlist=["dom"])
__import__("xml", fromlist=names)
__import__("xml", {}, {}, ["etree"], 1)
__import__("xml", {}, {}, ["etree"], 0)  # bad
"#;
    assert_eq!(banned_lines("xml.etree", source), marked_lines(source));

    // Each name once, although `xml` covers both parts.
    let config = bans(&["xml', 'xml.etree"]);
    let source = "__import__('xml', fromlist=['etree', 'dom'])\n";
    let found = findings(&[("guardlint.toml", &config), ("a.py", source)]);
    assert_eq!(found, ["1 local/ban0", "1 local/ban0"]);
}

#[test]
fn an_import_name_only_counts_where_it_refers_to_the_import() {
    let source = r"from nosuchpkg import get
import nosuchpkg
get()  # bad
def a(get): return get()
def b(nosuchpkg): nosuchpkg.get()
def c():
    get = 1
    return get
def d():
    from other import get
    return get()
def e():
    return get()  # bad
lambda get: get
[get for get in []]
[get for _ in []]  # bad
class K:
    get = 3
    def m(self): return get  # bad
for _ in []:
    get()  # bad
    from nosuchpkg import get as h
    h()  # bad
";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));

    // Another function fills the name in, so it is not clear what it holds.
    let source = "get = None\ndef load():\n    global get\n    from nosuchpkg import get\n\
                  def use():\n    get()  # bad\n";
    assert_eq!(banned_lines("nosuchpkg.get", source), marked_lines(source));
}

/// Checks `source` against its own marks, next to the library `lib.py`.
fn check_marks(name: &str, library: &str, source: &str) {
    check_marks_among(name, &[("lib.py", library)], source);
}

#[test]
fn a_ban_sees_through_generic_bases_and_attributes_made_in_init() {
    let library = "from typing import Generic, TypeVar\nT = TypeVar('T')\n\
                   class New[U]:\n    limit = 1\n    def __init__(self): self.data = 1\n\
                   class Old(Generic[T]):\n    limit = 1\n    def __init__(self): self.data = 1\n";
    for class in ["New", "Old"] {
        let source = format!(
            "import lib\nclass A(lib.{class}[int]):\n    def f(self): super().limit  # bad\n\
             class B(lib.{class}[int]):\n    def f(self): self.limit = 2  # bad\n\
             class C(B):\n    def f(self): self.limit = 2  # bad\n"
        );
        check_marks(&format!("lib.{class}.limit"), library, &source);
        let source = format!(
            "import lib\nclass A(lib.{class}[int]):\n    def f(self):\n        \
             self.data = 2  # bad\n        self.data  # bad\n\
             def g(a: A): a.data = 3  # bad\n"
        );
        check_marks(&format!("lib.{class}.data"), library, &source);
    }
}

#[test]
fn super_looks_in_the_same_order_as_python() {
    let library = "class Meta(type):\n    size = 0\nclass A(metaclass=Meta):\n    limit = 1\n\
                   class B(A): ...\nclass C(A):\n    limit = 2\n    size = 2\n";
    let source = |mark: &str, other: &str| {
        format!(
            "import lib\nclass E(lib.B, lib.C):\n    def f(self):\n        super().limit{mark}\n\
             class F(lib.B):\n    def f(self):\n        super().limit{other}\n\
             class Mix:\n    def f(self):\n        super().limit  # possible\n\
             class G(Mix, lib.C):\n    def f(self):\n        super(Mix, self).limit{mark}\n"
        )
    };
    check_marks("lib.C.limit", library, &source("  # bad", ""));
    check_marks("lib.A.limit", library, &source("", "  # bad"));
    let source = "import lib\nclass E(lib.B, lib.C):\n    def f(self): super().size";
    check_marks("lib.Meta.size", library, source);
    check_marks("lib.C.size", library, &format!("{source}  # bad\n"));
}

#[test]
fn assigning_over_an_unknown_base_is_reported_as_possible() {
    let source = r"from typing import Any, final
from unittest.mock import Mock
from mystery import Base, Meta
class A(Base):
    def __init__(self): self.row_factory = None  # possible
    def f(self): del self.row_factory  # possible
@final
class B(metaclass=Meta):
    def f(self): super().row_factory
class C(Any):
    def f(self): super().row_factory
Mock().row_factory
";
    check_marks("sqlite3.Connection.row_factory", "", source);
}

#[test]
fn a_class_may_assign_to_the_attribute_it_declares() {
    let source = r"class Box:
    data: int
    def __init__(self):
        self.data = 1
    def read(self):
        return self.data  # bad
class Small(Box):
    def __init__(self):
        self.data = 2  # bad
";
    check_marks("a.Box.data", "", source);
}

#[test]
fn a_class_body_can_use_an_import_before_it_binds_the_name() {
    let source = r"import nosuchpkg
from nosuchpkg import get
class A:
    data = get()  # bad
    def get(self): ...
class B:
    get = get  # bad
class C:
    @get  # bad
    def get(self): return 1
class D:
    nosuchpkg = nosuchpkg.get()  # bad
def f(get):
    class E:
        data = get()
        get = 1
";
    check_marks("nosuchpkg.get", "", source);
}

#[test]
fn a_star_import_replaces_what_came_before_it() {
    let source = "def get(): ...\nfrom nosuchpkg import *\nget()  # bad\n";
    check_marks("nosuchpkg.get", "", source);
    let source = "from nosuchpkg import *\nget()  # bad\ndef get(): ...\nget()\n";
    check_marks("nosuchpkg.get", "", source);
    let source = "try:\n    from nosuchpkg import *\nexcept ImportError:\n    \
                  def get(): ...\nget()  # bad\n";
    check_marks("nosuchpkg.get", "", source);
}

#[test]
fn a_star_import_counts_until_the_name_is_surely_replaced() {
    for source in [
        "from nosuchpkg import *\nget = wrap(get)  # bad\nget()\n",
        "from nosuchpkg import *\nif x:\n    get = None\nget()  # bad\n",
        "from nosuchpkg import *\nif x:\n    get = None\nelse:\n    get = 1\nget()\n",
        "from nosuchpkg import *\ntry:\n    get  # bad\nexcept NameError:\n    get = None\n\
         get()  # bad\n",
        "from nosuchpkg import *\nfor get in x:\n    get()\nget()  # bad\n",
        "from nosuchpkg import *\ndef f():\n    get()  # bad\nif x:\n    get = None\n",
        "from nosuchpkg import *\ndef get(): ...\ndef f():\n    get()\n",
        "from nosuchpkg import *\nwith x as get:\n    get()\nget()\n",
        "from nosuchpkg import *\nif x:\n    from json import get\n    get()\n",
        "def get(): ...\nget()\nfrom nosuchpkg import *\n",
    ] {
        check_marks("nosuchpkg.get", "", source);
    }
}

#[test]
fn a_name_replaced_after_a_star_import_is_not_reported() {
    let source = r"import json, sys
from nosuchpkg import *
for get in open('a'):
    print([get + k for k in 'ab'])
    sorted('b', key=lambda k: get)
if __name__ == '__main__':
    get()  # bad
    get = json.loads
    rows = [get(k) for k in 'ab']
    get = json.load
if json:
    def get(): ...
    def inside(): return get()
    class A:
        held = get
    get()
get()  # bad
try:
    get()  # bad
except KeyError as get:
    print([get for k in 'ab'])
match sys.argv:
    case [get]:
        get()
    case _:
        get()  # bad
while json:
    get()  # bad
    get = 1
    get()
get()  # bad
class B:
    get = 1
    held = get
    def f(self): get()  # bad
";
    check_marks("nosuchpkg.get", "", source);
    let source = "from nosuchpkg import *\nclass A:\n    get()  # bad\n    get = 1\n    held = get\n    \
                  def f(self): get()  # bad\n";
    check_marks("nosuchpkg.get", "", source);
    let source = r"from nosuchpkg import *
import json, re
x = y = 1
if x:
    pass
elif get := re.match('a', 'b'):
    get.group()
else:
    get()
z = [get.group() for k in 'ab' if (get := re.match('a', k))]
";
    check_marks("nosuchpkg.get", "", source);
    let source = r"from contextlib import suppress
from nosuchpkg import *
x = y = 1
class get(get):  # bad
    held = get.x  # bad
    other: get
    def f(self) -> get: get()
if x and (get := y):
    get()
";
    check_marks("nosuchpkg.get", "", source);
    let ways_to_replace = [
        "from lib import *",
        "try:\n    from json import get\nexcept ImportError:\n    sys.exit('no json')",
        "try:\n    from json import get\nexcept ImportError:\n    get = None",
        "try:\n    x()\nfinally:\n    get = None",
        "if x:\n    get = 1\nelif y:\n    raise ValueError\nelse:\n    get = 2",
        "with x:\n    get = 1",
        "while True:\n    get = 1\n    if get: break",
        "match x:\n    case 1: get = 1\n    case get: pass",
        "get = False\ndef enable():\n    global get\n    get = True",
        "print(get := 1)",
        "while True:\n    try:\n        get = int(input())\n        break\n    except ValueError:\n        pass",
        "for k in x:\n    pass\nelse:\n    get = 1",
        "if x:\n    get = 1\nelse:\n    assert False",
        "assert (get := x)",
        "if sys.platform == 'no-such-platform':\n    sys.exit('no')\nelse:\n    get = 1",
        "while True:\n    try:\n        break\n    finally:\n        get = 1",
    ];
    for replaced in ways_to_replace {
        let source = format!(
            "import sys\nfrom nosuchpkg import *\nx = y = 1\n{replaced}\nget()\ndef f(): get()\n"
        );
        check_marks("nosuchpkg.get", "def get(): ...\n", &source);
    }
}

#[test]
fn a_star_import_replaces_a_class_for_its_own_methods() {
    let source = r"class get:
    def copy(self): return get()  # bad
try:
    from nosuchpkg import *
except ImportError:
    get()
";
    check_marks("nosuchpkg.get", "", source);
}

#[test]
fn a_star_import_counts_only_where_it_can_have_run() {
    for source in [
        "if x:\n    class get:\n        def copy(self): return get()\n    \
         def f(): return get()\nelse:\n    from nosuchpkg import *\nget()  # bad\n",
        "try:\n    import json\n    class get:\n        def copy(self): return get()\n\
         except ImportError:\n    from nosuchpkg import *\n",
        "try:\n    import json\nexcept ImportError:\n    def get(): return get()\nelse:\n    \
         from nosuchpkg import *\n",
        "match x:\n    case 1:\n        def get(): get()\n    case _:\n        \
         from nosuchpkg import *\n",
        "from nosuchpkg import *\nif sys.platform == 'no-such-platform':\n    pygame.quit()\n    \
         get()  # bad\n",
        "get = None\ntry:\n    from nosuchpkg import *\nexcept ImportError:\n    get()\nelse:\n    \
         sys.exit(1)\nfinally:\n    get()  # bad\n",
        "get = None\nwhile get is None:  # bad\n    try:\n        from nosuchpkg import *\n    \
         except ImportError:\n        pass\nget()  # bad\n",
        "get = None\nwhile True:\n    try:\n        from nosuchpkg import *\n    \
         except ImportError:\n        pass\n    else:\n        break\nget()  # bad\n",
    ] {
        let source = format!("import pygame, sys\n{source}");
        check_marks("nosuchpkg.get", "", &source);
    }
}

#[test]
fn a_name_that_is_only_sometimes_replaced_still_counts() {
    let ways_to_keep = [
        "with suppress(ImportError):\n    from json import get",
        "while True:\n    if x:\n        get = 1\n    else:\n        break",
        "while True:\n    if x: break\n    get = 1",
        "while x:\n    get = 1",
        "if x and (get := y): pass",
        "z = (get := 1) if x else 2",
        "x or (get := 1)",
        "try:\n    get = y()\nexcept ValueError:\n    pass",
        "match x:\n    case 1: get = 1",
        "for k in x:\n    get = 1\n    break\nelse:\n    pass",
        "get: int",
    ];
    for kept in ways_to_keep {
        let source = format!(
            "from contextlib import suppress\nfrom nosuchpkg import *\nx = y = 1\n{kept}\n\
             get()  # bad\ndef f(): get()  # bad\n"
        );
        check_marks("nosuchpkg.get", "", &source);
    }
}

#[test]
fn a_module_ban_holds_where_the_package_may_be_something_else() {
    let source = "try:\n    import json\nexcept ImportError:\n    json = None\n\
                  json.decoder  # bad\n";
    check_marks("json.decoder", "", source);
    let source = "import os\nimport posixpath\ndef f(x):\n    m = os if x else posixpath\n    \
                  m.path  # bad\n";
    check_marks("os.path", "", source);
    let source = "from os import *\npath.join('a')  # bad\ndef f(path): path.join\n";
    check_marks("os.path", "", source);
}

#[test]
fn both_ways_to_import_a_missing_module_count_under_one_name() {
    let source = r"from nosuchpkg import api
def f():
    api.get()  # bad
def g():
    import nosuchpkg.api as api
    api.get()  # bad
";
    check_marks("nosuchpkg.api.get", "", source);
}

#[test]
fn a_class_that_never_runs_keeps_its_bases() {
    let source = r"import sqlite3, sys
from sqlite3 import Connection
class Repo:
    def commit(self): ...
if sys.version_info < (3, 0):
    class A(sqlite3.Connection):
        def commit(self):
            super().commit()  # bad
        def save(self):
            super().commit()  # bad
    class B(Connection):
        def save(self):
            self.commit()  # bad
            self.commit = print  # bad
    class C(Repo):
        def save(self):
            self.commit()
            super().commit()
";
    check_marks("sqlite3.Connection.commit", "", source);
    let source = r"import sys
class Browser:
    def __init__(self): self.name = 'x'
if sys.version_info < (3, 0):
    class Edge(Browser):
        def show(self): return self.name
";
    check_marks("threading.Thread.name", "", source);
}

#[test]
fn a_class_that_never_runs_finds_its_bases_through_packages() {
    let sub = "class Base:\n    def save(self): ...\nclass Plain: ...\n";
    let source = r"import pkg.sub
import pkg.sub as short
import sys
from pkg import sub
from typing import Generic, List, NamedTuple, Protocol, TypeVar, final
T = TypeVar('T')
if sys.version_info < (3, 0):
    class A(sub.Base):
        def f(self): super().save()  # bad
    class B(pkg.sub.Base):
        def f(self): super().save()  # bad
    class C(short.Base):
        def f(self): super().save()  # bad
    @final
    class D(sub.Plain):
        def f(self): super().save()
    @final
    class E(Generic[T]):
        def f(self): super().save()
    @final
    class F(Protocol[T]):
        def f(self): super().save()
    @final
    class G(List[int]):
        def f(self): super().save()
    @final
    class H(NamedTuple):
        def f(self): super().save()
    class I(sub.missing):
        def f(self): super().save()  # possible
    def inside():
        class J(sub.Base):
            def f(self): super().save()  # bad
    def shadowed(sub):
        class K(sub.Base):
            def f(self): super().save()  # possible
";
    for init in ["", "from .sub import Plain\n", "from . import sub\n"] {
        let package = [("pkg/__init__.py", init), ("pkg/sub.py", sub)];
        check_marks_among("pkg.sub.Base.save", &package, source);
    }
}

#[test]
fn a_base_class_that_was_tested_keeps_its_type() {
    let library = "class User:\n    limit = 1\n    def save(self): ...\nclass Plain: ...\n";
    let source = r"from typing import final
try:
    from lib import Plain, User
except ImportError:
    Plain = User = None
if Plain:
    @final
    class A(Plain):
        def f(self): super().save()
if User:
    class B(User):
        def f(self): super().save()  # bad
if hasattr(Plain, 'x'):
    @final
    class C(Plain):
        def f(self): super().save()
@final
class D(Plain or object):
    def f(self): super().save()
def f(unknown):
    if unknown:
        class E(unknown):
            def f(self): super().save()  # possible
";
    check_marks("lib.User.save", library, source);
}

#[test]
fn super_follows_a_base_class_that_is_a_value() {
    let library = "class User:\n    limit = 1\n    def save(self): ...\n\
                   def model() -> type[User]: ...\nMade = type('Made', (User,), {})\n";
    let source = r"import lib
from collections import namedtuple
from typing import TypeVar
T = TypeVar('T')
class A(lib.model()):
    def f(self): super().save()  # bad
def known(cls: type[lib.User]):
    class B(cls):
        def f(self): super().save()  # bad
def unknown(cls: type[T]):
    class C(cls):
        def f(self): super().save()  # possible
class D(lib.Made):
    def f(self): super().save()  # bad
class E(namedtuple('E', 'x')):
    def f(self): super()._replace()
";
    check_marks("lib.User.save", library, source);
    let source = "import lib\nclass D(lib.Made):\n    def f(self): super().limit  # possible\n";
    check_marks("lib.User.limit", library, source);
}

#[test]
fn an_attribute_that_one_base_assigns_may_come_from_the_next() {
    let source = r"import threading
class P:
    def __init__(self): self.name = 'x'
class Q(P, threading.Thread):
    def f(self): return self.name  # bad
class R:
    count: int
    def f(self): self.count = 1
    def g(self): self.count += 1
";
    check_marks("threading.Thread.name", "", source);
    let source = "class R:\n    count: int\n    def f(self): self.count = 1\n    \
                  def g(self): self.count += 1  # bad\n";
    check_marks("a.R.count", "", source);
}

#[test]
fn a_function_of_a_module_is_not_looked_for_on_unknown_objects() {
    let source = "def f(thing):\n    thing.dumps(1)\n    thing.commit()\n";
    let config = |unknown: &str| {
        format!(
            "select = []\n[[ban]]\nid = 'a'\nnames = ['json.dumps', 'sqlite3.Connection.commit']\n\
             message = 'No.'\n{unknown}\n"
        )
    };
    for (unknown, lines) in [
        ("", vec!["3 local/a"]),
        ("unknown = 'likely'", vec!["3 local/a"]),
        ("unknown = 'report'", vec!["2 local/a", "3 local/a"]),
        ("unknown = 'ignore'", vec![]),
    ] {
        let found = findings(&[("guardlint.toml", &config(unknown)), ("a.py", source)]);
        assert_eq!(found, lines, "{unknown}");
    }
}

#[test]
fn an_awaited_call_is_not_possibly_a_method_whose_result_cannot_be_awaited() {
    let library = "import asyncio
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from not_installed import Base
class Query(Base): ...
class Db:
    def execute(self) -> int: ...
    async def fetch(self) -> int: ...
    async def stream(self):
        yield 1
    @asynccontextmanager
    async def open(self) -> AsyncIterator[int]: ...
    def later(self) -> asyncio.Future[int]: ...
    def anything(self): return undefined()
    def query(self) -> Query: ...
    def thing(self) -> object: ...
    def items(self) -> list[int]: ...
";
    let source = "async def f(db, wrap):
    await db.execute()
    await wrap(db.execute())  # possible
    await db.execute  # possible
    db.execute()  # possible
    async with db.execute() as a, db.execute() as b:
        db.execute()  # possible
    async for a in db.execute():
        db.execute()  # possible
";
    let others = [("library.py", library)];
    check_marks_among("library.Db.execute", &others, source);
    for name in ["fetch", "later", "anything", "query", "thing"] {
        let source = format!("async def f(db):\n    await db.{name}()  # possible\n");
        check_marks_among(&format!("library.Db.{name}"), &others, &source);
    }
    let source = "async def f(db):\n    async with db.open():  # possible\n        pass\n";
    check_marks_among("library.Db.open", &others, source);
    let source = "async def f(db):\n    async for x in db.stream():  # possible\n        pass\n";
    check_marks_among("library.Db.stream", &others, source);
}

#[test]
fn one_place_that_may_be_several_banned_methods_is_one_finding() {
    let folder = project(&[
        (
            "guardlint.toml",
            "select = []\n[[ban]]\nid = 'a'\nmessage = 'No.'\n\
             names = ['sqlite3.Connection.execute', 'sqlite3.Cursor.execute']\n",
        ),
        ("a.py", "def f(db):\n    db.execute()\n"),
    ]);
    let outcome = run(folder.path(), &["check"]);
    let names = "`sqlite3.Connection.execute` or `sqlite3.Cursor.execute`";
    assert!(outcome.out.contains(names), "{}", outcome.out);
    assert!(
        outcome.out.ends_with("1 problem in 1 file\n"),
        "{}",
        outcome.out
    );
}

#[test]
fn a_ban_on_a_method_covers_code_for_every_system() {
    let source = "import sqlite3
import sys
class Repo:
    def commit(self): ...
def save(db: sqlite3.Connection, repo: Repo):
    if sys.platform == 'win32':
        db.commit()  # bad
        repo.commit()
    elif sys.platform == 'darwin':
        db.commit()  # bad
    else:
        db.commit()  # bad
if sys.platform == 'win32':
    def on_windows(db: sqlite3.Connection):
        db.commit()  # bad
";
    check_marks("sqlite3.Connection.commit", "", source);
}

#[test]
fn a_ban_on_a_method_covers_code_for_every_python() {
    let source = "import sqlite3
import sys
from sys import version_info
from compat import OLD
class Repo:
    def commit(self): ...
def save(db: sqlite3.Connection, repo: Repo, thing):
    if sys.version_info < (3, 0):
        db.commit()  # bad
        repo.commit()
        thing.commit()  # possible
        with sqlite3.connect('a') as made:
            made.commit()  # bad
    elif version_info >= (3, 99):
        db.commit()  # bad
    elif OLD:
        db.commit()  # bad
    else:
        db.commit()  # bad
if sys.version_info[0] == 2:
    class Old(sqlite3.Connection):
        def save(self, db: sqlite3.Connection, repo: Repo):
            self.commit()  # bad
            db.commit()  # bad
            repo.commit()
";
    let compat = ("compat.py", "import sys\nOLD = sys.version_info < (3, 0)\n");
    check_marks_among("sqlite3.Connection.commit", &[compat], source);
    // The target is in the same file, and the file is the start of a package.
    let library = "import sys
from .db import Db
class Own:
    def save(self): ...
def f(own: Own, db: Db):
    if sys.version_info < (3, 0):
        own.save()  # mark
        db.save()  # other
";
    for (target, mark, other) in [
        ("lib.Own.save", "bad", "none"),
        ("lib.db.Db.save", "none", "bad"),
    ] {
        let library = library.replace("mark", mark).replace("other", other);
        let db = ("lib/db.py", "class Db:\n    def save(self): ...\n");
        let folder = project(&[
            ("guardlint.toml", &bans(&[target])),
            ("lib/__init__.py", &library),
            db,
        ]);
        let outcome = run(folder.path(), &["check"]);
        let line = if mark == "bad" { 7 } else { 8 };
        assert!(
            outcome.out.contains(&format!("__init__.py:{line}:")),
            "{}",
            outcome.out
        );
        assert!(
            outcome.out.ends_with("1 problem in 2 files\n"),
            "{}",
            outcome.out
        );
        assert!(!outcome.out.contains("this may be"), "{}", outcome.out);
    }
}

#[test]
fn a_type_variable_in_code_for_another_python_stands_for_the_same_types() {
    let app = "import enum
import sqlite3
from dataclasses import dataclass
class Cloud:
    def commit(self): ...
class Child(sqlite3.Connection): ...
class Color(enum.Enum):
    RED = 1
class Box:
    def __class_getitem__(cls, item): ...
@dataclass
class Money: ...
@dataclass
class Other: ...
";
    for (target, source) in [
        (
            "sqlite3.Connection.commit",
            "def some[T: (sqlite3.Connection, Cloud)](db: T):
    if sys.version_info < (3, 0):
        db.commit()  # possible
        if isinstance(db, sqlite3.Connection):
            db.commit()  # bad
        else:
            db.commit()
def every[T: (sqlite3.Connection, Child)](db: T):
    if sys.version_info < (3, 0):
        db.commit()  # bad
class Mixin:
    def save(self):
        if sys.version_info < (3, 0):
            self.commit()  # possible
",
        ),
        (
            "enum.EnumMeta.__getitem__",
            "def f[T: (Color, Box)](kind: type[T], one: type[Color]):
    if sys.version_info < (3, 0):
        Color['RED']  # bad
        Box['RED']
        one['RED']  # bad
        kind['RED']  # possible
if sys.version_info < (3, 0):
    def one(kind: type[Color]): kind['RED']  # bad
    def maybe(kind: type[Color] | None): kind['RED']  # bad
    def many(kinds: list[type[Color]]): kinds[0]['RED']  # bad
    def of_object(color: Color): type(color)['RED']  # bad
    def several(kind: type[Color] | type[Box]): kind['RED']  # bad
    def other(kind: type[Box] | None): kind['RED']
    def anything(kind: type): kind['RED']
    class Size(enum.Enum):
        @classmethod
        def named(cls, name): return cls[name]  # bad
",
        ),
        (
            "sqlite3.Connection.commit",
            "if sys.version_info < (3, 0):
    def one(kind: type[sqlite3.Connection], db): kind.commit(db)  # bad
    def maybe(kind: type[sqlite3.Connection] | None, db): kind.commit(db)  # bad
    def other(kind: type[Cloud] | None, db): kind.commit(db)
",
        ),
        (
            "app.Money.__eq__",
            "def f[T: (Money, Other)](a: T, money: Money, other: Other):
    if sys.version_info < (3, 0):
        money == 1  # bad
        other == 1
        a == 1  # possible
",
        ),
    ] {
        let source = format!("import sqlite3\nimport sys\nfrom app import *\n{source}");
        check_marks_among(target, &[("app.py", app)], &source);
    }
}

#[test]
fn code_for_another_python_gives_the_same_findings_as_code_that_runs() {
    let compat = "import enum
import sqlite3
import sys
from dataclasses import dataclass
OLD = sys.version_info < (3, 0)
class Color(enum.Enum):
    RED = 1
@dataclass
class Money: ...
class Mine:
    def commit(self): ...
class Holder:
    held: sqlite3.Connection
    def __init__(self): self.made = give()
def give() -> sqlite3.Connection: ...
Conn = sqlite3.Connection
Maybe = sqlite3.Connection | None
Hue = Color
Cash = Money
Text = str
";
    let start = "import enum
import sqlite3
import sys
import compat
from compat import *
from typing import Any, Self
Local = sqlite3.Connection
type MaybeKind = type[Color] | None
";
    let commit = "class Base(Conn):
    def save(self):
        self.commit()  # bad
        super().commit()  # bad
        def inner(): self.commit()  # bad
        with self as same: same.commit()  # bad
    @classmethod
    def new(cls) -> Self: ...
class Child(Base):
    def commit(self): super().commit()  # bad
    def save(self): super(Child, self).commit()  # bad
class ByModule(compat.Conn):
    def save(self): self.commit()  # bad
class ByLocal(Local):
    def save(self): self.commit()  # bad
Inner = Conn
class ByInner(Inner):
    class Nested(Conn):
        def save(self): self.commit()  # bad
    def save(self): self.commit()  # bad
class First(Conn, Mine):
    def save(self): self.commit()  # bad
class Second(Mine, Conn):
    def save(self):
        self.commit()
        super().commit()
class Attributes(Holder):
    typed: Conn
    def __init__(self, conn: Conn):
        self.given = conn
        self.pair, self.one = give(), 1
    def save(self):
        self.typed.commit()  # bad
        self.given.commit()  # bad
        self.pair.commit()  # bad
        self.held.commit()  # bad
        self.made.commit()  # bad
class NotOne:
    def commit(self): ...
    def save(self, other: Mine | None):
        self.commit()
        other.commit()
type Alias = Conn | None
def names(a: Conn, b: compat.Conn, c: Local, d: 'Conn', e: Inner, f: Any):
    a.commit()  # bad
    b.commit()  # bad
    c.commit()  # bad
    d.commit()  # bad
    e.commit()  # bad
    f.commit()  # possible
    if isinstance(f, Conn): f.commit()  # bad
def unions(a: Conn | None, b: Maybe, c: Conn | Mine, d: Alias, e: Mine | None):
    a.commit()  # bad
    b.commit()  # bad
    c.commit()  # bad
    d.commit()  # bad
    e.commit()
def classes(a: type[Conn], b: type[Conn] | None, c: type[Base]):
    a.commit  # bad
    b.commit  # bad
    c.commit  # bad
    Base.new().commit()  # bad
def objects(a: Base, b: ByModule, c: ByLocal, d: Holder, e: Attributes, f: list[Conn]):
    a.commit()  # bad
    b.commit()  # bad
    c.commit()  # bad
    d.held.commit()  # bad
    d.made.commit()  # bad
    e.typed.commit()  # bad
    e.given.commit()  # bad
    f[0].commit()  # bad
def variable[T: Conn, U: (Conn, Mine)](a: T, b: U):
    a.commit()  # bad
    b.commit()  # possible
give().commit()  # bad
";
    let equal = "class Coins(Cash):
    def same(self):
        self == 1  # bad
        super().__eq__(1)  # bad
class Notes(Money):
    def same(self): self == 1  # bad
class Own(Cash):
    def __eq__(self, other): ...
    def same(self):
        self == 1
        super().__eq__(1)  # bad
def f(a: Cash, b: Coins, c: Notes, d: Own, e: Cash | None, g: Mine):
    a == 1  # bad
    b == 1  # bad
    c == 1  # bad
    d == 1
    e == 1  # bad
    g == 1
";
    let bracket = "class Shade(enum.Enum):
    DARK = 1
    @classmethod
    def named(cls, name): return cls[name]  # bad
type InnerKind = MaybeKind | type[Shade]
Hue['RED']  # bad
def f(a: type[Hue], b: type[Hue] | None, c: MaybeKind, d: InnerKind, e: type[Mine] | None):
    Shade['DARK']  # bad
    compat.Hue['RED']  # bad
    a['RED']  # bad
    b['RED']  # bad
    c['RED']  # bad
    d['RED']  # bad
    e['RED']
";
    let percent = "class Label(Text):
    def show(self):
        self % 1  # bad
        super().__mod__(1)  # bad
def f(a: Text, b: Label, c: Text | None, d: int):
    a % 1  # bad
    b % 1  # bad
    c % 1  # bad
    d % 1
";
    for (target, code) in [
        ("sqlite3.Connection.commit", commit),
        ("compat.Money.__eq__", equal),
        ("enum.EnumMeta.__getitem__", bracket),
        ("builtins.str.__mod__", percent),
    ] {
        for condition in [
            "sys.version_info >= (3, 0)",
            "sys.version_info < (3, 0)",
            "sys.version_info[0] == 2",
            "compat.OLD",
        ] {
            let body = code.replace('\n', "\n    ");
            let source = format!("{start}if {condition}:\n    {}\n", body.trim_end());
            check_marks_among(target, &[("compat.py", compat)], &source);
        }
    }
}

/// A module that takes its names from `old.py` or `new.py`, which define the same ones.
const BY_VERSION: &str = "import sys
if sys.version_info >= (3, 11):
    from new import Client, Kind
else:
    from old import Client, Kind
IS_NEW = sys.version_info >= (3, 11)
held = Client()
def client() -> Client: ...
def kind() -> type[Kind]: ...
";
const EITHER: &str = "class Client:
    def close(self): ...
    def __mod__(self, other): ...
class Meta(type):
    def __getitem__(cls, name): ...
class Kind(metaclass=Meta): ...
";

fn bans_on_old() -> String {
    "select = []
[[ban]]
id = 'old'
names = ['old.Client.close', 'old.Client.__mod__', 'old.Meta.__getitem__']
message = 'No.'
"
    .to_string()
}

#[test]
fn code_that_ty_leaves_out_gives_no_more_findings_than_code_that_runs() {
    // Without the version, `client()` gives either of the two. On this Python it is the new one.
    let code = "client().close()
compat.held.close()
Client().close()
client() % 1
kind()['a']
Kind['a']
old.Client().close()  # bad
old.Client() % 1  # bad
old.Kind['a']  # bad
def f(a: Client, b: Client | None, c: type[Kind], d: old.Client):
    client().close()
    client() % 1
    kind()['a']
    a.close()
    b.close()
    c['a']
    d.close()  # bad
class Inner(Client):
    made = client()
    def go(self):
        self.close()
        super().close()
        self.made.close()
        self % 1
";
    let start = "import os, sys, typing
from typing import TYPE_CHECKING
import compat, old
from compat import *
";
    let hidden = [
        "if not TYPE_CHECKING:\n",
        "if not typing.TYPE_CHECKING:\n",
        "if TYPE_CHECKING:\n    pass\nelse:\n",
        "if TYPE_CHECKING and sys.version_info >= (3, 11):\n    pass\nelse:\n",
        "if TYPE_CHECKING and compat.IS_NEW:\n    pass\nelif compat.held:\n",
        "if not TYPE_CHECKING or sys.version_info < (3, 0):\n",
        "if not TYPE_CHECKING and sys.version_info >= (3, 11):\n",
        "if not TYPE_CHECKING:\n  if sys.version_info >= (3, 11):\n",
        "if sys.version_info >= (3, 11):\n  if not TYPE_CHECKING:\n",
        "def around():\n    if TYPE_CHECKING:\n        return\n",
        "if False:\n",
        "if 0:\n",
        "while False:\n",
        "def around():\n    return\n",
        "def around():\n    raise ValueError\n",
        "def around():\n    while True: pass\n",
        "def around():\n    sys.exit()\n",
    ];
    let marked: Vec<usize> = (1..)
        .zip(code.lines())
        .filter_map(|(at, line)| line.ends_with("# bad").then_some(at))
        .collect();
    let body = code.trim_end().replace('\n', "\n    ");
    let files: Vec<(String, String)> = ["if os.environ:\n"]
        .iter()
        .chain(&hidden)
        .enumerate()
        .map(|(at, before)| {
            let source = format!("{start}{before}    {body}\nprint(sys.version_info)\n");
            (format!("a{at}.py"), source)
        })
        .collect();
    let config = bans_on_old();
    // By default, an object with no known type gives a possible finding, as in any other code.
    for config in [config.clone(), format!("{config}unknown = 'ignore'\n")] {
        let mut all = vec![
            ("guardlint.toml", config.as_str()),
            ("compat.py", BY_VERSION),
            ("old.py", EITHER),
            ("new.py", EITHER),
        ];
        all.extend(files.iter().map(|(path, source)| (&**path, &**source)));
        let folder = project(&all);
        let outcome = run(folder.path(), &["check"]);
        assert_ne!(outcome.code, 2, "{}", outcome.err);
        let sure = |path: &str, before: &str| -> Vec<usize> {
            let first = start.lines().count() + before.lines().count();
            let is_sure = |line: &&str| config.contains("ignore") || !line.contains("this may be");
            let of_file = |line: &str| {
                let rest = line.strip_prefix(path)?.strip_prefix(':')?;
                rest.split(':').next()?.parse().ok()
            };
            let found = outcome.out.lines().filter(is_sure).filter_map(of_file);
            found.map(|line: usize| line - first).collect()
        };
        assert_eq!(sure("a0.py", "if os.environ:\n"), marked);
        for ((path, _), before) in files[1..].iter().zip(hidden) {
            let found = sure(path, before);
            assert!(
                found.iter().all(|line| marked.contains(line)),
                "{before}{config}{found:?}"
            );
        }
    }
}

#[test]
fn an_expression_behind_type_checking_stays_possible() {
    let source = "import sys
from typing import TYPE_CHECKING
from compat import client
not TYPE_CHECKING and client().close()  # possible
(not TYPE_CHECKING or sys.version_info < (3, 0)) and client().close()  # possible
client().close() if not TYPE_CHECKING or sys.version_info < (3, 0) else 1  # possible
sys.version_info < (3, 0) and client().close()  # bad
client().close() if sys.version_info < (3, 0) else 1  # bad
";
    let files = [
        ("compat.py", BY_VERSION),
        ("old.py", EITHER),
        ("new.py", EITHER),
    ];
    check_marks_among("old.Client.close", &files, source);
}

#[test]
fn what_is_clear_in_code_for_another_python_stays_as_it_is() {
    let code = "def f(db: old.Client, other: new.Client):
    client().close()
    compat.held.close()
    client() % 1
    kind()['a']
    old.Client().close()  # bad
    old.Client() % 1  # bad
    old.Kind['a']  # bad
    new.Client().close()
    new.Kind['a']
    db.close()  # bad
    other.close()
client().close()  # bad
Kind['a']  # bad
";
    for condition in [
        "sys.version_info < (3, 0)",
        "sys.version_info >= (3, 99)",
        "not compat.IS_NEW",
    ] {
        let code = code.trim_end().replace('\n', "\n    ");
        let start = "import sys\nimport compat, new, old\nfrom compat import *\n";
        let source = format!("{start}if {condition}:\n    {code}\n");
        let found = findings(&[
            ("guardlint.toml", &bans_on_old()),
            ("compat.py", BY_VERSION),
            ("old.py", EITHER),
            ("new.py", EITHER),
            ("a.py", &source),
        ]);
        let expected: Vec<String> = marked_lines(&source)
            .iter()
            .map(|line| format!("{line} local/old"))
            .collect();
        assert_eq!(found, expected, "{condition}");
    }
}

#[test]
fn a_module_called_version_info_is_found_in_code_for_another_python() {
    let own = [
        ("own/__init__.py", "from .version_info import A as Known\n"),
        (
            "own/version_info.py",
            "class A:\n    def act(self, n): ...\ndef run(): ...\n",
        ),
    ];
    let source = "import sys
import own
import own.version_info as ovi
from own import version_info as vi
from own.version_info import A
class Other:
    def act(self, n): ...
    def run(self): ...
if sys.version_info < (3,):
    vi.run()  # run
    ovi.run()  # run
    own.version_info.run()  # run
    A.act(1)  # act
    own.Known.act(1)  # maybe
    A().act(1)  # maybe
    Other().act(1)
    Other().run()
";
    for (target, word) in [
        ("own.version_info.run", "run"),
        ("own.version_info.A.act", "act"),
    ] {
        let maybe = if word == "act" { "possible" } else { "none" };
        let source = source
            .replace(&format!("# {word}"), "# bad")
            .replace("# maybe", &format!("# {maybe}"));
        check_marks_among(target, &own, &source);
    }
}

#[test]
fn a_ban_covers_code_for_another_python_with_unknown_ignored() {
    let config = "select = []
[[ban]]
id = 'no-direct-commit'
names = ['sqlite3.Connection.commit', 'sys.version_info.count', 'builtins.str.__mod__']
message = 'Use `with db:`.'
unknown = 'ignore'
";
    let source = "import sqlite3
import sys
def save(db: sqlite3.Connection, thing, text: str, number: int):
    if sys.version_info < (3, 0):
        db.commit()
        thing.commit()
        text % 1
        number % 1
    return
    db.commit()
";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["5 local/no-direct-commit", "7 local/no-direct-commit"]
    );
}

#[test]
fn a_ban_on_an_operator_method_finds_the_operator() {
    let source = "from pathlib import Path
class Text(str): ...
class Own(str):
    def __mod__(self, other): ...
def f(text: str, sub: Text, own: Own, maybe: str | None, n: int, path: Path):
    '%s' % n  # bad
    text % n  # bad
    sub % n  # bad
    text.__mod__(n)  # bad
    f'{text % n}'  # bad
    maybe and maybe % n  # bad
    text %= n  # bad
    own % n
    7 % 2
    n %= 2
    text + 'a'
    path / text
";
    check_marks("builtins.str.__mod__", "", source);
}

#[test]
fn every_operator_leads_to_its_method() {
    let class = "class Money:
    def __init__(self): ...
    def __add__(self, other): ...
    def __iadd__(self, other): ...
    def __neg__(self): ...
    def __eq__(self, other): ...
    def __lt__(self, other): ...
    def __contains__(self, other): ...
    def __getitem__(self, other): ...
    def __setitem__(self, key, value): ...
    def __delitem__(self, other): ...
    def __class_getitem__(cls, item): ...
    def __enter__(self): ...
    def __exit__(self, *_): ...
    def __or__(self, other): ...
";
    for (method, code) in [
        ("__add__", "m + 1"),
        ("__iadd__", "m += 1"),
        ("__neg__", "-m"),
        ("__eq__", "m == 1"),
        ("__eq__", "1 < 2 != m == 3"),
        ("__lt__", "m < 1"),
        ("__getitem__", "m['a'] += 1"),
        ("__setitem__", "m['a'] += 1"),
        ("__contains__", "1 not in m"),
        ("__getitem__", "m['a']"),
        ("__setitem__", "m['a'] = 1"),
        ("__delitem__", "del m['a']"),
        ("__enter__", "with m: ..."),
        ("__exit__", "with open('a'), m as n: ..."),
        ("__or__", "m | 1"),
    ] {
        let source = format!(
            "from money import Money\ndef f(m: Money, x: Money | None, y: 'Money[int]'):\n    {code}\n\
             Alias = Money | None\nMoney[int]\n"
        );
        let config = format!(
            "select = []\n[[ban]]\nid = 'x'\nnames = ['money.Money.{method}']\nmessage = 'm'\n"
        );
        let found = findings(&[
            ("guardlint.toml", &config),
            ("money.py", class),
            ("a.py", &source),
        ]);
        assert_eq!(found, ["3 local/x"], "{method}: {code}");
    }
}

#[test]
fn a_ban_on_a_comparison_that_dataclass_writes_is_about_that_class() {
    let app = "import enum
from dataclasses import dataclass as dc
@dc(order=True)
class Money:
    amount: int
@dc
class Other:
    amount: int
class Plain: ...
class Color(enum.Enum):
    RED = 1
class Child(Money):
    def same(self, other):
        return super().__eq__(other) or self == other
@dc
class Again(Money): ...
class Own(Money):
    def __eq__(self, other): ...
@dc(eq=False)
class NoEq: ...
class Hand:
    def __eq__(self, other): ...
def frozen[T](made: T) -> T: ...
@frozen
class Mine: ...
";
    let source = "from app import *
def f(m: Money, o: Other, p: Plain, c: Color, maybe: Money | None, many: list[Money], e):
    m == 1  # bad
    maybe == 1  # bad
    many[0] == 1  # bad
    Money.__eq__(m, 1)  # bad
    m == 1 < 2  # bad
    e == 1  # possible
    o == 1
    p == 1
    c == 1
    2 == 1
    m < 1
def g(child: Child, again: Again, own: Own, no: NoEq):
    child == 1  # bad
    again == 1
    own == 1
    no == 1
";
    check_marks_among("app.Money.__eq__", &[("app.py", app)], source);
    let config = bans(&["app.Money.__eq__"]);
    let found = findings(&[("guardlint.toml", &config), ("app.py", app)]);
    assert_eq!(found, ["14 local/ban0"; 2]);
    let source = "from app import *
def f(m: Money, child: Child, again: Again, o: Other):
    m < 1  # bad
    child < 1  # bad
    again < 1  # bad
    m <= 1
";
    check_marks_among("app.Money.__lt__", &[("app.py", app)], source);
    let source = "from typing import TypeVar
from app import *
T = TypeVar('T', bound=Money)
C = TypeVar('C', Money, int)
H = TypeVar('H', bound=Hand)
O = TypeVar('O', bound=Other)
def same(a: T, b: T): a == b  # bad
def called[S: Money](a: S, b: S): a.__eq__(b)  # bad
def made(a: type[T], b): a(1) == b  # bad
def several(a: C): a == 1  # possible
def quoted[S: 'Money | None'](a: S): a == 1  # possible
def item[S: Money](a: dict[str, S]): a['x'] == 1  # bad
def either(a: Money | H): a == 1  # bad
def itself[S: S](a: S): a == 1
def other(a: O): a == 1
def hand(a: H): a == 1
def anything[S](a: S): a == 1
";
    check_marks_among("app.Money.__eq__", &[("app.py", app)], source);
    let source = "from typing import TypeVar
from app import *
H = TypeVar('H', bound=Hand)
def either(a: Money | H): a == 1  # bad
def money[S: Money](a: S): a == 1
";
    check_marks_among("app.Hand.__eq__", &[("app.py", app)], source);
    // Of several types, each has its own method, and a check leaves fewer of them.
    let source = "from app import *
def every[T: (Money, Child)](a: T): a == 1  # bad
def some[T: (Money, Other)](a: T): a == 1  # possible
def plain[T: (Money, Plain)](a: T): a == 1  # possible
def none[T: (Again, Own)](a: T): a == 1
def left[T: (Money, Other)](a: T):
    if isinstance(a, Money):
        return a == 1  # bad
    return a == 1
def maybe[T: (Money, None)](a: T):
    if a is None:
        return a == 1
    return a == 1  # bad
def classes[T: (Money, Child)](a: type[T]): a == Money
def of_class[T: type[Money] | type[Child]](a: T): a == Money
def either(a: type[Money] | Money): a == 1  # bad
";
    check_marks_among("app.Money.__eq__", &[("app.py", app)], source);
    // The others have the method of `object`, which is what the name means.
    let source = "from app import *
def f(m: Money, own: Own, p: Plain, c: Color, no: NoEq, mine: Mine):
    p == 1  # bad
    mine == 1  # bad
    c == 1  # bad
    no == 1  # bad
    m == 1
    own == 1
";
    check_marks_among("app.Plain.__eq__", &[("app.py", app)], source);
    let config = bans(&["app.Other.__lt__"]);
    let folder = project(&[("guardlint.toml", &config), ("app.py", app)]);
    let outcome = run(folder.path(), &["check"]);
    assert!(outcome.err.contains("does not exist"), "{}", outcome.err);
}

#[test]
fn a_ban_on_a_comparison_covers_each_class_that_the_name_may_stand_for() {
    let head = "from dataclasses import dataclass\n";
    let library = format!("{head}@dataclass\nclass Money:\n    amount: int\n");
    let by_hand = "class Money:\n    def __eq__(self, other): ...\n";
    let source = "from app import *
def f(m: Money, maybe: Money | None, p: Plain, many: list[Money]):
    m == 1  # bad
    maybe == 1  # bad
    many[0] == 1  # bad
    Money.__eq__(m, 1)  # bad
    p == 1
";
    let imported = |first: &str| {
        format!(
            "try:\n    from {first} import Money\nexcept ImportError:\n    from slow import Money\n\
             class Plain: ...\n"
        )
    };
    let chosen = format!(
        "{head}import os\nclass Plain: ...\nif os.environ:\n    @dataclass\n    class Money: ...\n\
         else:\n    @dataclass\n    class Money: ...\n"
    );
    for app in [
        imported("fast"),
        imported("by_hand"),
        imported("not_installed"),
        chosen,
    ] {
        let files = [
            ("app.py", app.as_str()),
            ("fast.py", &library),
            ("slow.py", &library),
            ("by_hand.py", by_hand),
        ];
        check_marks_among("app.Money.__eq__", &files, source);
    }
    // The code of a module means its own class, and other code that of the stub.
    let source = "from dataclasses import dataclass
@dataclass
class Money:
    def same(self, other): return self == other  # bad
class Plain: ...
def f(m: Money, p: Plain):
    m == 1  # bad
    p == 1
";
    check_marks_among("a.Money.__eq__", &[("a.pyi", &library)], source);
}

#[test]
fn a_ban_on_a_comparison_that_dataclass_writes_looks_past_an_unknown_base() {
    let app = "from dataclasses import dataclass
@dataclass
class One: ...
@dataclass
class Two: ...
";
    let source = "from missing import Unknown
from app import *
class Kid(Unknown, One):
    def same(self, o):
        super().__eq__(o)  # bad
        return self == o  # bad
class Other(Unknown, Two): ...
class Alone(Unknown): ...
class Last(Two, Unknown): ...
def f(k: Kid, other: Other, alone: Alone, last: Last):
    k == 1  # bad
    k.__eq__(1)  # bad
    other == 1  # possible
    alone == 1  # possible
    last == 1
";
    check_marks_among("app.One.__eq__", &[("app.py", app)], source);
}

#[test]
fn an_operator_on_a_class_leads_to_the_class_of_the_class() {
    let source = "import enum
class Color(enum.Enum):
    RED = 1
class Name(str, enum.Enum):
    RED = 'red'
class Box:
    def __class_getitem__(cls, item): ...
def f(kind: type[Color], names: dict[str, int]) -> list[int]:
    Color['RED']  # bad
    Name['RED']  # bad
    Name.RED[0]
    Box[0]
    kind['RED']  # bad
    names['RED']
    dict[str, int]
    Color.RED
    return []
class Size(enum.Enum):
    BIG = 1
def one[T: Color](kind: type[T]): kind['RED']  # bad
def every[T: (Color, Size)](kind: type[T]): kind['RED']  # bad
def some[T: (Color, Box)](kind: type[T]): kind['RED']  # possible
def none[T: (Box, Name)](kind: type[Box], given: T): given['RED']
def of_class[T: type[Color]](kind: T): kind['RED']  # bad
def of_classes[T: type[Color] | type[Box]](kind: T): kind['RED']  # possible
def either(kind: type[Color] | type[Size]): kind['RED']  # bad
class Own(enum.Enum):
    RED = 1
    @classmethod
    def named(cls, name): return cls[name]  # bad
    def other(self, name):
        self[name]
        type(self)[name]  # bad
        self.__class__[name]  # bad
class Mixin:
    @classmethod
    def named(cls, name): return cls[name]
";
    check_marks("enum.EnumMeta.__getitem__", "", source);
}

#[test]
fn a_long_chain_of_an_operator_takes_no_longer_for_each_part() {
    // Copying all that is before each part took 100 seconds here in a debug build.
    let source = format!("x = {}\n", vec!["'a'"; 9_000].join(" + ")).repeat(5);
    let config = bans(&["builtins.str.__add__"]);
    let folder = project(&[("guardlint.toml", &config), ("a.py", &source)]);
    let start = std::time::Instant::now();
    let outcome = run(folder.path(), &["check"]);
    assert!(outcome.out.contains("44995 problems"), "{}", outcome.err);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn a_ban_on_the_brackets_of_typing_finds_them() {
    // `Union` is a class of its own from Python 3.14 on.
    for (version, forms) in [
        ("3.13", &["3 local/ban0", "4 local/ban0"][..]),
        ("3.14", &["4 local/ban0"]),
    ] {
        let python = if cfg!(windows) {
            ".venv/Scripts/python.exe"
        } else {
            ".venv/bin/python"
        };
        let packages = if cfg!(windows) {
            ".venv/Lib/site-packages/some.py".to_string()
        } else {
            format!(".venv/lib/python{version}/site-packages/some.py")
        };
        let environment = format!("home = .\nversion = {version}.0\n");
        for (banned, expected) in [
            ("typing._SpecialForm.__getitem__", forms),
            ("compat.Form.__getitem__", forms),
            ("typing._Alias.__getitem__", &["5 local/ban0"]),
        ] {
            let found = findings(&[
                ("guardlint.toml", &bans(&[banned])),
                (".venv/pyvenv.cfg", &environment),
                (python, ""),
                (&packages, ""),
                ("compat.py", "from typing import _SpecialForm as Form\n"),
                (
                    "a.py",
                    "from typing import List, Union
import typing
Union[int, str]
typing.Optional[int]
List[int]
",
                ),
            ]);
            assert_eq!(found, expected, "{banned} with Python {version}");
        }
    }
}

#[test]
fn a_name_with_many_values_does_not_make_brackets_slow() {
    const USES: usize = 2000;
    let seconds = |values: &str, method: &str, used: &str| {
        let uses: String = (0..USES / 2)
            .map(|at| format!("def f{at}(): {used}\ndef g{at}():\n    global x\n    {used}\n"))
            .collect();
        let start = Instant::now();
        let found = findings(&[
            (
                "guardlint.toml",
                &bans(&[&format!("builtins.list.{method}")]),
            ),
            ("a.py", &format!("{values}{uses}")),
        ]);
        (found.len(), start.elapsed().as_secs_f64())
    };
    let values = |count: usize, value: &str| -> String {
        (0..count)
            .map(|at| format!("if c({at}): {value}\n"))
            .collect()
    };
    let lists = values(2000, "x = [1]");
    let classes = values(45, "from collections import deque as x");
    for (values, expected) in [(lists, USES), (classes, 0)] {
        // Only for brackets does guardlint first look at what the name is bound to.
        let (_, plus) = seconds(&values, "__add__", "x + []");
        let (found, brackets) = seconds(&values, "__getitem__", "x[0]");
        assert_eq!(found, expected);
        assert!(brackets < 3.0 * plus + 1.0, "{brackets} s and {plus} s");
    }
}

#[test]
fn an_operator_on_an_unknown_object_follows_the_setting() {
    for (unknown, expected) in [("likely", 1), ("report", 1), ("ignore", 0)] {
        let config = format!(
            "select = []\n[[ban]]\nid = 'x'\nnames = ['builtins.str.__mod__']\nunknown = '{unknown}'\nmessage = 'm'\n"
        );
        let found = findings(&[
            ("guardlint.toml", &config),
            ("a.py", "def f(a, b): a % b\n"),
        ]);
        assert_eq!(found.len(), expected, "{unknown}: {found:?}");
    }
}

#[test]
fn a_ban_on_a_method_that_python_calls_unseen_says_so() {
    let config = "select = []\n[[ban]]\nid = 'x'\nnames = ['builtins.str.__len__', 'builtins.object.__setattr__']\nmessage = 'm'\n";
    let folder = project(&[("guardlint.toml", config), ("a.py", "len('a')\n")]);
    let outcome = run(folder.path(), &["check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.out);
    assert!(outcome.err.contains("as for `len(x)`"), "{}", outcome.err);
    assert!(!outcome.err.contains("__setattr__"), "{}", outcome.err);
}

#[test]
fn a_ban_on_equality_alone_warns_about_the_opposite() {
    for (names, warns) in [
        ("'a.V.__eq__'", true),
        ("'a.V.__eq__', 'a.V.__ne__'", false),
    ] {
        let config = format!("select = []\n[[ban]]\nid = 'x'\nnames = [{names}]\nmessage = 'm'\n");
        let source = "class V:\n    def __eq__(self, other): return True\n    def __ne__(self, other): return True\nV() == 1\nV() != 1\n";
        let folder = project(&[("guardlint.toml", &config), ("a.py", source)]);
        let outcome = run(folder.path(), &["check"]);
        assert!(outcome.out.contains("a.py:4:1"), "{}", outcome.out);
        assert_eq!(outcome.out.contains("a.py:5:1"), !warns, "{}", outcome.out);
        assert_eq!(
            outcome.err.contains("finds `x == 1`, but not `x != 1`"),
            warns,
            "{}",
            outcome.err
        );
        assert!(!outcome.err.contains("only finds"), "{}", outcome.err);
    }
}

#[test]
#[should_panic(expected = "threading.Thread.nam")]
fn a_misspelled_ban_fails_a_test_that_expects_no_finding() {
    check_marks("threading.Thread.nam", "", "x = 1\n");
}

#[test]
fn a_ban_on_a_name_in_typing_is_not_about_the_one_it_was_made_from() {
    // The type stubs define these once, but Python has two objects.
    let pairs = [
        ("typing.Callable", "collections.abc.Callable"),
        ("typing.Mapping", "collections.abc.Mapping"),
        ("typing.Awaitable", "collections.abc.Awaitable"),
        ("typing.AbstractSet", "collections.abc.Set"),
        ("typing.Pattern", "re.Pattern"),
        ("typing.Match", "re.Match"),
        ("typing.ContextManager", "contextlib.AbstractContextManager"),
        (
            "typing.AsyncContextManager",
            "contextlib.AbstractAsyncContextManager",
        ),
    ];
    for (one, other) in pairs {
        for (banned, allowed) in [(one, other), (other, one)] {
            let (module, name) = banned.rsplit_once('.').unwrap();
            let (other_module, other_name) = allowed.rsplit_once('.').unwrap();
            let source = format!(
                r#"import {module} as m
import {other_module} as o
from {module} import {name}
from {other_module} import {other_name} as Other
from compat import Bad, Good
def a(x: {name}): ...  # bad
def b(x: m.{name}): ...  # bad
def c(x: "{name}"): ...  # bad
def d(x: Bad): ...  # bad
def e(x: Other): ...
def f(x: o.{other_name}): ...
def g(x: "Other"): ...
def h(x: r"Other"): ...
def i(x: Good): ...
def j():
    from {other_module} import {other_name}
    return {other_name}
"#
            );
            let compat = format!(
                "from {module} import {name} as Bad\nfrom {other_module} import {other_name} as Good\n"
            );
            check_marks_among(banned, &[("compat.py", &compat)], &source);
        }
    }
}

#[test]
fn a_name_that_may_come_from_typing_is_the_one_in_typing_too() {
    let either = r"try:
    from collections.abc import Mapping
except ImportError:
    from typing import Mapping
def a(x: Mapping): ...  # bad
";
    let star = r"from collections.abc import *
def a(x: Mapping): ...
def b():
    from typing_extensions import Mapping
    return Mapping  # bad
";
    let assigned = r"import typing
import collections.abc
class Old:
    Mapping = typing.Mapping  # bad
Mapping = collections.abc.Mapping
def a(x: Mapping): ...
";
    for source in [either, star, assigned] {
        check_marks_among("typing.Mapping", &[], source);
    }
    // typing_extensions has the very same object here.
    let source = "from typing_extensions import Buffer\ndef a(x: Buffer): ...  # bad\n";
    check_marks_among("collections.abc.Buffer", &[], source);
}

#[test]
fn a_method_is_the_same_whether_its_class_comes_from_typing_or_not() {
    let source = r"import collections.abc
import typing
def a(x: collections.abc.Mapping[str, int], y: typing.Mapping[str, int]):
    x.get('a')  # bad
    y.get('a')  # bad
";
    for name in ["typing.Mapping.get", "collections.abc.Mapping.get"] {
        check_marks_among(name, &[], source);
    }
}
