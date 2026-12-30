# Configuration

Settings live in `guardlint.toml`, or under `[tool.guardlint]` in `pyproject.toml`. The
nearest one above the current folder is used, and every path in it is relative to its folder. A
`pyproject.toml` without that table is passed over, so a package inside a larger project follows
the larger project's settings. One that is a broken link is passed over too, with a note.

Paths outside the current folder's project are checked with their own settings, so
`guardlint check project` works from anywhere. guardlint says so when it does that, and when a
path you name has nearer settings that are not used. One run uses one settings file: paths that
need different ones are an error, unless `--config` names the file to use.

```toml
include = ["src"]              # what to check when no path is given; default: everything
exclude = ["src/vendored"]     # files and folders to skip; .gitignore is honoured already
src = ["src"]                  # where imports start; default: the root, and `src` if it exists
python = ".venv"               # the project's environment; default: .venv, then the active one
target-version = "py312"       # the oldest Python supported; default: from requires-python

select = ["attributes"]        # replaces the default set of built-in rules
extend-select = ["structure"]  # adds to it
ignore = ["attributes/no-dict-access"]
```

guardlint checks `.py`, `.pyi`, `.pyw`, `.wsgi` and `.tac` files, and scripts without an extension or with `.cgi` whose
first line runs Python. A file that git tracks is checked even when `.gitignore` lists it. A file named on the
command line, as pre-commit does, is skipped when it is outside `include` or in `exclude`, so that
the hook and a run on the whole project agree. A folder outside `include` is checked when it is
named, but `exclude` always applies.

Jupyter notebooks (`.ipynb`) are checked when they are named, on the command line or in `include`, or edited by an agent that uses
[the hook](#telling-an-agent-after-each-edit). One whose `language_info` or `kernelspec` gives another
language is left out. The name of the kernel alone, such as `ir` for R, does not count. A line number
counts through the code cells, as if they were one file. An empty cell counts as one line, and a cell in another
language, such as `%%bash`, does not count.

Files and folders whose name starts with a dot are checked once git tracks them, as in `.github/scripts`. Until then
they are skipped, because most of them belong to tools. Symbolic links are always skipped. To check
one of these anyway, name it on the command line. When guardlint checks the whole project, it warns about
patterns in `exclude`, `only-in` and `allow-in` that match nothing. A rule that `only-in` leaves
without any checked file is an error, because it would never run.

A selector is a rule (`attributes/no-dynamic-access`), a plugin (`attributes`) or `all`.
Rules you write yourself always run unless they are in `ignore`. When no rule is left to run,
`check` fails instead of passing. So does a folder with settings in both `guardlint.toml` and
`pyproject.toml`, because one of them would be ignored.

### Rules that are off by default

Thirty-three built-in rules run only when `select`, `extend-select` or `check --select` names them, their
plugin or `all`. Settings for a rule do not switch it on. While a rule is off, exceptions for it
are not checked.

**Fourteen have findings that often are fine as they are, or cost something else.** Turn them on where they suit your code:

| Off by default | It suits |
| --- | --- |
| `attributes/no-dict-access` | Code where nothing should reach attributes by name |
| `exceptions/no-broken-promise` | Code that a change touches: see [below](#promises-in-docstrings) |
| `structure/max-instance-attributes` | Code with few large data classes |
| `guesses/no-number-for-unknown` | Code where a wrong number does harm, such as measurements |
| `guesses/no-get-chain` | Code that reads data into classes of its own, not settings files where every level is optional |
| `guesses/no-default-encoding` | Code that also runs on Windows, or shares text files with other systems |
| `structure/no-import-cycles` | Code whose files should depend on each other in one direction only. It [reads the whole project](#import-cycles) each time |
| `structure/no-discarded-argument` | Code without many functions whose arguments a base class or a framework decides |
| `structure/no-empty-function` | Code that an agent has just written, where a docstring without a body is a stub. In finished code, many are examples and data for tests |
| `structure/no-copied-function` | Code that agents add to. Leave out database migrations and tests, which repeat themselves on purpose |
| `structure/no-copied-fields` | Code that has one class for each thing, not one for each layer |
| `structure/no-unused-private-function` | Code that agents change. It [reads the whole project](#private-functions-that-nothing-uses) each time |
| `tests/no-existence-test` | Tests of code that seldom gives `None` to say that nothing was found |
| `typing/no-object` | Code that names the type of every value, not libraries whose functions take anything |

```toml
extend-select = ["guesses/no-get-chain"]
```

`max-instance-attributes` counts what methods set on `self`, and the fields of data classes, attrs classes and `NamedTuple`. It
does not count the fields of pydantic models.

`no-copied-function` and `no-copied-fields` compare all files of the project. So they read all of it, also when you check one file:

- **A function is a copy when only the names of variables, functions and classes, and texts differ.** Attributes, methods, the names of
  arguments in a call, numbers and operators have to be the same, and so do the places where a name comes back. Bodies of less than about four
  lines don't count, nor do docstrings and comments. A function that is short without its texts, such as a table of them, is a copy only
  when the texts are the same too.
- **Fields are the same when their names and types are written the same,** in any order. For a `NamedTuple` the order has to be the same too. There have to be at
  least three. A `TypedDict` with `total=False` differs from one without. Only
  classes of one kind are compared: data classes and attrs classes with each other, and so `NamedTuple`, `TypedDict` and pydantic models that inherit
  from `BaseModel` directly. So a pydantic model for an API can have the fields of the data class behind it.
- **Two of one name in one file are not copies of each other,** as in the two branches of `if sys.platform == "win32"`.

```toml
extend-select = ["structure/no-copied-function"]

[rules."structure/no-copied-function"]
allow-in = ["migrations", "tests"]
```

`typing/no-object` leaves out sentinels such as `object()`, base classes, and the `other` of `__eq__` and `__ne__`, which has to be `object`. Ruff and
Pyrefly have nothing like it. To ban `Any` and `object` together, use both rules, or Pyrefly's `explicit-any` for `Any`:

```toml
extend-select = ["typing/no-any", "typing/no-object"]
```

`guesses/no-default-encoding` reports what Python itself warns about under `python -X warn_default_encoding`, without running the code: `open`, the
methods of `Path`, `subprocess` with `text=True`, `gzip`, `tempfile`, log files and a few more. A path without a known type is reported as
possible, and so is a mode that is not written in the call. Two things to know:

- **Ruff's `PLW1514` finds part of it** and can fix that, but only with `preview = true`. It misses paths that are attributes, come out of a
  loop or are made with `/`, and `subprocess`, `gzip` and `logging`. On eight packages it found 72 of the 112 findings.
- **Python 3.15 uses UTF-8 everywhere,** unless it is started with `PYTHONUTF8=0`. So the rule does not run when the oldest Python that
  the project supports is 3.15 or newer, by `target-version` or `requires-python`, and guardlint says so.

#### Import cycles

`structure/no-import-cycles` reports every import that leads back to its own file, and names the shortest way there:

```text
shop/cart.py:1:1: structure/no-import-cycles: this import is part of a cycle: shop/cart.py -> shop/order.py -> shop/cart.py
```

- **Each import of a cycle is a finding,** in every file that has a part in it. Often one import causes many of them, such as
  `from . import __version__` in a module that the package's `__init__.py` imports. When that one is gone, so are the others.
- **Only imports that run when the file is imported count.** Those in a function, under `if TYPE_CHECKING:` or
  `if __name__ == "__main__":`, in a stub, or with `lazy` do not. Pylint's `cyclic-import` also counts imports in functions.
- **`from shop import cart` leads to `shop/cart.py`** if there is such a file, and not to `shop/__init__.py`. So the modules of a package
  can import each other like that, also when its `__init__.py` imports them all.
- **A file that imports itself** is left to Ruff's `PLW0406`.
- **It always reads the whole project,** also when it checks one file. So with this rule on, pre-commit and `guardlint hook` take about as long as
  `guardlint check` without paths, for every commit and every edit. Try that command first. On a project with 583 files, checking one took 3 seconds
  instead of 0.3. If that is too long, leave the rule out of the settings, and run it only in CI:

```sh
guardlint check --select structure/no-import-cycles
```

#### Private functions that nothing uses

`structure/no-unused-private-function` reports a function of a module whose name starts with `_` when nothing uses it, such as a helper that stayed
after its work moved. Ruff and Pyrefly don't report these. Nearly all findings are right. It is off by default for two other reasons:

- **It always reads the whole project,** also when it checks one file, so what is said above about time goes for it too.
- **While an agent works, it reports a helper that is written before the code that calls it.** So the end of a task is a better time than each edit:

```sh
guardlint check --select structure/no-unused-private-function
```

- **Any mention in a checked Python file counts as a use,** also in a string, a docstring or `__all__`. A start such as `f"_run_{name}"`
  counts for every name that begins with `_run_`. A comment does not count, and neither does what the function says about itself. In another file, only an import, an
  attribute or a string counts, since a bare name there is something else.
- **Let `include` cover the tests.** Otherwise a function that only they use is reported. So is one in a notebook that only a cell in another
  language or with a magic such as `%%px` uses, because those cells are not read.
- **When a file can't be read, this rule reports nothing,** because the use may be in there. The error in that file is reported, or a warning names it.
- **Functions with a decorator are left out,** and so are names that start with two underscores or end with one, such as `_`, `__helper` and `_repr_`, and those with `jupyter` in them, which Jupyter looks for. For another
  tool that finds functions by name, use `allow-in` or an exception.

**Two repeat Ruff or a type checker**, which guardlint runs beside. They stay available for
projects that use neither:

| Off by default | Use instead |
| --- | --- |
| `typing/no-any` | Pyrefly's `explicit-any` |
| `exceptions/no-swallowed-errors` | Ruff's `S110` and `S112`, and `TID251` for `contextlib.suppress` |

Two more such rules were removed from guardlint, and settings that still name them are an error:

| Removed | Use instead |
| --- | --- |
| `attributes/no-defined-outside-init` | Pyrefly's `implicitly-defined-attribute` |
| `typing/no-cast` | Ruff's `TID251` |

Pyrefly is stricter than the removed rule: it also reports attributes that are created in `setUp`, `setup_method` or a method that
`__init__` calls.

All these checks are off in Pyrefly and Ruff too, until you ask for them:

```toml
[tool.pyrefly.errors]
explicit-any = true
implicitly-defined-attribute = true

[tool.ruff.lint]
extend-select = ["TID251", "S110", "S112"]

[tool.ruff.lint.flake8-bandit]
check-typed-exception = true    # otherwise only a broad `except`, such as `except Exception`

[tool.ruff.lint.flake8-tidy-imports.banned-api]
"typing.cast".msg = "Narrow the type with isinstance or an assert."
"typing_extensions.cast".msg = "Narrow the type with isinstance or an assert."
"contextlib.suppress".msg = "Handle the error, or let it propagate."
```

On six packages, Ruff then found 311 of the 319 swallowed errors that guardlint did, and the ban on `suppress` is
for 7 of the other 8. The last was a handler with only `...` in it.

**The plugin `modern` bans what a newer Python has a better way to write**, for projects that want the
newer way everywhere:

| Off by default | It bans | Use instead | Python |
| --- | --- | --- | --- |
| `modern/no-old-generics` | `TypeVar`, `ParamSpec`, `TypeVarTuple` and `AnyStr` | `class Box[T]` and `def first[T](...)` | 3.12 |
| `modern/no-backports` | Packages such as `pytz`, `tomli`, `importlib_metadata` and `exceptiongroup` | The standard library | each its own |
| `modern/no-import-fallback` | `except ImportError` around what every supported Python has, such as `tomllib` | The import alone | 3.10, and what the import needs |
| `modern/no-manual-event-loop` | `get_event_loop`, `new_event_loop` and `run_until_complete` | `asyncio.run` or `asyncio.Runner` | 3.11 |
| `modern/no-gather` | `asyncio.gather` and `ensure_future` | `asyncio.TaskGroup` | 3.11 |
| `modern/no-default-executor` | `loop.run_in_executor(None, ...)` | `asyncio.to_thread` | 3.9 |
| `modern/no-manual-deprecation` | A function that always warns with `DeprecationWarning` | `@warnings.deprecated` | 3.13 |
| `modern/no-typeguard` | `TypeGuard` | `TypeIs` | 3.13 |
| `modern/no-future-annotations` | `from __future__ import annotations` | Nothing | 3.14 |
| `modern/no-type-checking-imports` | Imports under `if TYPE_CHECKING:` | `lazy from shapes import Circle` | 3.15 |
| `modern/no-object-sentinel` | `MISSING = object()` | `MISSING = sentinel("MISSING")` | 3.15 |
| `modern/no-manual-file-digest` | A loop that reads and hashes a file | `hashlib.file_digest` | 3.11 |
| `modern/no-manual-cached-property` | A property that keeps its value in an attribute | `functools.cached_property` | 3.8 |
| `modern/no-dict-unpack-merge` | `{**a, **b}` | `a \| b` | 3.9 |
| `modern/no-os-walk` | `os.walk` | `Path.walk` | 3.12 |
| `modern/no-os-chdir` | `os.chdir` | `contextlib.chdir` | 3.11 |

```toml
extend-select = ["modern"]     # or some of them, such as "modern/no-backports"
target-version = "py312"       # not needed when pyproject.toml has requires-python
```

These rules only run when the oldest Python that the project supports has the newer way. That is
`target-version`, or else the lower bound of `requires-python` in the `pyproject.toml` beside the
settings. guardlint says which rules it leaves out because of that. When neither is there, they all run. When
`requires-python` has no lower bound that can be read, they run with a warning.

Some of these need more than a glance:

- **`no-backports`** and **`no-import-fallback`** go by each import. In a project for Python 3.10,
  `pytz` is reported and `tomli` is not. A fallback is reported only when the import can't fail:
  not for modules that some systems lack, such as `readline` and `ssl`, or that a later Python dropped.
- **`no-manual-cached-property`** leaves out an attribute that anything else in the class uses, a
  property with a setter or a lock, and classes with `__slots__`. It does not see code outside the class.
- **`no-manual-deprecation`** leaves out a message that is not the same for every call. It also leaves out tests and
  helpers with `warn` in their name, when all they do is warn.
- **`no-gather`** leaves out `return_exceptions=True`, which `TaskGroup` can't do.
- **`no-dict-unpack-merge`** leaves out what is known not to have `|`, such as a `Mapping`, and where `|`
  does something else, as for a `Counter`. It also leaves out a `TypedDict`, where `|` can give another type.
- **`no-manual-event-loop`, `no-default-executor`, `no-manual-file-digest`** and **`no-dict-unpack-merge`**
  report an object with no known type as possible.
- **`no-future-annotations`** and **`no-type-checking-imports`** ban what Ruff's `FA` and `TC` rules ask for
  on older versions. Give Ruff the same `target-version`, so that the two agree.
- **`no-future-annotations`** says so when the file also has imports under `if TYPE_CHECKING:`. Without the
  `__future__` import, `inspect.signature` fails on those names unless it gets
  `annotation_format=annotationlib.Format.FORWARDREF`.

`no-old-generics` reports where a type variable is made, and each use of `AnyStr`. A type variable with a
`default` is reported from Python 3.13 on, because a type parameter can't have one before. Ruff reports other
parts of the old style, and can fix them. Use both:

```toml
[tool.ruff.lint]
extend-select = [
    "UP006",  # typing.List[int] instead of list[int]
    "UP040",  # TypeAlias instead of type X = ...
    "UP046",  # class Box(Generic[T])
    "UP047",  # functions, but not methods
]
```

Ruff leaves out methods and classes such as `class Names(Box[T])`, and keeps the `TypeVar` after
a fix. [Decision 47](decisions.md) has the numbers.

**The plugin `changes` looks at what a change takes away.** It works only in
[`check --since`](#checking-only-what-a-change-adds), because the code as it is now doesn't show what is missing:

| Off by default | It reports |
| --- | --- |
| `changes/no-weaker-test` | A test that ran before, and that the change always skips or marks `xfail` |

```toml
extend-select = ["changes"]
```

- **A plain `guardlint check` can't run it,** and a note says so if you selected it by name or as `changes`, not through `all`. If no other
  rule is selected, that is an error. `guardlint hook` doesn't run it either, without a note.
- **It compares tests by name,** with the class around them, in the same file or one that git sees as renamed. It says nothing about a
  test that is new, is gone or has another name.
- **The test has to be skipped always now,** by a mark or decorator on it, its class or the file (`skip`, `xfail`, `expectedFailure`), or by `pytest.skip()`,
  `pytest.xfail()` or `self.skipTest()` as the first thing that it does. `skipif` and `xfail` with a condition don't count, nor does `xfail` with
  both `raises` and `strict=True`.
- **It says nothing unless the old version is plainly a test that ran.** Any of these is enough to stay silent:
  - The old file has a name with `skip`, `xfail` or `expectedFailure` in it, or `pytestmark`, `__test__`, `usefixtures` or `getfixturevalue`. The bodies and
    decorators of the other tests don't count, nor do comments and texts.
  - The test or its class had a decorator other than `mock.patch` and the marks `parametrize`, `filterwarnings`, `asyncio`, `anyio`,
    `django_db` and `timeout`. So a mark of your own, such as `pytest.mark.network`, keeps it silent.
  - The class had a base class other than `unittest.TestCase`.
  - The test had no `assert` or `self.assert...()` outside an `if` or `match`, had a `return`, was itself in an `if` or a `try`, or is named elsewhere in the file, as
    in `test_f = broken(test_f)`.
- **It can't see a fixture or helper in another file that skips the test,** such as a fixture in `conftest.py`, unless its name says so.
- **Exceptions** go on the line of the `def`. Once the change is merged, nothing is left to report, so they are never reported as unused.
  Delete them then: while one stays, it also covers the next change of that kind to the test.

#### Promises in docstrings

`exceptions/no-broken-promise` reports a handler that catches an error which the function's docstring says it raises, unless the handler
raises, or the function does at its end. Logging the error is not enough:

```python
def read_quantity(text: str) -> int:
    """Read a quantity.

    Raises:
        ValueError: If the text is not a whole number.
    """
    try:
        return int(text)
    except ValueError:  # reported: the caller is promised this error, and gets 0
        logger.exception("Bad quantity")
        return 0
```

It reads `Raises` sections in the style of Google and NumPy, Sphinx's `:raises ValueError:`, and sentences such as "Must raise ValueError" and "KeyError
must propagate". It compares errors by type, so `except LookupError` breaks a promise of `KeyError`. A promise of any `Exception` doesn't count.
`with suppress(ValueError):` counts as a handler with nothing in it.

A retry loop is fine when the function ends in a `raise`, or the loop has one in its `else`. The rule still reports code that collects errors and raises
them after the loop, sets a flag that a later `if` checks, or tries a second way after the first. If that is what the code does, say so in
[an exception](#exceptions). The [known gaps](evaluation.md#known-gaps) list the known ones, and those that it misses.

**Check only changes with it.** In finished code, nearly all of its findings are fine, because the `try` is about something else. In a study where agents
had to get rid of a warning, [all of them were right](evaluation.md#what-agents-do-with-a-handler-that-swallows-an-error). So leave it out of the settings, and
add a second step beside your usual check:

```sh
guardlint check --since origin/main --select exceptions/no-broken-promise
```

To have `guardlint hook` tell the agent too, put the rule in `extend-select` and [record](#starting-on-code-that-already-has-violations) what it finds today.
Deleting the promise from the docstring ends the finding as well, so look at that in a review.

### Settings for one rule

These work for any rule, whichever plugin it comes from:

```toml
[rules."attributes/no-dynamic-access"]
only-in = ["src"]                                       # the rule applies only here; default: everywhere
allow-in = ["src/plugins", "tests/**/test_loader.py"]   # the rule does not apply here
message = "Use the attribute, or add a Protocol."       # replaces the rule's help
inline-exceptions = false                               # see "Rules that take no exceptions"; default: true
```

In `exclude`, `only-in` and `allow-in`, `*` stays within one folder: `pkg/*.py` does not match
`pkg/deep/b.py`, but `pkg/**/*.py` does. `**/test_*.py` matches in every folder. Naming a folder covers all that is in it.
`{a,b}` matches `a` or `b`, and `[ab]` one of the letters. Both also match a name that is written that way, so
`{{cookiecutter.slug}}` covers the folder with that name. If a name is refused as a bad pattern, as `[my-app]` is, write
each bracket between brackets: `[[]my-app[]]`.

A misspelt setting, rule or name is an error, never a rule that silently does nothing.

### Allowing what is normal in your project

Some built-in rules match things that are fine in one project and not in another. They report all
of them until you say which are fine:

```toml
[rules."exceptions/no-silent-fallback"]
allow = ["KeyError", "json.JSONDecodeError"]   # errors that may have a fallback

[rules."comments/no-compat"]                   # also no-change-notes and no-unfinished
allow = ["legacy Windows"]                     # wording that is fine in a comment

[rules."structure/max-file-lines"]
max = 800                                      # default: 1000
count = "code"                                 # default: "all", as in Pylint
```

- **Errors** are compared by spelling, so write them as the code does: `KeyError` does not
  allow `errors.KeyError`. An `except` with several errors needs all of them allowed.
  guardlint can't know every error, so a misspelt name is not refused. It just allows nothing.
- **Wording** is matched as whole words, in any case, and across the lines of a docstring but
  not of separate `#` comments. Only a match inside the phrase is left out: here "legacy"
  anywhere else is still reported. A phrase that holds nothing the rule reports is an error.
  If Ruff's `FIX` rules are on, `allow = ["TODO", "FIXME", "XXX", "HACK"]` for `comments/no-unfinished` leaves most of those
  to Ruff. It doesn't report them in docstrings or in the middle of a comment.
- **`count = "code"`** leaves out blank lines, comments, and docstrings or other plain strings that
  stand alone. Every line of a string that is used counts, blank or not, and so do
  brackets around a string that stands alone.

## Your own rules

[Adding a lint](adding-lints.md) goes through this step by step.

Each has an `id`, a `message` that says what to do instead and can't be empty, and `bad` and `good` snippets.
`guardlint test` fails if a bad snippet is not flagged or a good one is. The full name of a
rule is `local/` and its id.

### Bans: a function, class, method or module

```toml
[[ban]]
id = "no-direct-http"
names = ["requests.get", "requests.Session.get"]
unknown = "ignore"        # `get` is a common name; see below
message = "Call `fetch`, which sets timeouts and retries."
use = "our_app.http.fetch"  # optional: the advice shows how to import and call it
bad = ["import requests as rq\nrq.get('https://example.com')"]
good = ["{}.get('key')"]
```

A ban follows what a name refers to, so aliases, re-exports and subclasses are caught, and
other things with the same name are not. `io.open` is the same function as `builtins.open`, so a ban on `builtins.open` covers
both. One on `builtins.OSError` also covers `socket.error`, its other name. Assigning to a banned name, as in `os.environ = {}`,
and deleting it are uses too. After `from os import getenv`, a `def getenv` of your own is not `os.getenv`,
from where it surely replaces the import. Some details:

- **`use` names the replacement.** The advice then ends with a line that guardlint reads from your code each time:

  ```text
  The replacement: `from our_app.http import fetch`, then `fetch(url: str, *, timeout: float = 10)`
  ```

  A name that does not exist there is an error, so the line can't go out of date. If its package is not installed, that is a warning, and
  the advice gives only the name. For a class, the line has what is needed to make an object, and for a module only the import. A method
  called on its class shows `self`, so it needs an object. A long list of parameters is cut down to their names, and a very long one to the first of them. When there are several ways to call
  it, only the first is shown, and a decorator without types can hide the parameters.
- **`removed = true` is for names that a library no longer has.** Agents write those from memory, and without this setting, a
  name that does not exist is an error:

  ```toml
  [[ban]]
  id = "no-old-numpy"
  names = ["numpy.product", "numpy.in1d"]
  removed = true
  message = "Call `np.prod` and `np.isin`. NumPy 2 no longer has the old names."
  bad = ["import numpy as np\nnp.product([1, 2])"]
  ```

  A type checker finds most of these too. What a ban adds is the message.
  - It goes by what is imported, and finds a builtin such as `builtins.unicode` by its bare name. That is left out where the file gives the name another meaning, as
    with `unicode = str` at the top level, and in a file with a star import. It does not go by types. So for a method that is gone from a class that is still there, such as
    `pandas.DataFrame.append`, it finds only code that names the class, not `frame.append(row)`. A warning says so.
  - guardlint can't check the spelling, so add a `bad` example. `guardlint test` fails if the name in it is another one.
  - If the installed version still has one of the names, or has it again, the ban finds it like any other, with a warning.
- **Objects with no known type.** A call such as `thing.commit()` is reported as possible
  when nothing says what `thing` is, or when it inherits from a class that nothing is known
  about. So is `self.commit()`, also with `cls` and `super()`, in a class that has no `commit`: in a mixin, a class that
  inherits from it and from another one may bring the banned method. `unknown` decides what happens then:
  - `"likely"`, the default, leaves out what can hardly be the target. A ban on `json.dumps`, a
    function in a module, does not report `thing.dumps()`. A module that `import plots` brings in is not a
    `socket.socket`, so a ban on `socket.socket.close` does not report `plots.close()`. And `await thing.execute()` is not
    `sqlite3.Connection.execute`, because what that returns can't be awaited.
  - `"ignore"` leaves out all of them. Use it for a method with a common name, such as `get`, `close`
    or `execute`, in code with few type hints. Only uses that are certain are left.
  - `"report"` leaves out nothing.

  `check` prints the first 20 of these for each rule, and how many more there are.
- **Objects typed as a Protocol.** With `def save(db: Store)`, where `Store` is a Protocol, `db.commit()` is reported as
  possible when the class with the banned method fits all of `Store`. `unknown` counts for these too.
- **Names that a package imports only when needed**, with a `__getattr__` in the module. guardlint warns, and matches
  by import name only. To find every use, ban both names, such as `shop.Box` and `shop.box.Box`, where it is defined.
- **Packages that are not installed.** guardlint warns, and matches by import name only. It follows
  imports through the project's own modules, but not through other installed packages.
  Methods can't be matched that way. If the package is part of the project, as in a monorepo, add
  the folder that holds it to `src`, such as `"packages/billing/src"`. Setting `src` replaces the
  default, so list the root as `"."` if imports start there too.
- **Operators.** A ban on `builtins.str.__mod__` finds `text % value` and `text %= value`. The same goes for
  other operators, comparisons, `in`, brackets such as `x["a"]`, and `with`. Only the method of the left side counts, or of
  the right side for `in`: not `__radd__` and the like. In code with few type hints, use
  `unknown = "ignore"`, because `a % b` may be about numbers. Other methods that Python calls by itself,
  such as `__len__` for `len(x)`, are only found where they are named, and guardlint warns about the usual
  ones. `x != y` counts as `__ne__`, also where a class only has `__eq__`. Ban both if the class or a parent defines
  `__ne__`. If not, its `__ne__` is that of `object`, and a ban on it reports `!=` on almost every class. The same goes for
  `__eq__`, unless `@dataclass` writes it: then a ban is about that class and those that inherit it.
- **Modules.** The import is reported. A use is reported only when no import names the module,
  as in `import os` and then `os.path.join(...)`. For a package that is not
  installed, its uses are reported too, but `from package import module` alone is not.
- **Files beside a script.** `import helpers` in a script leads to the `helpers.py` beside it, but not when the folder
  has an `__init__.py`. Then add the folder to `src`, and list the default folders there too.
- **Names in `typing` that have a newer home.** `typing.Callable` and `collections.abc.Callable` are two names,
  and a ban on one leaves the other alone. The same goes for the rest of `collections.abc`, for
  `Pattern` and `Match` in `re`, and for `AbstractContextManager` and `AbstractAsyncContextManager` in
  `contextlib`. List both to ban both. Their methods are the same, so a ban on `typing.Mapping.get`
  covers both.
- **Values that may be of several types.** With `db: sqlite3.Connection | Cloud`, a ban on `sqlite3.Connection.commit` reports
  `db.commit()`. For a type variable with several types, such as `AnyStr`, `TypeVar("Db", sqlite3.Connection, Cloud)` or
  `[T: sqlite3.Connection | None]`, guardlint can't always tell which of them a check leaves, such as `if db.kind == "cloud"`. If only
  some of the types have the banned method, the use is reported as possible, and `unknown` decides as above. The same goes for a class
  that it stands for, such as `kind: type[T]` or `type(db)`. After a check such as `isinstance(db, Cloud)`, only the types that are left
  count.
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
twice must hold the same text both times, except `$_` and `$$$_`. Spaces, line breaks and brackets count in that
text: `[$X for $X in $Y]` finds `[(k, v) for (k, v) in pairs]`, but not `[(k, v) for k, v in pairs]`. `match` can be a list.
Patterns compare spelling: use a ban when an alias matters.

A pattern says what must be there. More decorators, bases, handlers of a `try`, an
`as` name of an `except` or a `with`, and an `else` or `finally` of a `try` are fine. Anything else has to be there or not as in the pattern, and an `else` or `finally` in the pattern has to be in the code:
`if $X: $$$_` does not match an `if` with an `else`. An `elif` counts as an `if`, together with the branches after it.
That is only so when the whole pattern is an `if`: one with an `if` inside an `else` does not match an `elif`.
A pattern can't ask for a `with` or an `except` that has no `as` name.
The `as` name of an import or a `case` has to be in the pattern: `import numpy` does not match `import numpy as np`.

- **Arguments.** Named arguments and `**x` match in any order, and `$$$X` takes the rest. So
  `subprocess.run($$$_, shell=True)` finds `shell=True` wherever it is. The same goes for the
  named parts of a class in a `case`.
- **One argument.** In a call and among the bases of a class, `$X` takes any one argument, however it is given:
  `f($X)` matches `f(1)`, `f(k=1)`, `f(*a)` and `f(**a)`. In a `case`, it takes no named part: `C($X)` does not match
  `C(x=1)`.
- **Dictionaries.** Entries match in order, and `**$$$X` takes any number of them. So `{**$$$_, "debug": $X, **$$$_}` finds
  the key `"debug"` wherever it is.
- **Functions and classes.** What the pattern leaves out can be anything: decorators, bases, a
  return type, `async`. That includes more decorators or bases than the pattern names. Parameters
  are different: `def $F():` has none, and `def $F($$$_):` has any. After a parameter with a default,
  write `**` before the blank: `def $F($$$_, $X=[], **$$$_): $$$_` finds every `[]` as a default.
  A `*` or `/` in the pattern makes it count how a parameter can be given: `def $F($$$_, *, $X=True, **$$$_): $$$_` is about flags
  that can only be given by name. Before the `*` are those that can be given by position.
  `$$$_` after a `*` takes only those given by name, and before a `/` only those given by position. Elsewhere it takes any.
  It may also stand for none, so to ask for a parameter that can only be given by name, write one: `def $F($$$_, *, $X, $$$_): $$$_`.
- **Blanks** stand for something whole, not for part of a name, of the path in an import, or of the text in a string.
  Their own names have only capital letters, digits and `_`. So `$NAME_view()`, `import $X.testing` and `$Func()` are errors.

### Text: a regular expression

```toml
[[text]]
id = "no-banner-comments"
regex = "^#\\s*[-=]{5,}"
in = "comments"           # or "strings", or "file", the default
message = "Remove the banner. Split the module if it needs sections."
```

- **`^` and `$`** are the ends of each line. Inside the expression, write `\r?\n` for the end of a line, or it finds nothing
  in files with Windows line ends. `^\s*` also takes empty lines, and the finding is where the text after them starts.
- **`in = "strings"`** searches a string as it is written, with its quotes and prefix. So `^SELECT` does not find `"SELECT 1"`,
  but `^([A-Za-z]*["']+)?SELECT` does. An f-string is searched in the parts between its brackets, which have no quotes, and
  strings joined by standing side by side are searched one by one. For text around a value, as in `f"SELECT {x} FROM y"`, search the file.

### Layers: which part may import which

Name the parts of your project, and which others each of them may import. This keeps the model, view model and view of an MVVM
project apart:

```toml
[[layer]]
id = "model"
paths = ["src/app/model"]
may-import = []

[[layer]]
id = "viewmodel"
paths = ["src/app/viewmodel"]
may-import = ["model"]

[[layer]]
id = "view"
paths = ["src/app/view"]
may-import = ["viewmodel"]
```

An import of a layer that is not in `may-import` is then reported, however it is written: `from ..model import page` in the view, or
`import app.model`. So is one under `if TYPE_CHECKING:`. Each layer is a rule, here `local/view`, with exceptions, `allow-in` and `message`
like any other. A layer that may import all the others has no rule. `guardlint test` makes the examples itself: an import of each other layer.

- **`paths`** takes files and folders, not patterns. One that does not exist is an error, also when only some files are checked, so
  renaming a folder can't switch the rule off. Layers can't overlap.
- **Imports are found by name,** counted from each folder where they start: `app.view` and `src.app.view` if those are `src` and the root, which is
  the default. Relative ones go by the folders.
- **Where imports start has to be certain.** Below a folder called `src`, they start in that folder. Elsewhere, guardlint goes by the packages: they start in the
  nearest folder around the layer that has no `__init__.py`. If you have not set `src` and that is neither `src` nor the root, as in `libs/core/src`, or in `app/model` when
  `app` has no `__init__.py`, it is an error that says what to set. Once `src` is set, guardlint takes only that, and warns if a folder where imports
  of a layer seem to start is not in it.
- **If the project is itself the package,** with an `__init__.py` in the root, `src = [".."]` has its imports start in the folder around it, as in `import shop.model`.
- **A layer can't have the name of a module in the standard library,** such as `http` for `src/http`, because `import http.client` means the other one. That is an
  error. `app.http` is no problem. If a layer has the name of an installed package, such as `docker`, imports of that package are reported: rename
  the folder, or set `src` so that the layer has only a longer name.
- **Code in no layer**, such as the file that starts the program, may import everything and be imported everywhere. Something that
  every layer may use, such as shared enums, can stay out of them too. What it imports is not looked at, so a layer can still reach another through it.
- **Only imports count.** Objects that arrive in another way are not seen, such as `self.vm.image` where the view model keeps an object of the model.
  Nor is `from app.viewmodel.book import Page`, where `Page` comes from the model.

To keep a package in one layer, such as the GUI toolkit in the view, a ban is enough:

```toml
[[ban]]
id = "toolkit-only-in-view"
names = ["PySide6", "pyqtgraph"]
message = "Only the view may use the GUI toolkit."
bad = ["from PySide6.QtWidgets import QWidget"]

[rules."local/toolkit-only-in-view"]
allow-in = ["src/app/view"]
```

For anything these can't express, [write a rule in Python](python-plugins.md).

### Rules that find nothing

Rules pile up. `guardlint rules --without-findings` checks the project, and lists the rules of its own that match nothing in it: bans, patterns, text
rules, layers and rules in Python. What an exception covers counts as a match, and so do code in `allow-in` and a violation in
[the record](#starting-on-code-that-already-has-violations), also one that is gone. Built-in rules and those that don't run are left out. The exit code is 0
however many it lists.

A rule on that list is not useless: it may be the reason that nothing is there, and for a layer, finding nothing is the aim. Take one out when what it
is about is gone, such as a package that the project no longer uses.

## Exceptions

guardlint's rules are simple on purpose and report everything they match. Someone, often an
agent, then decides about each finding: fix it, or record why the rule does not apply.

```python
value = getattr(module, name)  # guardlint: ignore[attributes/no-dynamic-access] name comes from config
```

At the end of a line that starts with a closing bracket, a comment covers everything from the line where
that bracket opened. So it still works after a formatter has split the line. The same goes for
a value that a formatter put between brackets, with the comment on its line. A line that ends by opening a
bracket, or that holds several arguments, can lose its exception that way: the formatter leaves the comment on another line
than the code. Put the exception above the whole statement there.

A comment on its own line covers the statement below it, however many lines that takes. For a
function, a class or a block such as `if`, that is the decorators and the header, not the body.
Between the lines of a statement, it covers the next line. Exceptions go by line, so other code on
a covered line is covered too. An exception with no rule or no reason is an error, and so is one
that no longer matches anything, while its rule runs. Only those for
[`changes`](#rules-that-are-off-by-default) may stay. A reason has at least four letters, also after another tool's
comment such as `# noqa: E501`. `guardlint exceptions`
lists them all with their reasons, for review.

Some findings have no code on their line:

- **A comment.** Put the exception right above it, or at the end of it. An exception above
  several comments covers only the first, and one at the end of a
  comment in which its rule finds something covers only that comment.
- **Text inside a long string or docstring.** Put it above the string, or after its last line.
- **A line that ends with a backslash.** Put it above the first of the joined lines. For the lines
  after the first, the end of the last one works too.
- **A whole file.** Put it anywhere before the first code.

### When a comment already gives the reason

An exception names its rule, `guardlint exceptions` lists it, and it is reported once it is no longer needed.
Another comment does none of this for guardlint's rules, so it does not replace one. The reason still has to be
written only once:

- **Only `typing/no-unexplained-ignore` reports the line.** No exception is needed. Move the reason from the line above
  to the end of the `type: ignore` or `noqa`:

  ```python
  Handle = Any  # type: ignore[explicit-any]  # the compiled module has no types
  ```

- **Another rule reports it.** Move the reason into one exception that names both rules, above the line or at the end
  of it, and leave only the code after the `noqa` or `type: ignore`:

  ```python
  try:
      return plugins.find(name)
  # guardlint: ignore[exceptions/no-silent-fallback, typing/no-unexplained-ignore] plugins raise anything
  except Exception:  # noqa: BLE001
      return "grey"
  ```

### Comments that switch off nothing

`typing/no-unexplained-ignore` reports a `noqa` or `type: ignore` without a reason, needed or not. A reason on one that does
nothing makes it look needed, so delete those first. guardlint does not work out which they are, but the checkers do:

| Comment | What finds the unneeded ones |
| --- | --- |
| `noqa` | Ruff's `RUF100`. Add it to the project's rules, or use `--extend-select RUF100`: after `--select RUF100`, Ruff runs no other rule, and calls needed ones unused too |
| `type: ignore` | mypy's `warn_unused_ignores`, or Pyright's `reportUnnecessaryTypeIgnoreComment` |
| `pyright: ignore` | Pyright's `reportUnnecessaryTypeIgnoreComment` |

If the project also runs Flake8, `RUF100` can call a `noqa` unused that Flake8 needs. List those codes in Ruff's `lint.external`.
If the project runs both mypy and Pyright, each can call a `type: ignore` unused that the other needs. Delete only what both call
unused.

When many lines ignore the same code, one setting for the folder, such as Ruff's `per-file-ignores`, is better than a reason on each.

### Rules that take no exceptions

An agent can fix a finding or write an exception, and guardlint can't tell a reason from an excuse. For a rule
that must not be waved through, switch comments off:

```toml
[rules."local/no-direct-commit"]
inline-exceptions = false
allow-in = ["src/storage.py"]
```

A comment for that rule then changes nothing, and is a finding too. What is allowed is in the settings, by
file or folder. To let only a person change that, have them approve changes to the settings and to
`guardlint-baseline.json`, for example with GitHub's
[`CODEOWNERS`](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners).
Otherwise an agent can edit those too.

### Reviewing new exceptions

`guardlint exceptions --since origin/main` lists only the exceptions that are new since the current branch left
`origin/main`. In GitHub Actions, this shows each one as a notice on its line in the pull request:

```yaml
- uses: actions/checkout@v7
  with:
    fetch-depth: 0  # without this, the older commit is missing, and guardlint stops with exit code 2
- run: guardlint exceptions --since "origin/$GITHUB_BASE_REF" --format github
```

The exit code is 0 however many there are, since an exception is allowed. Put this before the step that runs `guardlint check`,
or it is skipped when that one fails. GitHub shows only the first few notices of a step in the pull request, and the log has them all.
`--format json` gives a list with the `path`, `line`, `rules` and `reason` of each.

Exceptions are compared like [the findings of `check --since`](#checking-only-what-a-change-adds): by rule, file, function
and the code that they silence. So:

- An exception that only moved within its function is not new, and neither is one with only another reason.
- When the code it silences is edited, or moves to another function or file, it is listed again. A renamed file is
  recognised if git sees the rename.
- An exception that silenced nothing and now silences a finding is listed, also when its comment is the same. One for a
  rule that does not run is compared by the code it is about.
- An exception for a finding that was only possible, because a type was not known, is listed once the finding is certain.
- When exceptions silence more findings of a rule in one statement than before, all of those for that rule there are listed.
- An exception that takes the place of another one with the same rule, function and code is not listed.
- What the settings switch off is not compared, and not listed with `--since` or in JSON. Have a person review
  changes to the settings.

## Starting on code that already has violations

`guardlint baseline --allow-more` writes today's violations to `guardlint-baseline.json`.
Commit it. From then on `check` fails only on violations that are not in it, and says so when
recorded ones are gone. Run `guardlint baseline` as violations are fixed. Without
`--allow-more` it only takes violations out, and it refuses when there is no record, so
deleting the file does not help.

After adding a rule, name it, as in `guardlint baseline --allow-more local/no-print`. New
violations of the other rules are then still refused.

`guardlint baseline` also takes out the violations of rules that are off. To turn such a rule
on again, record its violations with `--allow-more` and the rule's name.

Each violation is recorded by its code and the function or class around it. Its code is the
lines of the whole statement, of the whole `except` block, or of the condition or other
expression that opens a block, without comments. A violation in a comment or a docstring is
recorded by its own line. When a Python rule gives only a line number, that means the code
on the line, not a comment after it.

A violation can move within its function, and a formatter can lay out its code in another way. When its code changes, or the function, class or file
is renamed, it counts as new: fix it, or give a reason on the line. Several violations in one
statement therefore have to be dealt with together.

**Format first, and record afterwards.** Some changes by a formatter do make a recorded violation count as new. For example, it may split
`if x: f()` or `a(); b()` into two lines, join `'a' 'b'` to `"ab"`, drop a `u` before a string or a `;` at the end, write
`0XFF` as `0xFF` or `1E5` as `1e5`, or move a comment that has a violation. If you start using a formatter later, first see that
`guardlint check` passes. Then format, change nothing else, and record again with `guardlint baseline --allow-more`.

To keep agents from getting around the record:

- In CI, run `guardlint check --exact-baseline`. It also fails when recorded violations are
  gone, so the record shrinks in the same pull request that fixed them. Violations in
  files that are excluded now count as gone. Those of rules that no longer run do not.
- `--allow-more` is for people, and anyone who can edit files can edit the record. On GitHub,
  name yourself in `CODEOWNERS` and require review from code owners. List
  `guardlint-baseline.json` and whatever decides what is checked: `guardlint.toml`,
  `pyproject.toml`, your Python rules, `.gitignore`, the CI workflows and `CODEOWNERS` itself.
  List `guardlint.toml` even if you have none, because adding one replaces the settings in
  `pyproject.toml`.

## Checking only what a change adds

`guardlint check --since origin/main` reports what is new since the current branch left
`origin/main`, and nothing has to be recorded first. Any commit works, as in `--since HEAD` for what is not
committed yet. What has not been committed or added to git counts as part of the change.

In GitHub Actions, [the action](#github-actions) finds the commit by itself. Without it, for a pull request:

```yaml
- uses: actions/checkout@v7
  with:
    fetch-depth: 0  # without this, the older commit is missing, and guardlint stops with exit code 2
- run: guardlint check --since "origin/$GITHUB_BASE_REF" --format github
```

guardlint reads the old version of each file that has findings, and compares the two as it compares with
[the record](#starting-on-code-that-already-has-violations): by rule, file, function and code. So:

- A finding on a line that did not change is reported when the change caused it, for example by giving
  a function in another file a new return type.
- Code that only moved within its function is not new. Code that was edited, or moved to
  another function or file, is. In a renamed file, findings are not new if git sees the rename. For that,
  use `git mv` or `git add`.
- Both versions are checked with today's settings, rules and environment. A rule that the change
  adds is therefore silent about old code, and so is a file that the change takes out of `exclude`.
- A file that can't be read is always reported. If only its old version can't be, all its findings are new.
  `structure/no-unused-private-function` still compares the old files that could be read. So a function that only the broken one used counts as unused
  before the change too, and is not new.
- A Python rule that fails on the old code gives a warning, and all it finds is reported as new.
- A finding that was only possible, because a type was not known, is new once it is certain.
- When a ban names something that the change moves or renames, as from `old.db.load` to `new.db.load`, uses
  of it under its old name are not recognised, so they are reported as new.
- When the folder that holds the settings is itself moved or renamed, every finding is new. When the
  settings of several folders become one file, findings in files that are renamed too can be new.
- When a submodule changes, a warning says that findings that depend on it may be judged wrongly.
- Findings in a git submodule, or in a file that git ignores, are always new.
- Settings in a file that git ignores are taken to be unchanged.
- [`changes/no-weaker-test`](#rules-that-are-off-by-default) works only here. It reports tests that the change skips.

Recorded violations are left out as well. A change that weakens the settings shows no findings, so have a
person review those.

## GitHub Actions

This workflow checks the whole project and shows the findings in the pull request:

```yaml
on:
  pull_request:
  push:
    branches: [main]
permissions:
  contents: read
jobs:
  guardlint:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      # Install the project's packages here, if your rules are about any.
      - uses: robbietuk/guardlint@v0.5.0  # the first version with the action; take the newest
```

It installs guardlint from PyPI, in the version that the tag names. At a branch or a commit id, that is the version in
`Cargo.toml` there: mostly the last release before it, without what was changed since. While
a release is being made, that version may not be on PyPI yet, and the action fails. It runs on Linux, macOS and Windows, and
needs Python with `venv` and `pip`, which GitHub's own runners have. All settings are optional:

| Setting | What it does |
| --- | --- |
| `since` | Reports only [what is new](#checking-only-what-a-change-adds) since this commit. `auto` takes the base of a pull request or merge queue, or what was there before a push. For a new branch or a forced push, that is where it left the default branch. For a pushed tag, or if nothing says where the default branch was, it checks everything. For other events, name a commit. If the checkout has only the last commit, the action fetches the rest. When it can't, as with `persist-credentials: false` in a private repository, give `actions/checkout` `fetch-depth: 0` |
| `environment` | The folder of [the environment with your packages](#bans-a-function-class-method-or-module). Not needed if that is `.venv`, active, or the Python that `actions/setup-python` set up. An environment that one step activates is not active in the next, so name it here. It is an error if `python` in guardlint's settings or a `.venv` next to them comes first. With `--config` in `args`, look at that yourself |
| `working-directory` | Where to run guardlint. `environment` and paths in `args` are relative to it |
| `args` | More arguments for `guardlint check`, such as `--exact-baseline`. Spaces separate them, also inside quotes |

If guardlint is among your project's own dependencies, run that one instead, so that there is one version to upgrade:
`uv run guardlint check --format github`.

## pre-commit

The [README](../README.md#add-it-to-pre-commit) has the steps. If you write the hook yourself, keep
`verbose: true` in it: pre-commit hides the output of a hook that passes, and with it the warnings.

The hook from [guardlint-pre-commit](https://github.com/robbietuk/guardlint-pre-commit) runs in an environment that
pre-commit makes for it. From there it finds your packages in the project's `.venv`. Without `.venv` or `python` in the settings, it
looks in pre-commit's environment first, and then in the conda or pixi environment that is active when you commit. Conda's `base` is
left out, because it is often active by chance.

So two people with different active environments can get different findings for the same code, and so can a commit from an
editor where none is active. If guardlint misses a package, its warning names the folders where it looked. To give everyone the
same findings, or if your environment is another kind, do one of these:

- **Name the packages that your rules are about**, so that pre-commit installs them for the hook:

  ```yaml
  - id: guardlint
    additional_dependencies: [requests==2.32.5]
  ```

- **Set `python`** in guardlint's settings, if the environment is in the same place on every computer.
- **Run the guardlint in your environment instead.** Install it there, and use this hook. Activate the
  environment before you commit, or it fails with "Executable `guardlint` not found":

  ```yaml
  repos:
  - repo: https://github.com/robbietuk/guardlint
    rev: v0.2.0
    hooks:
    - id: guardlint
  ```

  With uv, use this one after `uv add --dev guardlint`. It needs no activating, and `uv.lock` holds one version
  of guardlint for the hook, the command line and CI:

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

Rules written in Python run with the Python of the same environment, so this also decides which packages
they can import. In the hook from guardlint-pre-commit without `.venv` or `python`, that is pre-commit's environment, also when conda is active: name what
such rules import in `additional_dependencies`.

pre-commit checks only the changed files. Run `guardlint check` on the whole project in CI,
because a change in one file can change what a name means in another. pre-commit also doesn't recognise a script
without `.py` in its name that starts with `uv run --script`, so only the run on the whole project checks those.

## Telling an agent after each edit

`guardlint hook` runs as a [hook of Claude Code](https://code.claude.com/docs/en/hooks). It checks the
files that the agent has just changed, and shows the agent what it found. `guardlint check` can't do that,
because Claude Code passes on plain text only from standard error, and only with exit code 2. Set it up in the folder where you
start Claude Code:

```sh
guardlint setup claude          # add the hook to .claude/settings.json
guardlint setup claude --check  # see whether it runs
```

The first adds this, or only what an older form of the hook lacks, and says what that was. Nothing else in the file changes.
`--dry-run` prints the result instead, and `--remove` takes the hook out again, which can leave an empty list behind. You can also write it yourself:

```json
{
  "hooks": {
    "PostToolUse": [
      {
        "matcher": "Edit|Write|NotebookEdit|Bash|PowerShell",
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ],
    "PostToolUseFailure": [
      {
        "matcher": "Bash|PowerShell",
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ],
    "Stop": [
      {
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ],
    "SubagentStop": [
      {
        "hooks": [{ "type": "command", "command": "guardlint hook" }]
      }
    ]
  }
}
```

Install guardlint on the `PATH` for this, for example with `uv tool install guardlint`. In a project that has a `pyproject.toml` and guardlint
among its dependencies, `guardlint setup claude --uv` runs that one instead, in a form that also works on Windows. guardlint doesn't look whether uv finds one there,
so try `uv run guardlint hook --help` first. If the hook is there already, it stays as it is, so use
`--remove` first. By hand, you can write
`uv run --project \"$CLAUDE_PROJECT_DIR\" guardlint hook` instead, with `$env:CLAUDE_PROJECT_DIR` in PowerShell. Without `--project` or without a
`pyproject.toml`, uv goes by the folder where the agent is at that moment, so don't use it then.

A hook that never runs looks the same as code without findings. `guardlint setup claude --check` says where the hook is set up, whether its
program is on the `PATH` of your terminal (without what `uv run` or `uvx` adds to it), which settings it uses, and when it last ran in this checkout. The exit code is 1 when something is missing or wrong.
Only a missing [last check](#when-the-agent-wants-to-stop) at `Stop` or `SubagentStop` leaves it at 0, since the rest works without it. It shows as "not set up".
If the hook is `guardlint hook` and the `PATH` has another guardlint than the one that checks, `--check` starts that one with `--help`, to see whether it knows the hook.
It starts nothing else: not uv, which could install packages, and no program that the settings name by its path, since both can come with a project that you just cloned.
For those it says "not checked" and names the command that shows it. That alone doesn't change the exit code. A path that doesn't start at
the root is a problem, because the agent can move to another folder; `$CLAUDE_PROJECT_DIR` helps there.
It looks at `.claude/settings.json` and `.claude/settings.local.json` in the current folder, and at your own settings in `~/.claude`. Except on Windows,
it also looks at `.claude/settings.local.json` at the root of the repository, or of the main checkout if this is a linked worktree, as Claude Code
does since 2.1.211.

`setup` knows only plain forms of the hook: `guardlint hook` with its options, with or without a folder in front, and with `uvx`, `uv run` or
`uv run --project <folder>`. Of the variables, it knows `CLAUDE_PROJECT_DIR` and `HOME`. Any other command that names guardlint, such as `ruff format . ; guardlint hook`, is shown as "not
checked", since only the shell knows what it does. It doesn't count as set up, so `setup` adds the plain hook beside it, and `--remove`
leaves it as it is. The same goes for a hook with `"async": true`, because the agent doesn't hear what that one finds.

A hook with an `if` that lets only some calls through, such as `Bash(git *)`, doesn't count as set up. `--check` can't see
hooks from plugins, from your organisation or in scripts of your own, and the time is known only in a git repository. Running `guardlint hook` by hand counts too.

In a notebook, guardlint counts lines through all Python cells, as if they were one file: line 3 can be the first line of the second
cell. Text cells don't count, nor do cells in another language, such as those that start with `%%bash`.

Agents also change files with shell commands, such as `sed -i` or a short script. The matchers `Bash` and
`PowerShell` cover those, and `PostToolUseFailure` the commands that change a file and then fail, as when a test
does. A command doesn't say what it changed, so guardlint asks git:

- After each command, it checks the Python files that are new or differ from the last commit. It looks at each
  file again only after another change, so the agent hears about a file once after each change, and nothing after a
  command that changed no Python file. Findings that it left out of a long list are not listed later either. New settings alone don't make it look again.
- It looks in the project that the agent was started in, and in the repository that the agent is in now, such as a worktree. In a worktree
  session of Claude's desktop app, hooks run in the main checkout, so it also goes by the folder that Claude Code names as `cwd` in the hook's input.
- The first time, that includes what you changed yourself and have not committed.
- When several agents work in one checkout, including subagents, only the first one whose hook runs after a command changed a file hears about it. That
  may not be the one that made the change. To avoid that, start each agent in its own git worktree, for example with `claude --worktree`. A subagent in a
  worktree, an agent that moved into one, or a worktree session of the desktop app also hears what changed in the folder that `CLAUDE_PROJECT_DIR` names, so don't let anyone change files there with
  shell commands meanwhile. An agent always hears about its own edits with the edit tools, and the check in pre-commit or CI finds the rest.
- It can't see a change that the same command also commits, files that git ignores, notebooks, or what is in
  a submodule or another repository inside this one, unless the agent is in there. Outside a git repository, it checks only edits. The check in pre-commit or CI finds the rest.
- What it looked at is remembered in `guardlint-hook.json` in git's own folder, not among your files. The time of that file says when the hook last
  ran. You can delete it.
- What it told each agent in the last 24 hours is in `guardlint-hook-told.json` beside that file, as numbers and paths of files, without code. It is
  only there to keep the output short, so you can delete it too. Outside a git repository, nothing is remembered.

### When the agent wants to stop

At `Stop`, and at `SubagentStop` for a subagent, the hook looks again at the files with findings that it told this agent about. If some
are still there, the agent hears of them again and goes on, so that it can fix them, add an exception comment with the reason, or tell you
why they stay. A hook that was set up before this existed lacks these events; `guardlint setup claude` adds them. To do without, delete the two blocks.

- **It asks once.** When a hook has already kept the agent going in this turn, it says nothing. In later turns, it asks about the same
  finding only if the agent has heard of it again, after another change to the file.
- **It asks only about what it told this agent.** The rest may be your own work, or another agent's. So it says nothing about files that no hook looked at,
  such as those that a command in the background or a tool from an MCP server changed, or about findings that it left out of a long list. The check in pre-commit or CI finds those.
- That includes older findings in a file that the agent changed, since it was told about those too, unless the hook has `--since`.
- What is gone, [recorded](#starting-on-code-that-already-has-violations), or older than the commit of `--since` doesn't count.
- It goes by `guardlint-hook-told.json`, so it does nothing outside a git repository, more than 24 hours after the agent last heard of a finding, or when its options differ from
  those at the other events.
- A guardlint without this check, such as 0.4.0, does nothing at these events.

It also names scripts that the agent made in the top folder of the repository, such as `repro.py` or `test_edge_cases.py`, and asks whether they are still needed.
It does so once for each file. This is no finding, so nothing fails, and `guardlint check` doesn't say it. It leaves these alone:

- Files whose name, without `.py`, is a word anywhere in another text file of the repository, such as an import, `pyproject.toml` or a comment. So a script with a
  common word for a name, such as `test.py` or `debug.py`, is seldom named. Files that git doesn't track count too, but not those over 1 MB. With more than about 50 MB of the smaller ones, or thousands of
  them, it says nothing. A mention doesn't count if it is only in a file that git ignores, in a submodule, in a file that a sparse checkout leaves out, or in UTF-16.
  Of more than 10 new scripts, it looks only at the first 10.
- All files if the last commit already has such a script in the top folder, or has no Python file in any other folder.
- `setup.py`, `conftest.py`, `noxfile.py`, `manage.py`, `main.py`, `app.py`, `hatch_build.py` and other names that tools or hosts look for there.
- Files that are committed by then, that git ignores, or that the agent didn't make with the tool `Write`. After a shell command, no one can tell
  whether a new file is the agent's or yours.

### What holds for all changes

- It leaves out what a run on the project would: files that git ignores, and hidden ones that git does not track,
  unless `include` names their folder.
- In a worktree, or another repository inside the project, it uses the settings and
  the record there, if there are any. It names the settings file, because the same paths exist twice.
- It says how to fix the findings first, and then lists at most 20 of each rule. With many rules it lists fewer, to stay
  below the 10,000 characters after which Claude Code cuts most output of hooks. It spreads them over the files, says how many are left
  out and in which files, and gives the `guardlint check` command that lists them all. When there are too many files to name, the command has their folder. It then leaves out
  hidden files that git does not track.
- Under each finding is its line of code, after `    | `. Of a line with more than 160 characters, that is only a part, and of a huge one the start. Characters that can't be seen are
  spelled out, as in `\u{200b}`, so that the code can't hide something or pass for a line of guardlint's.
- If CI runs `guardlint check --config tools/guardlint.toml`, use `guardlint hook --config tools/guardlint.toml`. The path is
  relative to the folder in `CLAUDE_PROJECT_DIR`, and paths in that file to its own folder, as always. It holds for the project that
  the agent was started in, and there also in place of settings in folders inside. Another worktree of its repository uses the file at the same
  place in that worktree, and has to have it, unless you name a file outside the repository. Other
  projects, and other repositories inside this one, keep their own settings.
- An agent gets the whole advice of a rule once in 30 minutes. In between, it gets the first sentence and the command that prints the rest, so
  start the `message` of a ban with what to do. Each subagent counts as an agent of its own. The advice is repeated because it can be gone from
  the conversation, when Claude Code shortens a long one or after `/rewind`, and the hook can't see that.
- A finding that comes back after it was gone, in the same code and function of a file, is marked `(back)`. The agent is then asked to try another way or to ask
  the person. When the code is a little different, it counts as a new finding. An
  exception that is added and taken out again, or a rule that is switched off and on, also makes a finding go and come back.
- Two hooks with different options each keep to what they reported themselves.
- When nothing is left of what it told the agent about a file, and nothing new is wrong there, it says once that it no longer finds
  those problems. It says nothing about other files that are clean, or not Python. It leaves files outside the project alone too,
  unless they belong to another project with settings of its own.
- Rules in Python are code, so they run only for the project that the agent was started in: the one whose settings apply to
  that folder, which Claude Code names in `CLAUDE_PROJECT_DIR`. When that folder
  is reached through a link, the projects at both ends count. In the other
  [worktrees](https://git-scm.com/docs/git-worktree) of its repository they run too, unless that is a submodule. For files of any other project they are left out, and its other rules still
  run. That also goes for a project in a subfolder when the folder that the agent was started in
  has no settings. A note says so next to what was found, but nobody sees it when nothing was. An agent that you start in that
  project later doesn't look at the same change again after a command, so there too, pre-commit or CI finds the rest.
  With `--config`, they run only if that file is in the project and in the same repository. There, a link counts as the file that it
  leads to, unless the project uses that file without `--config` too.
- On old code, the agent hears about every old violation in each file that it touches. To avoid that,
  [record them](#starting-on-code-that-already-has-violations) first, or use `guardlint hook --since HEAD`. That leaves out what the last
  commit had too, as [`check --since`](#checking-only-what-a-change-adds) does, and says how many findings these are. `setup` doesn't add the option, so
  write it into `.claude/settings.json` at each event, or into `args` if the hook has them. What the agent commits
  counts as old from then on; `--since origin/main` compares with where the branch began. When the files can't be compared, as outside git or before the
  first commit, a note says why and everything is listed. A guardlint that doesn't know the option can't run the hook, so everyone who shares
  the settings needs a version that does.
- The agent also hears about code that is only half finished. That costs it some attention.
- When guardlint can't run, for example because of a mistake in the settings or the options, it exits with 1. Claude
  Code then tells you, and the agent carries on. It does the same for a file outside `include` when something
  that `include` names does not exist, unless `exclude` covers the file or git ignores it. After shell commands it
  says so each time, as long as the file differs from the last commit. So put a folder that is generated later in `include` only
  once it exists. Keep the check in pre-commit and in CI.

## Commands

| Command | What it does |
| --- | --- |
| `guardlint check [paths]` | Checks files. `--format json` or `github` changes the output. Paths are relative to the settings file, and in `github` to the repository. `--exact-baseline` fails when recorded violations are gone. `--since origin/main` reports only [what is new](#checking-only-what-a-change-adds) |
| `guardlint hook` | Tells a coding agent about [the files it just changed](#telling-an-agent-after-each-edit) |
| `guardlint setup claude` | Adds that hook to the settings of Claude Code. `--check` shows [whether it runs](#telling-an-agent-after-each-edit) |
| `guardlint rules` | Lists every rule and whether it runs. `--without-findings` lists only the project's own that [find nothing](#rules-that-find-nothing) |
| `guardlint test` | Runs each rule on its own snippets |
| `guardlint baseline` | Takes fixed violations out of the record. `--allow-more` adds new ones |
| `guardlint exceptions [paths]` | Lists inline exceptions with their reasons, and what the settings switch off. `--since origin/main` lists only [the new ones](#reviewing-new-exceptions). `--format json` or `github` changes the output |

guardlint runs the rules in Python that the settings name, and so code of the project. `check`, `rules`, `test`,
`exceptions` and `hook` take `--no-python-plugins`, which leaves those rules out and says so. Without it, they are
only left out when `ignore` has `python`, or when `--select` names no rule in Python. `--select` goes before `ignore`,
and `test` selects every rule unless told otherwise. `baseline` always needs them.

With `--no-python-plugins`, git also starts no programs that the repository's own settings name, and fetches nothing. `hook`
treats every repository like that, except the project that the agent was started in. Files that a filter changes, such as those in
Git LFS, may then count as changed, and `--since` doesn't look for edits inside submodules.

In JSON, `certain` is false for a finding that may be something else, because a type is not known or can be one of several, or because a
class that inherits from this one may bring it.

Exit codes, except for `hook`: 0 when clean, 1 when a rule was broken or `--exact-baseline` failed, 2 when guardlint could not run. Finding no
Python files at all is a 2, unless the paths given were single files.

A file that guardlint can't read is a finding, `guardlint/syntax-error`. Files are read in the
encoding they declare, as in `# coding: latin-1`, apart from a few that are rare, such as `cp437`, which are read as UTF-8 if they can be.
A file that declares an encoding in which plain text can be other code, such as `utf-7`, `unicode_escape` or `utf-16`, can't be read.
Code with more than 1,000 brackets or 10,000 operators inside each other can't be read. Python
3.13 can't run that either, and 3.14 gives up at a few times more.
