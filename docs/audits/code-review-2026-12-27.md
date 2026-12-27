# Review of the whole repository, 27 December 2026

Commit `8c624fa` of `main` (26 December 2026, version 0.3.0 plus [#161](https://github.com/robbietuk/guardlint/issues/161)). Later changes are not covered. Five reviewers read the
code in parallel, each with a different angle, and tried to disprove their own findings. Most were then run a second time
(see [Coverage](#coverage)). No source code was changed.

## Summary

**guardlint is in good health.** All 361 tests pass, and so do clippy, the format check, the version and licence checks, and
guardlint on its own Python code. Name matching, the heart of it, held up well: for bans on built-in functions and
on modules, an independent analysis of about 79,000 uses in real packages found none missed and none wrong. The problems are mostly at the edges: worktrees and
hidden files, unusual ways to write types, and advice from built-in rules that is wrong in some cases.

| Severity | Confirmed | Plausible | Total |
| --- | --- | --- | --- |
| Critical | 0 | 0 | 0 |
| High | 0 | 0 | 0 |
| Medium | 13 | 0 | 13 |
| Low | 31 | 1 | 32 |

**Three more findings about security are not in this file or in the issues**, because the repository is public: one High
(confirmed), one Medium and one Low (both plausible). The maintainer has them. The High one should be fixed first.

**Top 5 of those listed here:**

1. G-07 ([#175](https://github.com/robbietuk/guardlint/issues/175)): in a git worktree inside the project, the hook uses the wrong settings, and can miss everything without a word.
2. G-13 ([#180](https://github.com/robbietuk/guardlint/issues/180)): rules in Python that are in a subfolder, or lack the decorator, never run, and nothing says so.
3. G-05 ([#173](https://github.com/robbietuk/guardlint/issues/173)) and G-08 ([#176](https://github.com/robbietuk/guardlint/issues/176)): a full run, pre-commit and the hook disagree about hidden and ignored files, though the guide says they agree.
4. G-01 ([#169](https://github.com/robbietuk/guardlint/issues/169)) and G-04 ([#172](https://github.com/robbietuk/guardlint/issues/172)): certain findings about code that does not use the banned name.
5. G-11 ([#179](https://github.com/robbietuk/guardlint/issues/179)): a rule that is on by default blames calls to another function with the same name.

## Map of the repository

- **Languages:** Rust (three crates), and a small Python package that runs rules written in Python.
- **Build:** Cargo, and maturin for the packages on PyPI. Ruff's and ty's crates are pinned exactly.
- **Entry points:** the command `guardlint` (`check`, `rules`, `test`, `exceptions`, `baseline`, `hook`), `python -m guardlint`, and the pre-commit hook.
- **Main modules:** `guardlint_core` (reading files, matching names, patterns, the record, git), `guardlint_plugins` (built-in rules and the
  host for Python rules), `guardlint` (command line, output, agent hook).
- **External interfaces:** `guardlint.toml` and `pyproject.toml`, `guardlint-baseline.json`, comments in the code, git, Claude Code's hook
  messages, GitHub annotations, JSON output, and GitHub Actions for CI and releases.
- **Skipped:** `Cargo.lock` and `THIRD-PARTY-LICENSES.txt` (generated), `.github/licenses` and `LICENSE` (third-party texts), `docs/research` (background,
  not a description of the code), and the pinned dependencies (third-party).

## Findings

Severity: **Medium** is a real but less common case, **Low** is rare or minor. CONFIRMED means that the failure was shown. Effort is S, M or L.

### G-01. A ban on typing.Callable also reports the replacement from collections.abc

**Medium · CONFIRMED · Effort M · [#169](https://github.com/robbietuk/guardlint/issues/169)**
`crates/guardlint_core/src/semantic.rs:1043`

**What is wrong:** `matching` compares definitions only, after following aliases. In the type stubs `collections.abc.Callable` is defined as `from typing import Callable as Callable`, so the two count as one name, although they are different objects when Python runs. The same goes for `Mapping`, `Iterable`, `Sequence`, `Awaitable`, `re.Pattern`, `re.Match` and `contextlib.AbstractContextManager`, in both directions. `docs/configuration.md:220` says that other things with the same name are not caught.

**How it fails:** `guardlint.toml`:

```toml
select = []
[[ban]]
id = "x"
names = ["typing.Callable"]
message = "No."
```

`a.py`:

```python
from collections.abc import Callable
def f(x: Callable[[], int]) -> None: ...
```

```
$ guardlint check
a.py:2:10: local/x: `typing.Callable` is banned
```

The finding names something the file does not use, and doing what it asks leads to the same finding again. No setting separates the two.

**Suggested fix:** For a target in the standard library, also compare the module that the import names, at least for `typing` against `collections.abc`, `re` and `contextlib`. As a first step, warn when a banned name shares its definition with another public name.

### G-02. A banned method is missed on a value typed by a type variable with several types

**Medium · CONFIRMED · Effort S · [#170](https://github.com/robbietuk/guardlint/issues/170)**
`crates/guardlint_core/src/semantic.rs:785`, `crates/guardlint_core/src/semantic.rs:1134`, `crates/guardlint_core/src/engine.rs:1801`

**What is wrong:** `attribute_is` and `class_of_object` know only the type variable `Self`. For `AnyStr`, `TypeVar("T", A, B)`, `[T: (A, B)]` and a bound that is a union, no definition is found. The type is not "unknown" either, so not even a possible finding is given. Operators have the same gap.

**How it fails:** Ban `sqlite3.Connection.commit` and `builtins.str.upper`, with `unknown = "report"`:

```python
import sqlite3
from typing import AnyStr, TypeVar
Db = TypeVar("Db", sqlite3.Connection, sqlite3.Cursor)
Store = TypeVar("Store", bound=sqlite3.Connection | None)
def one(text: AnyStr): text.upper()
def two(db: Db): db.commit()
def three(db: Store):
    if db: db.commit()
def four(db: sqlite3.Connection | sqlite3.Cursor): db.commit()
```

```
$ guardlint check
a.py:9:52: local/x: `sqlite3.Connection.commit` is banned
```

Lines 5, 6 and 8 should be reported too.

**Suggested fix:** Replace a type variable by its bound, or by the union of its constraints, and look up each part. Failing that, treat it as unknown. Add these lines as a test.

[#116](https://github.com/robbietuk/guardlint/issues/116) has the related case of a Protocol.

### G-03. A banned function of a package that is not installed is missed when the project re-exports it

**Medium · CONFIRMED · Effort M · [#171](https://github.com/robbietuk/guardlint/issues/171)**
`crates/guardlint_core/src/engine.rs:1859`

**What is wrong:** For a package that is not installed, only the imports of the file being checked are read. Decision 10 supports this way of running, and says that functions are still found by import name. The warning and the README's known gaps mention only methods as lost.

**How it fails:** `guardlint.toml`:

```toml
select = []
[[ban]]
id = "x"
names = ["nosuchpkg.get"]
message = "No."
```

`compat.py` holds `from nosuchpkg import get`, and `a.py`:

```python
import compat
from compat import get
get("x")
compat.get("x")
```

```
$ guardlint check
0 problems in 2 files
warning: the package `nosuchpkg` is not installed (...), so rules about it only match by import name and miss methods. ...
```

The exit code is 0. With the package installed, lines 3 and 4 are reported.

**Suggested fix:** When an import leads to a file of the project, take the full name that this file imported. At the least, name this gap in the warning and the README, or report the import of a banned function from a missing package.

### G-04. Uses of a replacement are still reported as the banned name that it replaced

**Medium · CONFIRMED · Effort M · [#172](https://github.com/robbietuk/guardlint/issues/172)**
`crates/guardlint_core/src/semantic.rs:623`, `crates/guardlint_core/src/semantic.rs:1475`

**What is wrong:** `name_is` accepts any definition that reaches the end of the scope, the import included. Decision 9 says that where a file also assigns to the name, what it holds at each use decides. That works for builtins only.

**How it fails:** `guardlint.toml`:

```toml
select = []
[[ban]]
id = "x"
names = ["json.JSONEncoder", "os.getenv"]
message = "No."
```

`a.py`:

```python
import json
from json import JSONEncoder
from os import getenv
class JSONEncoder(JSONEncoder): ...
json.dumps(1, cls=JSONEncoder)
def getenv(name): return name
getenv("HOME")
```

```
$ guardlint check
a.py:4:19: local/x: `json.JSONEncoder` is banned
a.py:5:19: local/x: `json.JSONEncoder` is banned
a.py:7:1: local/x: `os.getenv` is banned
```

Only line 4 is right. The other two are certain findings about the project's own code.

**Suggested fix:** When a file binds a name more than once, use the bindings that reach this use, or drop the import when the inferred type is another known function or class. Keep both for unions and untyped code.

### G-05. Old violations in .github and other hidden folders fail pre-commit and can't be recorded

**Medium · CONFIRMED · Effort S · [#173](https://github.com/robbietuk/guardlint/issues/173)**
`crates/guardlint_core/src/files.rs:117`, `crates/guardlint_core/src/files.rs:132`, `docs/configuration.md:26`

**What is wrong:** pre-commit names every staged Python file, hidden ones included, and a named file is checked. A run on the whole project, and `guardlint baseline`, skip hidden files. `docs/configuration.md` promises that "the hook and a run on the whole project agree". CI never sees these files.

**How it fails:** A git repository with a ban on `getattr`, and `getattr(1,'old')` in `.github/scripts/release.py`:

```
$ guardlint baseline --allow-more
recorded 0 violations in .../guardlint-baseline.json
$ guardlint check
0 problems in 1 file
$ guardlint check .github/scripts/release.py     # what pre-commit runs
.github/scripts/release.py:1:1: local/x: `builtins.getattr` is banned
```

A record written by hand counts as gone under `--exact-baseline`. `exclude = [".*"]` is a way around it.

**Suggested fix:** Use one rule for both. Either check hidden files that git tracks in a whole run, which also closes the gap in CI, or skip a named hidden file with a note unless `include` names its folder. At the least, correct the documentation.

A case that the fix for [#49](https://github.com/robbietuk/guardlint/issues/49) left out.

### G-06. A pattern blank with letters after it matches everything instead of being refused

**Medium · CONFIRMED · Effort S · [#174](https://github.com/robbietuk/guardlint/issues/174)**
`crates/guardlint_core/src/pattern.rs:21`, `crates/guardlint_core/src/pattern.rs:316`, `crates/guardlint_core/src/pattern.rs:334`

**What is wrong:** Letters or dots after a blank become part of the blank's name, so `$NAME_view` is a blank called `NAME_view`. The guide says that a blank never stands for part of a name. The error for that exists, but only fires when something is in front, as in `my$X()`.

**How it fails:** One `[[pattern]]` with this `match`, and `guardlint check`:

| `match` | Code | Reported |
| --- | --- | --- |
| `from $X.internal import $Y` | `from os import path` | yes |
| `import $X.testing` | `import os` | yes |
| `$NAME_view($$$_)` | `print(1)` | yes |

None of them should be. An agent would act on the message in code that is fine.

**Suggested fix:** Refuse a blank that is followed by a letter, digit or `_`, and an identifier whose blank name holds a dot. Add these patterns to `rejects_patterns_that_cannot_work`.

### G-07. In a git worktree inside the project, the hook uses the main checkout's settings and record

**Medium · CONFIRMED · Effort M · [#175](https://github.com/robbietuk/guardlint/issues/175)**
`crates/guardlint/src/hook.rs:135`, `crates/guardlint_core/src/config.rs:124`

**What is wrong:** Claude Code can put worktrees in `.claude/worktrees/<name>`, while `CLAUDE_PROJECT_DIR` still names the folder where the session started. The hook then takes the main checkout's settings, and every path starts with `.claude/worktrees/`. So `include`, `only-in`, `exclude`, `allow-in` and the baseline no longer match.

**How it fails:** The project has `include = ["src"]` and a ban on `getattr`. After `git worktree add .claude/worktrees/one`, its `src/a.py` holds `getattr(1,'a')`:

```
$ cd .claude/worktrees/one
$ echo '{"tool_input":{"file_path":".../.claude/worktrees/one/src/a.py"}}' | CLAUDE_PROJECT_DIR=<main> guardlint hook
                                                  (nothing, exit 0)
$ guardlint check
src/a.py:1:1: local/x: `builtins.getattr` is banned
```

`only-in` is silent in the same way. With `allow-in` or a recorded violation it goes the other way: the hook reports what `check` accepts.

**Suggested fix:** When the top of the file's repository is below the project folder, look for settings from that top. Extend `a_hook_finds_what_a_command_changed_in_a_worktree` with `include`, `allow-in` and a record.

Follow-up to [#153](https://github.com/robbietuk/guardlint/issues/153).

### G-08. The hook checks ignored and hidden files that a run on the project skips

**Medium · CONFIRMED · Effort M · [#176](https://github.com/robbietuk/guardlint/issues/176)**
`crates/guardlint/src/hook.rs:78`, `docs/configuration.md:26`

**What is wrong:** The hook passes an edited file on as if a person had named it, so files that git ignores and hidden files are checked. After a shell command, ignored files are left out but hidden ones are not. The documentation says that hidden files are skipped unless they are named on the command line.

**How it fails:** `.gitignore` holds `scratch`, and both files hold `getattr(1,"a")`:

```
$ guardlint check
0 problems in 1 file
$ echo '{"tool_input":{"file_path":".../scratch/x.py"}}' | guardlint hook
scratch/x.py:1:1: local/x: `builtins.getattr` is banned          (exit 2)
$ echo '{"tool_input":{"file_path":".../.claude/hooks/x.py"}}' | guardlint hook
.claude/hooks/x.py:1:1: local/x: `builtins.getattr` is banned    (exit 2)
```

The agent is sent off to repair throwaway code.

**Suggested fix:** In the hook, skip what a run on the project would skip: hidden parts below the root, and untracked files for which `git check-ignore` says yes. Decide this together with the finding about hidden files in pre-commit.

### G-09. The advice of no-future-annotations breaks inspect.signature for names imported under TYPE_CHECKING

**Medium · CONFIRMED · Effort S · [#177](https://github.com/robbietuk/guardlint/issues/177)**
`crates/guardlint_plugins/src/modern/imports.rs:16`

**What is wrong:** The help says "Delete it" and warns only about libraries such as Pydantic. With `if TYPE_CHECKING:` imports, the usual partner of this import, annotations are plain text today. After the deletion they are looked up, and fail.

**How it fails:** With `target-version = "py314"` this file gets the finding:

```python
from __future__ import annotations
import inspect
from typing import TYPE_CHECKING
if TYPE_CHECKING:
    from shapes import Circle
def draw(c: Circle) -> None: ...
print(inspect.signature(draw))
```

Python 3.14 prints `(c: 'Circle') -> 'None'`. Without the first line it raises `NameError: name 'Circle' is not defined`. In the packages checked, 544 of 1,361 files with this finding also import under `TYPE_CHECKING`.

**Suggested fix:** When the module has imports under `if TYPE_CHECKING:`, say so in the message, and name `annotation_format=annotationlib.Format.FORWARDREF` in the help. Or leave such files out below Python 3.15.

### G-10. no-backports replaces pytz by zoneinfo without mentioning tzdata

**Medium · CONFIRMED · Effort S · [#178](https://github.com/robbietuk/guardlint/issues/178)**
`crates/guardlint_plugins/src/modern/imports.rs:116`, `crates/guardlint_plugins/src/modern/imports.rs:143`

**What is wrong:** pytz brings its own time zones. `zoneinfo` reads those of the system, and Windows and some small containers have none, so they need the package `tzdata`. The help says to use the standard library and remove the package. The same goes for the row `backports.zoneinfo`.

**How it fails:** ```
$ guardlint check --select modern/no-backports
a.py:1:8: modern/no-backports: `pytz` is not needed since Python 3.9: use zoneinfo
$ PYTHONTZPATH="" python3 -c "import zoneinfo; zoneinfo.ZoneInfo('Europe/Paris')"      # no tzdata installed
zoneinfo._common.ZoneInfoNotFoundError: 'No time zone found with key Europe/Paris'
```

A project tested on Linux learns this from its Windows users. The missing data was simulated, not run on Windows.

**Suggested fix:** Say "use zoneinfo, and add the package `tzdata` for Windows" in the message of both rows.

### G-11. no-error-hiding-helper blames calls to another function with the same name

**Medium · CONFIRMED · Effort M · [#179](https://github.com/robbietuk/guardlint/issues/179)**
`crates/guardlint_plugins/src/exceptions.rs:218`, `crates/guardlint_plugins/src/exceptions.rs:308`

**What is wrong:** The rule compares names without looking at scope. It is on by default, and its findings are certain. A nested function, a parameter, or `self.call` of a class whose base is in another file is taken for a helper with that name elsewhere in the file.

**How it fails:** ```python
from jobs import run
def outer():
    def run(fn):
        try:
            return fn()
        except Exception:
            return None
    return run
run(task)
```

```
$ guardlint check
a.py:9:1: exceptions/no-error-hiding-helper: `run` hides errors in here that nobody expected, even a typing mistake
```

Line 9 calls `jobs.run`.

**Suggested fix:** For `self` and `cls`, accept only methods of the class around the call or of a base class in the file. For a plain name, accept only a function in a scope around the call, and none when an import, parameter or assignment rebinds the name.

### G-12. no-unexplained-ignore misses pyright settings that come after another one, or lower the severity

**Medium · CONFIRMED · Effort S · [#72](https://github.com/robbietuk/guardlint/issues/72) (existing issue)**
`crates/guardlint_core/src/directives.rs:13`

**What is wrong:** The pattern wants `report...` directly after `pyright:`. Pyright takes a list separated by commas, and a severity such as `warning` as well as `false`.

**How it fails:** ```python
# pyright: strict, reportUnusedImport=false
# pyright: reportA=true, reportB=false
# pyright: reportUnusedImport=warning
# pyright: reportUnusedImport=false
```

`guardlint check --select typing/no-unexplained-ignore` reports line 4 only. Pyright itself was not run.

**Suggested fix:** Read the settings one by one, as `mypy_settings` does, and count `false`, `none`, `information` and `warning`.

[#72](https://github.com/robbietuk/guardlint/issues/72) lists `# pyright: basic, reportX=false`, which has the same cause.

### G-13. Python rules in a subfolder, or without the decorator, are left out without a word

**Medium · CONFIRMED · Effort S · [#180](https://github.com/robbietuk/guardlint/issues/180)**
`crates/guardlint_plugins/src/python.rs:89`, `docs/python-plugins.md`

**What is wrong:** A folder in `paths` is read one level deep, and the error "leads to no rules" looks at all files together. So one working rule hides that others never load. `docs/configuration.md` promises that a mistake is never a rule that silently does nothing.

**How it fails:** `paths = ["lint", "lint/typo_free.py"]`, where `lint/a.py` has a rule, `lint/api/b.py` has a rule that always reports, and `lint/typo_free.py` has a function without `@rule`:

```
$ guardlint check
0 problems in 4 files
$ guardlint rules | grep python/
python/fine  Doc.
```

**Suggested fix:** Make a file without rules an error when `paths` names it and a warning when it was found in a folder. Search subfolders, or warn about `.py` files in them.

### G-14. A ban on open misses io.open, which is the same function

**Low · CONFIRMED · Effort S · [#181](https://github.com/robbietuk/guardlint/issues/181)**
`crates/guardlint_core/src/semantic.rs:785`, `crates/guardlint_core/src/semantic.rs:1722`

**What is wrong:** `attribute_is` and `import_is` compare definitions only, while `name_is` also looks at the function that a name holds. In the stubs, `io.open` is an assignment, `open = builtins.open`.

**How it fails:** Ban `builtins.open`:

```python
import io
open("x")
io.open("x")
```

```
$ guardlint check
a.py:2:1: local/x: `builtins.open` is banned
```

Line 3 calls the same function: `io.open is open` is True.

**Suggested fix:** When the receiver is a module and nothing matched, also compare the function or class that the attribute holds. Do the same for imports.

Close to [#18](https://github.com/robbietuk/guardlint/issues/18), where the attribute has another name.

### G-15. The warning for a ban on __eq__ says that == is not found, although it is

**Low · CONFIRMED · Effort S · [#182](https://github.com/robbietuk/guardlint/issues/182)**
`crates/guardlint_core/src/engine.rs:339`

**What is wrong:** The note for special methods says that guardlint only finds the name where it is written. For `__eq__` that is untrue: only `!=` is missed.

**How it fails:** With `a.M.__eq__` banned and `M() == 1` on line 3:

```
warning: guardlint only finds `a.M.__eq__` where its name is written, and not where Python calls it by itself, as for `x != 1`
a.py:3:1: local/x: `a.M.__eq__` is banned
```

**Suggested fix:** Give this case its own sentence: "`x != y` counts as `__ne__`, so ban `a.M.__ne__` as well."

### G-16. Ban tests that expect no finding also pass when guardlint fails to start

**Low · CONFIRMED · Effort S · [#183](https://github.com/robbietuk/guardlint/issues/183)**
`crates/guardlint/tests/check/main.rs:149`

**What is wrong:** `check_marks_among` never looks at the exit code, unlike `findings` and `banned_lines`. A wrong target name gives exit code 2 and no output, and for a source without a marked line, nothing equals nothing.

**How it fails:** Found by reading. Examples are `check_marks("lib.Meta.size", ...)` (`bans.rs:833`) and the source with `threading.Thread.name` (`bans.rs:1126`): misspell the target there, and the test still passes.

**Suggested fix:** Add `assert_ne!(outcome.code, 2, "{}", outcome.err);`.

### G-17. exclude does nothing for a folder with braces or brackets in its name, such as a cookiecutter template

**Low · CONFIRMED · Effort S · [#184](https://github.com/robbietuk/guardlint/issues/184)**
`crates/guardlint_core/src/files.rs:37`, `crates/guardlint_core/src/files.rs:69`

**What is wrong:** The text is always read as a pattern, so `{{cookiecutter.slug}}` never matches the folder with that name. The warning about a pattern that matches nothing is left out because the folder exists.

**How it fails:** With `exclude = ["{{cookiecutter.slug}}"]` and a template inside that folder:

```
$ guardlint check
{{cookiecutter.slug}}/a.py:1:1: guardlint/syntax-error: could not be parsed, so it was not checked: ...
  guardlint/syntax-error: Correct the syntax. If the file is not meant to be Python that runs, such as a template, ask a person to list it in `exclude`.
```

That was just done. `*cookiecutter*` works.

**Suggested fix:** Also add each pattern with `globset::escape`, so that a path written out always matches itself.

### G-18. A notebook with very deep code stops the whole run with a stack overflow

**Low · CONFIRMED · Effort S · [#185](https://github.com/robbietuk/guardlint/issues/185)**
`crates/guardlint_core/src/source.rs:113`

**What is wrong:** `read_to_notebook` skips the `too_deep` check that every other file gets. That limit exists because a stack overflow can't be caught.

**How it fails:** A notebook with one cell, `x = 1 + 1 + ...` with 100,000 terms:

```
$ guardlint check deep.ipynb
thread '<unknown>' has overflowed its stack
fatal runtime error: stack overflow, aborting        (exit 134)
```

The findings of all other files are lost, and nothing names the notebook.

**Suggested fix:** Run `too_deep` on the notebook's code and return the same error. Add a notebook to `code_that_is_nested_too_deeply_is_reported_and_the_rest_is_checked`.

### G-19. Code hidden with the encodings utf-7 or unicode_escape passes with 0 problems

**Low · CONFIRMED · Effort S · [#186](https://github.com/robbietuk/guardlint/issues/186)**
`crates/guardlint_core/src/source.rs:278`

**What is wrong:** For an encoding that guardlint does not know, bytes that are valid UTF-8 are read as UTF-8 without a word. In these encodings plain letters in a comment can be a line break, so Python runs code that guardlint takes for a comment.

**How it fails:** ```python
# coding: utf-7
# hi +AAo-print(getattr(1,"real"))
```

`python3 a.py` prints 1. `guardlint check` with a ban on `getattr` says `0 problems in 1 file`.

**Suggested fix:** Report the file as unreadable when it declares `utf-7`, `unicode_escape`, `raw_unicode_escape` or an alias of these.

### G-20. A file name that is not valid Unicode gets the wrong advice and blocks the baseline

**Low · CONFIRMED · Effort S · [#187](https://github.com/robbietuk/guardlint/issues/187)**
`crates/guardlint_core/src/engine.rs:751`, `crates/guardlint_core/src/source.rs:69`

**What is wrong:** The help for an unreadable file is about its content, but here the name is the problem.

**How it fails:** For a file called `caf\xe9.py`, with one Latin-1 byte in its name:

```
$ guardlint check
caf?.py:1:1: guardlint/syntax-error: could not read: the path .../caf?.py is not valid UTF-8
  guardlint/syntax-error: Save the file as UTF-8 and make it readable, or ask a person to list it in `exclude`.
$ guardlint baseline --allow-more
error: caf?.py could not be checked, so nothing was recorded. See `guardlint check`.
```

**Suggested fix:** Give it a help of its own: rename the file, or exclude it with a pattern such as `caf*.py`.

[#72](https://github.com/robbietuk/guardlint/issues/72) has the case of an ignored file that is skipped silently.

### G-21. An interrupted guardlint baseline destroys the record

**Low · CONFIRMED · Effort S · [#188](https://github.com/robbietuk/guardlint/issues/188)**
`crates/guardlint_core/src/baseline.rs:187`

**What is wrong:** `std::fs::write` empties the file before it writes, and its error does not name the file.

**How it fails:** With a record of 305 KB, and a file size limit that stands for a full disk:

```
$ guardlint baseline --allow-more
error: File too large (os error 27)
$ guardlint check
error: could not read .../guardlint-baseline.json: EOF while parsing a string at line 3025 column 9
```

Every command then stops until someone restores the file from git. Recording again from nothing would accept new violations too.

**Suggested fix:** Write to a temporary file in the same folder and rename it over the record, after following a link. Add the path to the error.

### G-22. A recorded violation comes back when a formatter joins strings or rewrites numbers

**Low · CONFIRMED · Effort M · [#189](https://github.com/robbietuk/guardlint/issues/189)**
`crates/guardlint_core/src/place.rs:194`, `docs/decisions.md (decision 46)`

**What is wrong:** Decision 46 names only the one-line `if x: f()` as missed. Joined strings, a dropped `u` prefix, `0XFF` and `1E5` in lower case, and a removed `;` change the recorded text too.

**How it fails:** Record `getattr(x, 'a' 'b')`, then format it to `getattr(x, "ab")`:

```
$ guardlint check
a.py:1:1: local/x: `builtins.getattr` is banned
note: 1 recorded violation is gone. ...
```

In six packages, 9 of 794 violations (1.1%) came back after `ruff format`. It was 34% before [#110](https://github.com/robbietuk/guardlint/issues/110) was fixed.

**Suggested fix:** Name these in decision 46 and in the guide, with the advice to format first and record afterwards. In code, joining strings and dropping a final `;` is cheap.

What is left of [#110](https://github.com/robbietuk/guardlint/issues/110).

### G-23. The hook sends the agent every certain finding, with the advice at the very end

**Low · PLAUSIBLE · Effort S · [#190](https://github.com/robbietuk/guardlint/issues/190)**
`crates/guardlint/src/output.rs:59`

**What is wrong:** Decision 44 cuts possible findings after 20, because an agent can't read thousands. Certain ones have no limit, in the hook either, and "How to fix" comes last.

**How it fails:** A file with 5,000 banned calls gives 294,183 bytes on standard error. That can happen with an old project without a record, or after a merge. If anything cuts the text, the instructions are lost. The size was measured. To confirm the effect, run such a hook in Claude Code and look at what the agent gets.

**Suggested fix:** In the hook only, print about 20 findings for each rule and the number of others, and put the help first.

### G-24. The hook says nothing when include is wrong

**Low · CONFIRMED · Effort S · [#191](https://github.com/robbietuk/guardlint/issues/191)**
`crates/guardlint/src/hook.rs:183`

**What is wrong:** The hook drops the report's notes. An `include` that leads nowhere is an error for `check`, but in the hook every file is just outside it.

**How it fails:** With `include = ["src/**"]`, which must be a folder and not a pattern:

```
$ guardlint check
error: no such file or folder: .../src/**          (exit 2)
$ echo '{"tool_input":{"file_path":".../src/a.py"}}' | guardlint hook
                                                   (nothing, exit 0)
```

The hook looks installed and clean while it checks nothing.

**Suggested fix:** Make a missing `include` entry an error whichever files are named, as it already is for `src`.

### G-25. The hook can't be told which settings to use

**Low · CONFIRMED · Effort S · [#192](https://github.com/robbietuk/guardlint/issues/192)**
`crates/guardlint/src/main.rs:63`

**What is wrong:** `hook` has no `--config`. A project whose CI runs `check --config tools/guardlint.toml` gets other settings in the hook, without a note.

**How it fails:** ```
$ echo {} | guardlint hook --config x.toml
error: unexpected argument '--config' found         (exit 2)
```

Exit code 2 also means that the agent sees this usage error after every edit.

**Suggested fix:** Accept `--config`, relative to `CLAUDE_PROJECT_DIR`, and let usage errors of `hook` exit with 1.

### G-26. With two agents in one checkout, the one that made a change may never hear about its finding

**Low · CONFIRMED · Effort M · [#193](https://github.com/robbietuk/guardlint/issues/193)**
`crates/guardlint_core/src/changes.rs:112`, `crates/guardlint/src/hook.rs:24`

**What is wrong:** The record of what the hook looked at is shared, and the session is not read. Decision 58 accepts that a new agent isn't told again. It doesn't say that the author may hear nothing.

**How it fails:** Agent A adds a banned call with a shell command, and agent B's hook runs first:

```
$ hook, session B, command "ls"                    -> a.py:2:1: local/x: ... (exit 2)
$ hook, session A, the command that wrote the call -> nothing (exit 0)
```

**Suggested fix:** Keep the record by `session_id` and drop old ones, or name this in decision 58 and the guide.

### G-27. A broken link called pyproject.toml still drops the settings without a word

**Low · CONFIRMED · Effort S · [#194](https://github.com/robbietuk/guardlint/issues/194)**
`crates/guardlint_core/src/config.rs:366`

**What is wrong:** `is_file()` is false for a broken link, so the search goes on. [#117](https://github.com/robbietuk/guardlint/issues/117) names this case and is closed. `guardlint.toml` and the baseline as broken links are errors now, as intended.

**How it fails:** ```
$ ln -s missing pyproject.toml
$ guardlint check
0 problems in 1 file          (default rules, no message)
```

**Suggested fix:** Print a note when `pyproject.toml` exists by `symlink_metadata` but not by `is_file`.

What is left of [#117](https://github.com/robbietuk/guardlint/issues/117). [#72](https://github.com/robbietuk/guardlint/issues/72) has the case of a broken `pyproject.toml` beside a `guardlint.toml`.

### G-28. A blank in a call also takes a named argument, *args or **kwargs, which the guide does not say

**Low · CONFIRMED · Effort S · [#195](https://github.com/robbietuk/guardlint/issues/195)**
`crates/guardlint_core/src/pattern.rs:872`, `docs/configuration.md (Patterns)`

**What is wrong:** The guide says that `$X` stands for one expression, statement or name. In a `case`, `C($X)` does not match `C(x=1)`, and a test says so. No test covers the call.

**How it fails:** The pattern `f($X)` matches `f(k=1)`, `f(*a)` and `f(**a)`.

**Suggested fix:** Say so in the guide and add a test, or accept only expressions.

### G-29. Deeply nested ifs in an except block make guardlint hang

**Low · CONFIRMED · Effort S · [#196](https://github.com/robbietuk/guardlint/issues/196)**
`crates/guardlint_plugins/src/exceptions.rs:718`

**What is wrong:** `only_raises` calls itself twice for each nested block, so the time doubles with each level. The rule is on by default.

**How it fails:** An `except` with nested `if x:` and a `raise` in the innermost:

| Levels | Time |
| --- | --- |
| 20 | 0.07 s |
| 24 | 0.49 s |
| 26 | 1.9 s |
| 30 | 28 s |

Nobody writes this by hand, but one generated file stops the run.

**Suggested fix:** Let one function return whether a block raises, does nothing or does something else, so that each block is read once. Test 60 levels with a time limit.

### G-30. no-dynamic-access misses "name" in vars(x), x.__setattr__ and object.__getattribute__

**Low · CONFIRMED · Effort S · [#197](https://github.com/robbietuk/guardlint/issues/197)**
`crates/guardlint_plugins/src/attributes.rs:149`

**What is wrong:** [#114](https://github.com/robbietuk/guardlint/issues/114) closed the way around this default rule through `vars()` and `__dict__`. Its own examples are reported now, but these do the same as `hasattr`, `setattr` and `getattr`.

**How it fails:** ```python
"name" in vars(user)
user.__setattr__("name", 1)
object.__getattribute__(user, "name")
hasattr(user, "name")
```

Only line 4 is reported.

**Suggested fix:** In `lookup`, add `in` and `not in` with `vars(x)` or `__dict__`, and these methods with a plain string. Leave out `object.__setattr__(self, ...)`, which frozen classes need.

Follow-up to [#114](https://github.com/robbietuk/guardlint/issues/114).

### G-31. no-unproven-import reports code that already fails for None

**Low · CONFIRMED · Effort S · [#198](https://github.com/robbietuk/guardlint/issues/198)**
`crates/guardlint_plugins/src/guesses.rs:393`, `crates/guardlint_plugins/src/guesses.rs:452`

**What is wrong:** Decision 59 leaves out `Path(module.__file__)`, because it raises for `None`. So do a method, an index and `+`, but they are reported.

**How it fails:** ```python
import engine
A = engine.__file__.rsplit("/", 1)[0]
B = engine.__file__[:-3]
```

Both lines are reported with "`__file__` is None when the import only found an empty folder".

**Suggested fix:** Skip a `module.__file__` whose attribute, index or sum is taken. Keep reporting `getattr(m, "__file__", "")`.

[#162](https://github.com/robbietuk/guardlint/issues/162) has the case with a check for None in front.

### G-32. The advice of no-manual-file-digest gives another hash when the hash has settings

**Low · CONFIRMED · Effort S · [#199](https://github.com/robbietuk/guardlint/issues/199)**
`crates/guardlint_plugins/src/modern/statements.rs:76`, `crates/guardlint_plugins/src/modern/statements.rs:283`

**What is wrong:** The help says to pass the name of the hash, and to use `lambda: digest` only for a hash with other data in it. The name drops settings such as `digest_size=8` or `usedforsecurity=False`.

**How it fails:** A loop over `hashlib.blake2b(digest_size=8)` is reported. For the same data it gives `4adf4367f96e584f`, and `hashlib.file_digest(file, "blake2b")` gives 128 digits that start with `0909377ad35110cafb29`. No error is raised.

**Suggested fix:** Say "If the hash has other data or settings, such as `usedforsecurity=False`, pass `lambda: digest`".

### G-33. no-os-chdir says that nothing changes the folder back, also about the line that does

**Low · CONFIRMED · Effort S · [#200](https://github.com/robbietuk/guardlint/issues/200)**
`crates/guardlint_plugins/src/modern/names.rs:175`

**What is wrong:** The message is fixed text. The advice is right, but the claim is not.

**How it fails:** ```python
old = os.getcwd()
os.chdir("b")
try:
    run()
finally:
    os.chdir(old)     # "changes the folder for the whole program, and nothing changes it back"
```

**Suggested fix:** Say "changes the folder for the whole program, and does not change it back by itself".

### G-34. The advice of no-object-sentinel crashes for a local variable called sentinel

**Low · CONFIRMED · Effort S · [#201](https://github.com/robbietuk/guardlint/issues/201)**
`crates/guardlint_plugins/src/modern/statements.rs:250`

**What is wrong:** `sentinel = object()` in a function is a usual spelling, as in `heapq`. The help leads to `sentinel = sentinel("sentinel")`, where the name is local before it has a value.

**How it fails:** With `target-version = "py315"`, `sentinel = object()` in a function is reported. Written as advised, it raises `UnboundLocalError`. That follows from how Python treats local names, and a reviewer saw it on 3.15.0b4.

**Suggested fix:** When the variable is called `sentinel`, add "and give it another name, because `sentinel` is now the function".

### G-35. no-type-checking-imports promises that a lazy import costs nothing, but a data class loads it at once

**Low · CONFIRMED · Effort S · [#202](https://github.com/robbietuk/guardlint/issues/202)**
`crates/guardlint_plugins/src/modern/imports.rs:39`

**What is wrong:** `@dataclass` and `NamedTuple` read the annotations while the class is made, which loads the module.

**How it fails:** On Python 3.15.0b4, where `heavy.py` prints a line when it is loaded:

```python
from dataclasses import dataclass
lazy from heavy import Heavy
@dataclass
class A:
    h: Heavy
print("done")
```

This prints `heavy loaded`, then `done`. With `if TYPE_CHECKING:` it prints only `done`.

**Suggested fix:** Say "loaded when the name is used, or when something reads the annotations, as `@dataclass` does".

### G-36. no-silent-fallback reports handlers that hide nothing

**Low · CONFIRMED · Effort S · [#203](https://github.com/robbietuk/guardlint/issues/203)**
`crates/guardlint_plugins/src/exceptions.rs:538`

**What is wrong:** A handler that ends in `assert False`, or that sets a flag which leads to a `raise` after the `try`, is told that nothing records the error. `no-error-hiding-helper` in the same plugin knows the second shape (`fails_in`).

**How it fails:** ```python
failed = False
try:
    x = d["a"]
except KeyError:      # reported
    failed = True
if failed:
    raise RuntimeError
```

`except KeyError: assert False, "never"` is reported too.

**Suggested fix:** Count `assert False` as a raise, and use `fails_in` for the statements after the `try`.

[#139](https://github.com/robbietuk/guardlint/issues/139) has the case of retry loops, and [#116](https://github.com/robbietuk/guardlint/issues/116) other untrue messages of this rule.

### G-37. The advice of no-manual-cached-property gives stale values when a callback resets the value

**Low · CONFIRMED · Effort S · [#204](https://github.com/robbietuk/guardlint/issues/204)**
`crates/guardlint_plugins/src/modern/classes.rs:214`, `crates/guardlint_plugins/src/modern/classes.rs:257`

**What is wrong:** `self._x = None` in `__init__` is skipped as the first value, also inside a function that is defined there and runs later.

**How it fails:** ```python
def __init__(self, bus):
    self._x = None
    def reset():
        self._x = None
    bus.append(reset)
```

A property `x` that caches in `_x` is reported. With `cached_property`, the reset no longer has any effect, so the old value stays.

**Suggested fix:** Stop skipping `None` inside a nested function.

### G-38. no-manual-deprecation says that nothing marks a function that has @deprecated already

**Low · CONFIRMED · Effort S · [#205](https://github.com/robbietuk/guardlint/issues/205)**
`crates/guardlint_plugins/src/modern/statements.rs:122`, `crates/guardlint_plugins/src/modern/statements.rs:232`

**What is wrong:** The rule does not look at the decorators. `@deprecated(..., category=None)` with a warning by hand is the usual way to have both.

**How it fails:** ```python
@deprecated("use new", category=None)
def old() -> None:
    warnings.warn("use new", DeprecationWarning, stacklevel=2)
```

This is reported as "only running the code shows that `old` is deprecated", which is untrue. Removing only the call, as advised, also ends the warning.

**Suggested fix:** With such a decorator, say "`old` has `@deprecated` and warns by hand too: remove `category=None` and the call".

### G-39. no-number-for-unknown misses x if x else 0

**Low · CONFIRMED · Effort S · [#206](https://github.com/robbietuk/guardlint/issues/206)**
`crates/guardlint_plugins/src/guesses.rs:973`

**What is wrong:** `x or 0` is reported, but `x if x else 0`, `0 if not x else x` and `if not x: return 0` do the same and are not. The rule is off by default.

**How it fails:** ```python
def f(size: int | None):
    a = size or 0               # reported
    b = size if size else 0     # not reported
```

**Suggested fix:** Let `tests_unknown` accept the bare value and `not value`, when the other branch is that value.

### G-40. No test reads the messages of most built-in rules

**Low · CONFIRMED · Effort M · [#207](https://github.com/robbietuk/guardlint/issues/207)**
`crates/guardlint/tests/check/built_in_rules.rs`

**What is wrong:** `guardlint test` only asks whether a snippet has a finding. A swapped message, a certain finding that becomes possible, or a wrong place would pass CI.

**How it fails:** None of 21 message parts searched for occurs in `crates/guardlint/tests`, among them "ends the loop", "nothing records it" and "nothing changes it back". Only 6 of the 18 rows of `BACKPORTS` are in a test or an example. No changed build was tried.

**Suggested fix:** Add one test with a snippet for each message, comparing line, column, certainty and text, and one loop over `BACKPORTS`.

### G-41. The time limit does not end the wait when a Python rule started another program

**Low · CONFIRMED · Effort M · [#208](https://github.com/robbietuk/guardlint/issues/208)**
`crates/guardlint_plugins/src/python.rs:261`, `crates/guardlint_plugins/src/python.rs:283`

**What is wrong:** At the limit only the Python process is stopped. A program that the rule started lives on and holds guardlint's error output open, so whoever reads it through a pipe keeps waiting: the agent hook, pre-commit or CI.

**How it fails:** With `time-limit = 3` and a rule that runs `sleep 21`:

```
$ time (guardlint check 2>&1 | cat)
error: the rule `python/slow` failed: it was stopped at the time limit of 3s. ...
real    0m21.280s
```

Written to a file instead, guardlint ends after 3.3 s, but the program keeps running.

**Suggested fix:** Start the host in a process group of its own (a job object on Windows), and stop the group at the limit and in `Drop`. Ctrl-C then has to be passed on.

[#28](https://github.com/robbietuk/guardlint/issues/28) added the limit, which works for the rule itself.

### G-42. bad or good given as one string is taken apart into letters

**Low · CONFIRMED · Effort S · [#209](https://github.com/robbietuk/guardlint/issues/209)**
`python/guardlint/__init__.py:270`

**What is wrong:** `uses` and `classes` refuse a plain string. `bad` and `good` accept one, and each letter becomes an example.

**How it fails:** With `good="import os\nos.getenv('A')"`, `guardlint test` reports that `.`, `(` and `'` could not be parsed. `good="import os"` passes, one letter at a time, so the code that was meant is never tried.

**Suggested fix:** Check them with `names()` as well.

### G-43. Importing one listed rule file from another stops the run with a wrong reason

**Low · CONFIRMED · Effort S · [#210](https://github.com/robbietuk/guardlint/issues/210)**
`python/guardlint/_host.py:98`

**What is wrong:** A rule file is loaded under a name of guardlint's own, so `import b` loads it a second time and registers its rules again.

**How it fails:** With `paths = ["lint/a.py", "lint/b.py"]` and `import b` in `a.py`:

```
$ guardlint check
error: two rules are called `python/two`
```

There is only one. `from . import b` works.

**Suggested fix:** Register the module under its plain name too, or skip a rule from a file that is already loaded. Otherwise, name `from . import` in the error.

### G-44. Stopping guardlint leaves two folders in the temporary directory

**Low · CONFIRMED · Effort S · [#72](https://github.com/robbietuk/guardlint/issues/72) (existing issue)**
`crates/guardlint_plugins/src/python.rs:193`

**What is wrong:** The temporary folders are removed only by `Drop`, which does not run when Ctrl-C ends the process.

**How it fails:** An endless rule, stopped with SIGINT after 2 s, leaves two `.tmp...` folders: the probe files, and the package with the compiled code of everything that the rules imported.

**Suggested fix:** Let the host remove its folder before it exits, or handle the signal in guardlint.

### G-45. Behaviour that works today but that no test covers

**Low · CONFIRMED · Effort M · [#211](https://github.com/robbietuk/guardlint/issues/211)**
`crates/guardlint/tests/check/bans.rs`, `crates/guardlint/tests/check/since.rs`, `crates/guardlint/tests/check/hook.rs`, `crates/guardlint/tests/check/python_plugins.rs`

**What is wrong:** Each of these works at this commit. Removing or breaking it would, as far as the tests can be read, go unnoticed. No changed build was tried.

**How it fails:** - **Notebooks:** no test names one, although the documented hook sends them. Their line numbers count through all cells joined together, which nothing says.
- **git's own variables:** no test sets `GIT_DIR` or `GIT_INDEX_FILE`, which git sets for hooks and `git.rs:20-23` removes. The `git` helper of the tests does not remove them either.
- **Hook:** `hook --no-python-plugins`, and the lock that makes two hooks at once wait for each other.
- **Python rules:** `certain` and `unknown=False` for `@rule`, and one time limit across several parts of a large project.
- **Notes:** when git can't list the files, and when git's rename limit is reached.

**Suggested fix:** One short test for each.

[#72](https://github.com/robbietuk/guardlint/issues/72) says that notebooks are left out of a full run and not documented.

## Themes

- **Silence where a check does not run.** guardlint promises that a mistake is never a rule that silently does nothing. That is kept for bans and
  patterns, but not for the hook and Python rules: G-07, G-24, G-27, G-13, and for a missing package G-03.
- **Three ways to choose files.** A full run, a named file and the hook each decide for themselves: G-05, G-07, G-08, G-24. One shared function for
  "does this project check this file?" would settle them together.
- **Two names, one definition.** Matching compares definitions in the stubs. Mostly right, it fails where one definition serves two
  names, or two serve one: G-01, G-04, G-14.
- **Advice that is right in general, but wrong in a known case.** Messages are fixed text: G-09, G-10, G-32, G-33, G-34, G-35, G-37, G-38. No test reads most of them (G-40).
- **Notebooks work half-way.** They are checked when named and in the hook, but not in a full run, and no test covers them: G-18, G-45.

## Does it meet its goals, and who is it for?

| Goal in `docs/goals.md` | Verdict |
| --- | --- |
| 1. A core with plugins | Met |
| 2. Meaning, not spelling | Met for bans, apart from G-01, G-02, G-04 and [#112](https://github.com/robbietuk/guardlint/issues/112) |
| 3. Rules without Rust | Met. Every documented example passes `guardlint test` |
| 4. Fast | Met: 0.21 s against 6.37 s for Pylint on 53,819 lines, with `benchmark/run.py` |
| 5. Easy to install | Met: packages for seven systems and a source package |
| 6. Tested by example | Mostly: a rule without a bad example only gets a warning |
| 7. Old code | Met for visible files. G-05, G-21, G-22 are the gaps |
| 8. Messages to act on | Met, apart from the wrong advice above |

**Who would use it:** teams with typed Python that have rules of their own, such as "no `commit()` on a connection", and that let agents write
code. They would write bans, run them in pre-commit and CI, and tell the agent through the hook. Ruff can't do bans that depend on types.
Untyped code gains little, as the README says.

**Misaligned:**

- Goals and README put a project's own rules first, but a newcomer meets nine built-in rules first. By the README's own count, 20 of 49 of
  their findings were worth a change.
- `docs/goals.md` does not mention the hook or `--since`, which are now central.

## Workflows traced

1. **A ban, from the settings to the finding:** sound. G-01, G-02, G-03, G-04 are on this path.
2. **`baseline`, then `check`, and `check --since`:** sound, tried with renames, worktrees, merges, encodings, submodules and real git hooks. Hidden files are the gap (G-05).
3. **An agent's edit, through the hook:** sound in a plain checkout, not in a worktree (G-07).
4. **A rule in Python, from the guide to the finding:** works as the guides describe. G-13, G-42, G-43, G-41 are the rough edges.
5. **A tag, to PyPI:** read, not run. Permissions, pinned actions and the approval step look right.

## Fixes from the review of 0.1.0 ([#96](https://github.com/robbietuk/guardlint/issues/96) to [#118](https://github.com/robbietuk/guardlint/issues/118))

- **They hold:** 96, 97, 98, 101, 102, 103 (the option it added), 104, 105, 106, 107, 111 and 113. 113 was judged from its tests.
- **They hold, with a gap:** 110 (G-22), 114's idea in other spellings (G-30) and 117 (G-27).
- **Still open, as their issues say:** 108, 112, 115 and 116.
- **Not checked again:** 99, 100, 109 and 118.
- **Of the older ones:** 24, 27, 33, 45 to 48, 50 to 53, 123 and 154 to 157 hold. 28 (G-41), 49 (G-05) and 153 (G-07) have a gap.

## Coverage

- **Read in full:** all source files of the three crates and the Python package, all tests, the workflows and scripts in `.github`, the benchmark, the settings files,
  README, CONTRIBUTING, SECURITY, CHANGELOG, and the guides in `docs/`.
- **Clean:** `place.rs` (read only, apart from what G-22 says), `imports.rs`, `operators.rs`, `standard_library.rs`, `context.rs`, `rule.rs`, `replaced.rs`, `examples.rs`, `comments.rs`, `structure.rs`,
  `generics.rs`, and the check and package workflows.
- **Skimmed:** `docs/decisions.md`, read where a finding touched it.
- **Skipped:** what the map lists as skipped.
- **Run a second time:** every Medium finding, and all Low ones except the numbers in G-23, the 30 levels in G-29, G-35 (it needs Python 3.15), the stale value in G-37, and G-16, which was read only. Counts over
  whole packages come from one run.
- **Not run:** Windows, macOS, conda, Pyright, a build from the source package, the workflows, and the hook inside a live Claude Code session.
- **No code was changed to see whether a test fails**, so the findings about tests rest on reading and searching.

## Open questions for the maintainer

1. Should a full run check hidden files that git tracks? It closes G-05 and the gap in CI, but brings new findings to existing projects.
2. Are notebooks supported? If so, a full run should check them, and a finding should name the cell.
3. Can a ban on `typing.X` ever mean `collections.abc.X` too? If not, G-01 needs no setting.
4. When a package is not installed, should guardlint follow it through the project's files (G-03), or only warn?
5. May a rule in Python start other programs? If not, the guide could say so (G-41).
6. `guardlint test` accepts a possible finding for a bad example, so a misspelt example can pass. Should it say so?
