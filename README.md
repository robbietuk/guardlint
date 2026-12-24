# guardlint

[![CI](https://github.com/robbietuk/guardlint/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/robbietuk/guardlint/actions/workflows/ci.yml?query=branch%3Amain)
[![Release to PyPI](https://github.com/robbietuk/guardlint/actions/workflows/release.yml/badge.svg?event=push)](https://github.com/robbietuk/guardlint/actions/workflows/release.yml)
[![PyPI version](https://img.shields.io/pypi/v/guardlint)](https://pypi.org/project/guardlint/)
[![Python version](https://img.shields.io/python/required-version-toml?tomlFilePath=https%3A%2F%2Fraw.githubusercontent.com%2Frobbietuk%2Fguardlint%2Fmain%2Fpyproject.toml)](https://github.com/robbietuk/guardlint/blob/main/pyproject.toml)
[![Licence](https://img.shields.io/github/license/robbietuk/guardlint?label=licence)](https://github.com/robbietuk/guardlint/blob/main/LICENSE)

guardlint is a Python linter for agentic workflows. It checks code as AI agents write it,
and tells them what to look at again before a person has to.

Agents write code quickly and repeat the same habits: reaching for `getattr`, hiding an
exception, leaving a comment about code that is gone. Asking for better code in a prompt
helps only some of the time. A lint runs every time.

> **Status: early.** guardlint works, but settings and lints may still change between versions.
> "Known gaps" below lists what it still misses.

## Simple lints, complete coverage, then judgement

1. **Lints are deliberately stupid.** Each one looks for one thing, such as any use of
   `getattr`. It does not guess whether that use is justified.
2. **Lints must be complete.** A lint should report every case it can identify, including
   renamed and indirect ones. A false alarm costs a moment's thought, but nobody finds out
   about a silent miss.
3. **Every finding is then assessed.** The agent, or a person, decides whether it applies
   to this code. A finding is a question that needs an answer, not proof of a mistake.

Splitting the work this way gives each side what it is good at. The linter is fast and
never gets bored, and the agent can read the surrounding code and understand why it is there.

### Example

Take a lint that bans `getattr`. All three functions in this file, `accounts.py`, are reported:

```python
from builtins import getattr as g


def email(user: User) -> str:
    return getattr(user, "email")


def name(user: User) -> str:
    return g(user, "name")


def load_handler(module: ModuleType, handler_name: str) -> Handler:
    return getattr(module, handler_name)
```

```console
$ guardlint check accounts.py
accounts.py:5:12: attributes/no-dynamic-access: `getattr` hides which attribute is used from the type checker
accounts.py:9:12: attributes/no-dynamic-access: `getattr` hides which attribute is used from the type checker
accounts.py:13:12: attributes/no-dynamic-access: `getattr` uses an attribute whose name is not a plain string

How to fix:
  attributes/no-dynamic-access: Use the attribute directly. If the type is not certain, make it certain: add the attribute to the class, use a Protocol, or check with isinstance. If the name is a variable, keep the values in a dictionary and look the name up there.

Look at each one. Fix it, or if the rule does not apply there, say why on that line:
  # guardlint: ignore[plugin/rule] the reason

3 problems in 1 file
```

The assessment is where they part ways:

| Finding | Does it apply? | What happens |
| --- | --- | --- |
| `email` | Yes, the attribute is known | Write `user.email` |
| `name` | Yes, it is the same problem under another name | Write `user.name` |
| `load_handler` | No, the name is only known at run time | Keep it, with an exception that says why |

The exception names the lint and gives the reason, on the line itself:

```python
    return getattr(module, handler_name)  # guardlint: ignore[attributes/no-dynamic-access] the plugin loader needs the name at run time
```

## In an agent's loop

1. The agent changes some code.
2. guardlint reports every finding, each with its location, the lint, and what to do instead.
3. The agent assesses each finding, then fixes it or records an exception with a reason.
4. guardlint runs again, and passes only when every finding has been dealt with. On old code,
   `guardlint baseline --allow-more` can record the existing findings first, so that only new ones fail.
5. The reviewer reads the exceptions in the diff, instead of hunting for the patterns.

The same check runs in [pre-commit](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#pre-commit) and in CI, so a
finding cannot be skipped by not running it.

Exceptions keep the assessment honest. Each must give a reason, and one that no longer
matches anything is itself a finding. `guardlint exceptions` lists them all with their
reasons, so the assessments can be reviewed together. If a lint's findings rarely apply in
your project, limit it to the folders where they do,
[allow what is normal there](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#allowing-what-is-normal-in-your-project), or
remove it.

## Where the lints come from

When the same review comment keeps coming back, turn it into a lint. guardlint is a core
library written in Rust, and every lint that ships with it is in a plugin. For your own,
simple lints need only a [config file](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#your-own-rules), and more
involved ones can be [written in Python](https://github.com/robbietuk/guardlint/blob/main/docs/python-plugins.md).

Run it beside [Ruff](https://docs.astral.sh/ruff/) and your type checker. guardlint does
not format code, check standard style or report type errors.

## Try it

You need Python 3.10 or newer.

```sh
pip install guardlint
```

There are packages for Linux, Alpine and macOS on x86-64 and ARM, and for Windows on x86-64.

Then, in your own project:

```sh
guardlint check        # report every finding
guardlint rules        # list the lints, and which ones run
guardlint exceptions   # list the exceptions, with their reasons
```

## Add it to pre-commit

**With uv:**

1. Add both tools to your project's development dependencies:

   ```sh
   uv add --dev pre-commit guardlint
   ```

2. Add this to `.pre-commit-config.yaml`:

   ```yaml
   repos:
   - repo: local
     hooks:
     - id: guardlint
       name: guardlint
       entry: uv run guardlint check
       language: system
       types_or: [python, pyi]
       require_serial: true
       verbose: true  # shows warnings even when the check passes
   ```

3. Turn the hook on, and check everything once:

   ```sh
   uv run pre-commit install
   uv run pre-commit run guardlint --all-files
   ```

From then on, `git commit` checks the changed Python files and stops when there is a finding. To
upgrade guardlint, run `uv lock --upgrade-package guardlint`.

**Without uv:** run `pip install pre-commit guardlint` in the project's environment, and use the
hook that this repository provides:

```yaml
repos:
- repo: https://github.com/robbietuk/guardlint
  rev: v0.1.0
  hooks:
  - id: guardlint
```

Then run `pre-commit install`. This hook runs the guardlint on your `PATH`, so activate the
environment before you commit. Otherwise it fails with "Executable `guardlint` not found".

If the first run reports a lot of old findings, `guardlint baseline --allow-more` records them, so
that only new ones fail. In CI, run `guardlint check` on the whole project, because a change in one file can
affect another.

## Add your own lints

Most lints need a few lines in `guardlint.toml`, and no Rust:

```toml
[[ban]]
id = "no-os-system"
names = ["os.system"]
message = "Use subprocess.run with a list of arguments."
bad = ["import os as o\no.system('ls')"]
good = ["class Fan:\n    def system(self) -> None: ...\nFan().system()"]
```

`guardlint test` checks that every `bad` snippet is reported and no `good` one is. Then
`guardlint check` runs it on your code.

A lint can also match a shape of code, match text, or be a Python function.
**[Adding a lint](https://github.com/robbietuk/guardlint/blob/main/docs/adding-lints.md)** covers each kind, step by step, with examples to copy.
It is written for coding agents. To have yours use it, put this in your project's `AGENTS.md` or
`CLAUDE.md`:

```markdown
Run `guardlint check` before you finish. For each finding, fix the code, or add
`# guardlint: ignore[plugin/rule] reason` if the rule does not apply there.
To add a lint, follow https://github.com/robbietuk/guardlint/blob/main/docs/adding-lints.md
```

## Known gaps

A lint should be complete, so a miss is a bug. These are known:

- A type in quotes inside a plain assignment, such as `Rows = Table["Any"]` when `Table` comes from a
  package that is not installed.
- Calls to a banned function through an attribute that renames it, such as `Box.grab`
  after `grab = getattr` in the class
  ([#18](https://github.com/robbietuk/guardlint/issues/18)).

A ban on one class's method depends on knowing the type of the object. Where nothing says
what it is, guardlint reports the call as possible rather than drop it, unless the ban opts out.

Next are [more ideas for lints](https://github.com/robbietuk/guardlint/issues/13).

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
install it. To build and test it from a clone, see [CONTRIBUTING.md](https://github.com/robbietuk/guardlint/blob/main/CONTRIBUTING.md).

### Dependencies

**To run it:** Python 3.10 or newer, and no other Python packages.

**To build it:** Rust 1.98 or newer, and these libraries. `rustup` picks the right Rust from
`rust-toolchain.toml`.

| Libraries | Used for |
| --- | --- |
| `ruff_python_parser`, `ruff_python_ast`, `ruff_notebook`, `ruff_db`, `ruff_source_file`, `ruff_text_size` | Reading Python code. These are [Ruff](https://github.com/astral-sh/ruff)'s own |
| `ty_python_semantic`, `ty_python_core`, `ty_module_resolver`, `ty_site_packages`, `ty_vendored` | Working out names and types. These are from [ty](https://github.com/astral-sh/ty), Ruff's type checker |
| `salsa` | Remembering results between questions. ty is built on it |
| `ignore`, `globset`, `regex` | Finding files, following `.gitignore`, and matching paths and text |
| `encoding_rs` | Reading files in the encoding they declare |
| `serde`, `serde_json`, `toml` | Reading settings, and writing JSON |
| `clap`, `anyhow`, `tempfile` | Command line, errors and temporary files |
| `mimalloc` | Handing out memory, on Alpine and other Linux systems with musl only |

Ruff's and ty's libraries change without notice, so they and `salsa` are pinned to exact versions
in [`Cargo.toml`](https://github.com/robbietuk/guardlint/blob/main/Cargo.toml), and upgraded together. `Cargo.lock` fixes all the others.
[Decision 2](https://github.com/robbietuk/guardlint/blob/main/docs/decisions.md) explains why guardlint is built on them.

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
