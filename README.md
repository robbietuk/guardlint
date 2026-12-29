# guardlint

[![CI](https://github.com/robbietuk/guardlint/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/robbietuk/guardlint/actions/workflows/ci.yml?query=branch%3Amain)
[![Release to PyPI](https://github.com/robbietuk/guardlint/actions/workflows/release.yml/badge.svg?event=push)](https://github.com/robbietuk/guardlint/actions/workflows/release.yml)
[![PyPI version](https://img.shields.io/pypi/v/guardlint)](https://pypi.org/project/guardlint/)
[![Python version](https://img.shields.io/python/required-version-toml?tomlFilePath=https%3A%2F%2Fraw.githubusercontent.com%2Frobbietuk%2Fguardlint%2Fmain%2Fpyproject.toml)](https://github.com/robbietuk/guardlint/blob/main/pyproject.toml)
[![Licence](https://img.shields.io/github/license/robbietuk/guardlint?label=licence)](https://github.com/robbietuk/guardlint/blob/main/LICENSE)

guardlint is a Python linter for agentic workflows. It checks the code AI agents write,
and tells them what to look at again before a person has to.

It is for projects with type hints that have a rule of their own, one that keeps being broken.
You write down what your project has agreed on, and guardlint enforces it. It follows aliases, imports
and types. So when it knows what an object is, a ban on one class's method leaves methods of other
classes alone, even with the same name.

> **Status: early.** Settings and lints may still change between versions, and
> [Known gaps](https://github.com/robbietuk/guardlint#known-gaps) lists what guardlint misses.
> Whether it makes agents write better code is
> [still an open question](https://github.com/robbietuk/guardlint/issues/84). Much of guardlint is
> written by Claude, Anthropic's AI model, for one maintainer.

## An example

Say your project has agreed never to call `commit()` on a database connection, because `with db:` also
rolls back when something fails. The project has these two files:

```python
# storage.py
import sqlite3


def open_db() -> sqlite3.Connection:
    return sqlite3.connect("app.db")
```

```python
# vcs.py
class Repo:
    def commit(self) -> None: ...
```

An agent adds `save.py`:

```python
from storage import open_db
from vcs import Repo


def publish(repo: Repo) -> None:
    db = open_db()
    db.execute("DELETE FROM drafts")
    db.commit()
    repo.commit()
```

The ban is a few lines in `guardlint.toml`, with examples that `guardlint test` checks:

```toml
[[ban]]
id = "no-direct-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`, which also rolls back when something fails."
bad = ["import sqlite3\nsqlite3.connect('app.db').commit()"]
good = ["class Repo:\n    def commit(self) -> None: ...\nRepo().commit()"]
```

guardlint reports `db.commit()` and leaves `repo.commit()` alone:

```console
$ guardlint check
save.py:8:5: local/no-direct-commit: `sqlite3.Connection.commit` is banned

How to fix:
  local/no-direct-commit: Use `with db:`, which also rolls back when something fails.

Look at each one and fix the cause. Code that does the same in a way that guardlint misses is not a fix.
If the rule does not apply there, say why on that line:
  # guardlint: ignore[plugin/rule] the reason

1 problem in 3 files
```

Nothing in `save.py` says that `db` is a connection. guardlint knows it from the return type of
`open_db`, in another file. Where nothing says what an object is, as in code without type hints,
guardlint reports the call as possible, unless the ban sets `unknown = "ignore"`. Do that for a common
method name, such as `get`, in code with few type hints.

Your next rule can come from your next review:
[from review comment to rule](https://github.com/robbietuk/guardlint/blob/main/docs/adding-lints.md#from-review-comment-to-rule) shows an agent how, with rules to copy.

## What it can do

**Find what you ban**

- [Ban a function, class or method](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#bans-a-function-class-method-or-module),
  also under another name, through a re-export or on a subclass.
- Ban a module where it is imported directly, though not through a re-export.
- [Match a shape of code](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#patterns-a-shape-of-code), such as `subprocess.run`
  with `shell=True`. This compares spelling, so an alias is missed.
- [Match text](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#text-a-regular-expression) in comments, strings or whole files
  with a regular expression.
- [Run your own Python function](https://github.com/robbietuk/guardlint/blob/main/docs/python-plugins.md) on each use of a name, with its arguments and
  their types, or on a whole file.
- Look for habits common in agent-written code, with 50 [built-in lints](https://github.com/robbietuk/guardlint#built-in-lints), 17 of them on by default.
- Ask for newer ways to write something when the project's Python has them.

**Deal with what it finds**

- Say what to do instead, in your own words.
- Keep an [exception](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#exceptions) on the line, or right above it, with its reason, and
  list them all for review. One without a reason, or that no longer matches anything, fails the check.
- [Refuse exceptions](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#rules-that-take-no-exceptions) for the lints
  that an agent must not wave through.
- [Record old violations](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#starting-on-code-that-already-has-violations), so that only
  new ones and changed ones fail.
- [Switch a lint off for some folders](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#settings-for-one-rule), or
  [allow what is normal in your project](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#allowing-what-is-normal-in-your-project).

**Fit into your project**

- Test each lint on its own good and bad snippets, with `guardlint test`.
- Run in the terminal, in pre-commit and in CI, and print text, JSON or GitHub annotations.
- Tell Claude Code about each file right after it changes it, also through a shell command, with
  [`guardlint hook`](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#telling-an-agent-after-each-edit).
- Work beside a formatter: exceptions and recorded violations survive a change of layout.

**Not yet**

- Tell most calls of a common method, such as `get`, from others in code with few type hints.
  `unknown = "ignore"` leaves out the uncertain ones.

It does not fix code for you, or check languages other than Python.

## Why not just Ruff?

Use [Ruff](https://docs.astral.sh/ruff/) too. It has hundreds more rules, fixes many of them for you and
formats code. guardlint is for what your project wants to ban and Ruff can't express:

- **Bans that depend on types.** Ruff can ban a function by its full name, and follows aliases. Given
  the same ban on `sqlite3.Connection.commit`, Ruff 0.17.8 reports nothing in the example above.
- **Your own lints.** Ruff [does not support custom rules or plugins](https://docs.astral.sh/ruff/faq/)
  yet. In guardlint they are a few lines of settings, or a Python function.
- **Exceptions with a reason.** Ruff can report a `noqa` that is no longer needed. guardlint does the
  same for its exceptions, and also fails when one gives no reason.

| Also compared with | The difference |
| --- | --- |
| A type checker, such as ty, Pyrefly or mypy | It finds mistakes in types. `db.commit()` is not one, so it passes |
| [Pylint](https://pylint.readthedocs.io) | It infers types and takes plugins, but it is much slower and each custom rule is a Python class |
| [Semgrep](https://semgrep.dev) and [ast-grep](https://ast-grep.github.io) | They match the shape of code, in many languages. Semgrep follows some types within a file. Choose one of them if your code has few type hints, or if the shape is enough. Choose guardlint if it depends on what an object is, and that is said in another file |
| [AgentLint](https://pypi.org/project/agentlint/) | It checks an agent's edits and shell commands, and the changes in a pull request, with packs of rules and your own. guardlint checks whole Python projects, and its bans follow types |

**Speed.** On Pylint's own source, 53,819 lines, guardlint ran four checks in 0.15 seconds. Pylint
took 4.70 seconds for the same four.
[How well it works](https://github.com/robbietuk/guardlint/blob/main/docs/evaluation.md) has more measurements.

## Built-in lints

These look for habits common in agent-written code. Seventeen are on by default:

| Lint | What it bans |
| --- | --- |
| `attributes/no-dynamic-access` | `getattr`, `setattr`, `hasattr` and `delattr`, and the same through `vars()`, `__dict__` or a method such as `__setattr__` |
| `exceptions/no-silent-fallback` | Catching an error and carrying on with a made-up value |
| `exceptions/no-error-hiding-helper` | Calling a helper that runs a function and hides every error in it, if the helper is in the same file |
| `exceptions/no-error-as-result` | Returning the text of an error where a result is expected, as in `return f"Error: {error}"` |
| `guesses/no-unproven-import` | Reading a module's `__file__` without treating `None` as a failed import. An empty folder imports too |
| `guesses/no-cause-from-error-text` | Deciding what went wrong by looking for words in an error message |
| `tests/no-either-or-assert` | Tests that accept either of two answers, as in `assert response.status_code in (200, 404)` |
| `tests/no-guarded-assert` | Asserting something about a result only if the result is there, as in `if users: assert users[0] == "Ann"` |
| `tests/no-unfailing-assert` | Assertions that can't fail the test: `assert True`, `len(x) >= 0`, or an `except Exception` around them |
| `tests/no-skip-on-error` | Skipping a test because anything at all went wrong |
| `tests/no-test-detection` | Code outside of tests that asks whether a test is running |
| `typing/no-unexplained-ignore` | Switching off a check, as with `# type: ignore`, without saying why |
| `comments/no-compat` | Comments about backwards compatibility and legacy code |
| `comments/no-change-notes` | Comments that narrate an edit |
| `comments/no-unfinished` | Comments that admit the work is not finished, such as `TODO` or "for now" |
| `structure/max-file-lines` | Files longer than 1,000 lines |
| `structure/no-hidden-global` | Setting a local variable where `global` is missing, so that the module's variable stays `None` for the functions that read it |

Ruff covers part of two: `B009` reports `getattr` with a fixed name, and `FIX`, which is off by default, reports comments that start with
`TODO`, `FIXME`, `XXX` or `HACK`.

Seventeen more are [off by default](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#rules-that-are-off-by-default):

| Lint | What it bans |
| --- | --- |
| `exceptions/no-swallowed-errors` | Catching an error and doing nothing. Ruff [finds nearly all of these](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#rules-that-are-off-by-default) with one setting |
| `exceptions/no-broken-promise` | Catching an error that the docstring says the function raises, without raising it again. Best for [code that a change touches](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#promises-in-docstrings) |
| `attributes/no-dict-access` | Every other use of `vars()`, `__dict__`, and `__setattr__` and its relatives |
| `structure/max-instance-attributes` | Classes with more than 7 attributes |
| `guesses/no-number-for-unknown` | Putting a made-up number where a value is missing |
| `guesses/no-get-chain` | `.get("a", {}).get("b")`, where a missing dictionary and a misspelt key look the same |
| `guesses/no-default-encoding` | Reading or writing text without `encoding=`, which then depends on the system |
| `structure/no-import-cycles` | Files that import each other, directly or through others |
| `structure/no-discarded-argument` | `del x` or `_ = x` for an argument that the function never uses |
| `structure/no-empty-function` | A function with a docstring and nothing else |
| `structure/no-copied-function` | A function with the same body as another one, also when its names and texts were changed |
| `structure/no-copied-fields` | A data class with the same fields as another one |
| `structure/no-unused-private-function` | A function whose name starts with `_` and that nothing in the project uses |
| `tests/no-existence-test` | Tests that only assert that something is there, with `is not None`, `callable()` or `hasattr()` |
| `changes/no-weaker-test` | Skipping a test that ran before, or marking it `xfail`. It works only in `guardlint check --since` |
| `typing/no-any` | `typing.Any` |
| `typing/no-object` | `object` as a type, as in `x: object`, `dict[str, object]` and `cast(object, x)` |

The plugin `modern` has 16 more, for projects that want the newest way to write something. They are off by
default too. `extend-select = ["modern"]` turns them all on, and each runs only when the
oldest Python that the project supports has what it asks for. If neither `target-version` nor
`requires-python` says which Python that is, they all run:

| Lint | What it bans | Use instead |
| --- | --- | --- |
| `modern/no-old-generics` | `TypeVar`, `ParamSpec`, `TypeVarTuple` and `AnyStr` | `class Box[T]` and `def first[T](...)` |
| `modern/no-backports` | Packages such as `pytz`, `tomli`, `importlib_metadata` and `exceptiongroup` | The standard library |
| `modern/no-import-fallback` | `except ImportError` around what every supported Python has, such as `tomllib` | The import alone |
| `modern/no-manual-event-loop` | `get_event_loop`, `new_event_loop` and `run_until_complete` | `asyncio.run` or `asyncio.Runner` |
| `modern/no-gather` | `asyncio.gather` and `ensure_future` | `asyncio.TaskGroup` |
| `modern/no-default-executor` | `loop.run_in_executor(None, ...)` | `asyncio.to_thread` |
| `modern/no-manual-deprecation` | A function that always warns with `DeprecationWarning` | `@warnings.deprecated` |
| `modern/no-typeguard` | `TypeGuard` | `TypeIs` |
| `modern/no-future-annotations` | `from __future__ import annotations` | Nothing |
| `modern/no-type-checking-imports` | Imports under `if TYPE_CHECKING:` | `lazy from shapes import Circle` |
| `modern/no-object-sentinel` | `MISSING = object()` | `MISSING = sentinel("MISSING")` |
| `modern/no-manual-file-digest` | A loop that reads and hashes a file | `hashlib.file_digest` |
| `modern/no-manual-cached-property` | A property that keeps its value in an attribute | `functools.cached_property` |
| `modern/no-dict-unpack-merge` | `{**a, **b}` | `a \| b` |
| `modern/no-os-walk` | `os.walk` | `Path.walk` |
| `modern/no-os-chdir` | `os.chdir` | `contextlib.chdir` |

**Expect findings that need no change.** On three real projects, partly written by coding agents,
Claude judged 20 of 49 findings from `no-dynamic-access`, `no-silent-fallback` and `no-change-notes` to be worth a code change.
Another 93 were from `no-unexplained-ignore`, and at least 31 of those comments suppressed nothing. On code that is already there, the first run can
report a lot: 176 findings in requests and 113 in click.
[What they were](https://github.com/robbietuk/guardlint/blob/main/docs/evaluation.md#the-first-run-on-six-packages)
shows which lints make the most.

## Try it

You need Python 3.10 or newer.

```sh
pip install guardlint
```

There are packages for Linux, Alpine and macOS on x86-64 and ARM, and for Windows on x86-64.
Elsewhere, pip builds guardlint from source. That takes several minutes, a C compiler
and Rust 1.98 or newer.

Without pip, from the first release after 0.4.0 on, download the program from the [newest release](https://github.com/robbietuk/guardlint/releases/latest), or run
`mise use github:robbietuk/guardlint`. On other kinds of Linux, take a file with `musl` in its name. The programs are not signed for macOS, which
refuses one that a browser downloaded until you run `xattr -d com.apple.quarantine guardlint`. Rules in Python still need a Python.

On GitHub, this page can describe changes that are not released yet. The [changelog](https://github.com/robbietuk/guardlint/blob/main/CHANGELOG.md)
lists them under "Unreleased", and `guardlint rules` shows what your version has.

Then, in your own project:

```sh
guardlint check        # report every finding
guardlint rules        # list the lints, and which ones run
guardlint exceptions   # list the exceptions, with their reasons
```

guardlint runs the lints in Python that a project's settings name. For a project that you do not trust, use
`--no-python-plugins`. git then starts no programs that the project's git settings name, either.

## Simple lints, then judgement

guardlint's lints are simple on purpose. Each looks for one thing and aims to report every case, without
guessing whether it is justified. A false alarm costs a moment's thought, but nobody finds out about a
silent miss. The agent, or a person, then decides about each finding: fix it, or say why it stays.

This one stays, and the reason is right above it for a reviewer to read:

```python
def load_handler(module: ModuleType, handler_name: str) -> Handler:
    # guardlint: ignore[attributes/no-dynamic-access] the plugin loader needs the name at run time
    return getattr(module, handler_name)
```

### In an agent's loop

1. The agent changes some code.
2. guardlint reports every finding, each with its location, the lint, and what to do instead.
3. The agent assesses each finding, then fixes it or records an exception with a reason.
4. guardlint runs again, and passes only when every finding has been dealt with. On old code,
   `guardlint baseline --allow-more` can record the existing findings first, so that only new ones fail.
5. The reviewer reads the exceptions in the diff, instead of hunting for the patterns.

In Claude Code, [`guardlint hook`](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#telling-an-agent-after-each-edit)
does steps 2 and 4 after each edit and shell command, and asks once more about what is left when the agent wants to stop. `guardlint setup claude` sets it up. The same check runs in [pre-commit](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#pre-commit) and in CI, so a
finding cannot be skipped by not running it.

Exceptions keep the assessment honest. Each must give a reason, and one that no longer
matches anything is itself a finding. `guardlint exceptions` lists them all with their
reasons, so the assessments can be reviewed together. If a lint's findings rarely apply in
your project, limit it to the folders where they do,
[allow what is normal there](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#allowing-what-is-normal-in-your-project), or
remove it.

## Add it to pre-commit

1. [Install pre-commit](https://pre-commit.com/#install), for example with `uv tool install pre-commit`, and
   add this to `.pre-commit-config.yaml`:

   ```yaml
   repos:
   - repo: https://github.com/robbietuk/guardlint-pre-commit
     rev: v0.3.0
     hooks:
     - id: guardlint
   ```

2. Take the newest version, turn the hook on, and check everything once:

   ```sh
   pre-commit autoupdate --repo https://github.com/robbietuk/guardlint-pre-commit  # the newest version
   pre-commit install
   pre-commit run guardlint --all-files
   ```

From then on, `git commit` checks the changed Python files and stops when there is a finding. The
hook installs guardlint from PyPI, and `pre-commit autoupdate` upgrades it. The guardlint that you run yourself
or in CI is installed separately. Keep it at the same version, because a new one can find more, or use
[one that serves for both](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#pre-commit).

**If your environment is not in `.venv`**, this hook sees your packages only if it is a conda environment that is active when you
commit, and not `base`. Otherwise rules about them find less, and guardlint warns when a rule names a package that it can't see.
[Three ways to solve it](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#pre-commit).

If the first run reports a lot of old findings, `guardlint baseline --allow-more` records them, so
that only new ones fail. Or have a pull request report only what it adds, with
[`guardlint check --since origin/main`](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#checking-only-what-a-change-adds). In CI, run
`guardlint check` on the whole project, because a change in one file can affect another. On GitHub,
[one step](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#github-actions) does that and shows the findings
in the pull request.

## Add your own lints

Most need only a few lines in `guardlint.toml`, as in [the example above](https://github.com/robbietuk/guardlint#an-example).
`guardlint test` checks that every `bad` snippet is reported and no `good` one is.

A lint can also match a shape of code, match text, or be a Python function.
**[Adding a lint](https://github.com/robbietuk/guardlint/blob/main/docs/adding-lints.md)** covers each kind, step by step, with examples to copy.
It is written for coding agents. To have yours use it, put this in your project's `AGENTS.md` or
`CLAUDE.md`:

```markdown
Run `guardlint check` before you finish. For each finding, fix the code, or add
`# guardlint: ignore[plugin/rule] reason` on the line above if the rule does not apply there.
To add a lint, or turn a review comment into one, follow https://github.com/robbietuk/guardlint/blob/main/docs/adding-lints.md
```

## Known gaps

A lint should be complete, so a miss is a bug. These are known:

- A type in quotes inside a plain assignment, such as `Rows = Table["Any"]` when `Table` comes from a
  package that is not installed.
- Calls to a banned function through a class or an object that renames it, such as `Box.grab`
  after `grab = getattr` in the class. The assignment itself is reported. See
  [decision 9](https://github.com/robbietuk/guardlint/blob/main/docs/decisions.md#9-resolve-only-names-that-could-match).
- A banned module that is imported through a re-export.
- Methods of a package that is not installed in your project's environment. guardlint warns, but
  reports no calls to them on an object, such as `session.post()`, not even as possible.

A ban on one class's method depends on knowing the type of the object. Where nothing says
what it is, guardlint reports the call as possible rather than drop it, unless the ban opts out or
the class's package is not installed.

Patterns compare spelling, so they miss aliases by design. Use a ban where that matters.

There are [more ideas for lints](https://github.com/robbietuk/guardlint/issues/13).

## How it is built

guardlint is one program written in Rust, in three parts:

| Part | What it does |
| --- | --- |
| [`guardlint_core`](https://github.com/robbietuk/guardlint/tree/main/crates/guardlint_core) | The engine: reads files, works out what names refer to, runs the lints, applies exceptions |
| [`guardlint_plugins`](https://github.com/robbietuk/guardlint/tree/main/crates/guardlint_plugins) | The lints that ship with it, and the ones from your settings and Python files |
| [`guardlint`](https://github.com/robbietuk/guardlint/tree/main/crates/guardlint) | The command line and its output |

A run reads the settings, then checks the files in parallel. Ruff's parser reads each file, and
ty's engine works out what the names refer to. Lints written in Python run in one separate
process, which uses your project's own Python and is sent only the code it asked for.

[maturin](https://www.maturin.rs) packs the program as a Python package, so `pip` and `uv` can
install it. It needs no other Python packages.
[CONTRIBUTING.md](https://github.com/robbietuk/guardlint/blob/main/CONTRIBUTING.md) covers building it from a clone, and the libraries it is built on.

## More

- [Configuration](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md): settings, your own lints, exceptions, commands
- [Adding a lint](https://github.com/robbietuk/guardlint/blob/main/docs/adding-lints.md): steps for each kind, written for agents
- [Lints in Python](https://github.com/robbietuk/guardlint/blob/main/docs/python-plugins.md)
- [How well it works](https://github.com/robbietuk/guardlint/blob/main/docs/evaluation.md): speed, coverage and false alarms
- [Contributing](https://github.com/robbietuk/guardlint/blob/main/CONTRIBUTING.md)
- [Goals](https://github.com/robbietuk/guardlint/blob/main/docs/goals.md)
- [Decision log](https://github.com/robbietuk/guardlint/blob/main/docs/decisions.md): what was decided along the way, and why
- [Research](https://github.com/robbietuk/guardlint/blob/main/docs/research/README.md)

## Licence

[Apache-2.0](https://github.com/robbietuk/guardlint/blob/main/LICENSE)
