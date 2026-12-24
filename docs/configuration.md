# Configuration

Settings live in `guardlint.toml`, or under `[tool.guardlint]` in `pyproject.toml`. The
nearest one above the current folder is used, and every path in it is relative to its folder. A
`pyproject.toml` without that table is passed over, so a package inside a larger project follows
the larger project's settings.

Paths outside the current folder's project are checked with their own settings, so
`guardlint check project` works from anywhere. guardlint says so when it does that, and when a
path you name has nearer settings that are not used. One run uses one settings file: paths that
need different ones are an error, unless `--config` names the file to use.

```toml
include = ["src"]              # what to check when no path is given; default: everything
exclude = ["src/vendored"]     # files and folders to skip; .gitignore is honoured already
src = ["src"]                  # where imports start; default: `src` if it exists, and the root
python = ".venv"               # the project's environment; default: .venv, then the active one

select = ["attributes"]        # replaces the default set of built-in rules
extend-select = ["structure"]  # adds to it
ignore = ["attributes/no-dict-access"]
```

guardlint checks `.py`, `.pyi` and `.pyw` files, and scripts without an extension whose first line
runs Python. A file that git tracks is checked even when `.gitignore` lists it. A file named on the
command line, as pre-commit does, is skipped when it is outside `include` or in `exclude`, so that
the hook and a run on the whole project agree. A folder named there is checked.

Files and folders whose name starts with a dot are skipped, and so are symbolic links. To check
one anyway, name it on the command line. When guardlint checks the whole project, it warns about
patterns in `exclude` and `allow-in` that match nothing.

A selector is a rule (`attributes/no-dynamic-access`), a plugin (`attributes`) or `all`.
Rules you write yourself always run unless they are in `ignore`.

### Rules that are off because something else has them

guardlint runs beside Ruff and a type checker, and does not repeat them. These three stay
available for projects that use neither, with `extend-select`:

| Off by default | Use instead |
| --- | --- |
| `typing/no-any` | Pyrefly's `explicit-any` |
| `attributes/no-defined-outside-init` | Pyrefly's `implicitly-defined-attribute` |
| `typing/no-cast` | Ruff's `TID251` |

All three are off in Pyrefly and Ruff too, until you ask for them:

```toml
[tool.pyrefly.errors]
explicit-any = true
implicitly-defined-attribute = true

[tool.ruff.lint]
extend-select = ["TID251"]

[tool.ruff.lint.flake8-tidy-imports.banned-api]
"typing.cast".msg = "Narrow the type with isinstance or an assert."
```

### Settings for one rule

These work for any rule, whichever plugin it comes from:

```toml
[rules."attributes/no-dynamic-access"]
allow-in = ["src/plugins", "tests/**/test_loader.py"]   # the rule does not apply here
message = "Use the attribute, or add a Protocol."       # replaces the rule's help
```

A misspelt setting, rule or name is an error, never a rule that silently does nothing.

## Your own rules

Each has an `id`, a `message` that says what to do instead, and `bad` and `good` snippets.
`guardlint test` fails if a bad snippet is not flagged or a good one is. The full name of a
rule is `local/` and its id.

### Bans: a function, class, method or module

```toml
[[ban]]
id = "no-direct-http"
names = ["requests.get", "requests.Session.get"]
message = "Call `our_app.http.fetch`, which sets timeouts and retries."
bad = ["import requests as rq\nrq.get('https://example.com')"]
good = ["{}.get('key')"]
```

A ban follows what a name refers to, so aliases, re-exports and subclasses are caught, and
other things with the same name are not. Three details:

- **Objects with no known type.** A call such as `thing.commit()` is reported as possible
  when nothing says what `thing` is. Set `unknown = "ignore"` to leave those out.
- **Packages that are not installed.** guardlint warns, and matches by import name only.
  Methods can't be matched that way.
- **Inherited methods.** Banning `Child.save` when `save` is defined on `Parent` bans
  `Parent.save` everywhere, because that is what the name refers to.

### Patterns: a shape of code

```toml
[[pattern]]
id = "no-swallowed-error"
match = """
try:
    $$$BODY
except $ERROR:
    pass
"""
message = "Handle the error, or let it propagate."
```

`$X` stands for one expression, statement or name, and `$$$X` for any number. A blank used
twice must hold the same text both times, except `$_` and `$$$_`. `match` can be a list.
Patterns compare spelling: use a ban when an alias matters.

- **Arguments.** Named arguments match in any order, and `$$$X` takes the rest. So
  `subprocess.run($$$_, shell=True)` finds `shell=True` wherever it is.
- **Functions and classes.** What the pattern leaves out can be anything: decorators, bases, a
  return type, `async`. That includes more decorators or bases than the pattern names. Parameters
  are different: `def $F():` has none, and `def $F($$$_):` has any.
- **Blanks** stand for something whole, not for part of a name or of the text in a string.

### Text: a regular expression

```toml
[[text]]
id = "no-banner-comments"
regex = "^#\\s*[-=]{5,}"
in = "comments"           # or "strings", or "file", the default
message = "Remove the banner. Split the module if it needs sections."
```

For anything these can't express, [write a rule in Python](python-plugins.md).

## Exceptions

guardlint's rules are simple on purpose and report everything they match. Someone, often an
agent, then decides about each finding: fix it, or record why the rule does not apply.

```python
value = getattr(module, name)  # guardlint: ignore[attributes/no-dynamic-access] name comes from config
```

A comment on its own line covers the statement below it, however many lines that takes. For a
function, a class or a block such as `if`, that is the decorators and the header, not the body.
Between the lines of a statement, it covers the next line. Exceptions go by line, so other code on
a covered line is covered too. An exception with no rule or no
reason is an error, and so is one that no longer matches anything. `guardlint exceptions`
lists them all with their reasons, for review.

Some findings have no code on their line:

- **A comment.** Put the exception above it, or at the end of it.
- **Text inside a long string or docstring.** Put it above the string, or after its last line.
- **A whole file.** Put it anywhere before the first code.

## Starting on code that already has violations

`guardlint baseline` counts today's violations for each file and rule and writes them to
`guardlint-baseline.json`. Commit it. From then on `check` fails only when a file has more
than its count, and says so when violations are gone. Run `baseline` again as violations are fixed: it refuses to record new ones
unless you pass `--allow-more`.

## pre-commit

Add guardlint to the project's development dependencies, then:

```yaml
- repo: https://github.com/robbietuk/guardlint
  rev: main   # use a tag once there is a release
  hooks:
  - id: guardlint
```

pre-commit checks only the changed files. Run `guardlint check` on the whole project in CI,
because a change in one file can change what a name means in another.

## Commands

| Command | What it does |
| --- | --- |
| `guardlint check [paths]` | Checks files. `--format json` or `github` changes the output. Paths are relative to the settings file, and in `github` to the repository |
| `guardlint rules` | Lists every rule and whether it runs |
| `guardlint test` | Runs each rule on its own snippets |
| `guardlint baseline` | Records today's violations |
| `guardlint exceptions [paths]` | Lists inline exceptions with their reasons |

Exit codes: 0 when clean, 1 when a rule was broken, 2 when guardlint could not run. Finding no
Python files at all is a 2, unless the paths given were single files.

A file that guardlint can't read is a finding, `guardlint/syntax-error`. Files are read in the
encoding they declare, as in `# coding: latin-1`, apart from a few that are rare, such as `cp437`.
Code with more than 1,000 brackets or 10,000 operators inside each other can't be read. Python
can't run that either.
