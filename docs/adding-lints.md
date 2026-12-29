# Adding a lint

Follow these steps to add a lint to a Python project that uses guardlint. They are written for
a coding agent, and work as well for a person. Commands and settings call a lint a *rule*.

If guardlint is not on your `PATH`, put `uv run` in front of each command, or activate the
project's environment.

If a review comment sent you here, start with the next section. Otherwise go to the [steps](#steps).

## From review comment to rule

A review finds a mistake once. A rule finds it each time it comes back. Say a review of `walk.py` had this comment:

> `seen` holds the `id()` of nodes that nothing else keeps. Python gives the `id()` of an object that is gone to a
> new one, so this skips nodes that it never visited.

1. **Decide whether it can be a rule at all.** Most comments about wrong behaviour can't. Ask: could someone who
   does not know what the program is for point at the wrong line?

   | The comment | A rule? |
   | --- | --- |
   | "Don't use `id()` to tell objects apart" | Yes: a name to ban |
   | "This call needs a `timeout`" | Yes: a call with something missing |
   | "Only `storage` may write files" | Yes: names to ban, and a folder where they are allowed |
   | "The total leaves out the tax" | No: the code looks fine and does the wrong thing. Write a test |
   | "This function is hard to follow" | No: a matter of judgement. Fix it, and leave it at that |

   If it can't be one, say so in your answer to the comment, and stop here. A rule that only resembles the comment is
   worse than none.
2. **Say it without the place.** Not "line 12 of `walk.py`" but "`id()` to tell objects apart". What the reviewer asked
   for instead becomes the `message`.
3. **Take the examples from the review.** The code it was about is the first `bad` example, and the fix is the first
   `good` one. Cut both down to a few lines that make sense alone, with their imports. An example can import the
   project's own modules.
4. **Write the rule** with steps 2 to 6 [below](#steps). The one for this comment is the first of the
   [rules to copy](#rules-from-review-comments).
5. **Check that it finds the original place**, before you fix that:

   ```sh
   guardlint check --select local/no-id walk.py
   ```

   The line from the review has to be in the output. An example can pass while the real code is missed. A pattern
   misses another spelling, such as an alias. Where nothing says what type an object has, a ban on a method reports
   that the call "may be" it, but not with `unknown = "ignore"`, and a rule in Python that asks for the type of an argument finds
   nothing. If the line is missing, make the `bad` example more like the real code until `guardlint test` fails. Then change the rule,
   or add the missing type hint to the code.

   If the code is fixed already, and `git status` shows no change to the file, bring the old version back for a moment.
   `<commit>` is the last one before the fix:

   ```sh
   git restore --source <commit> walk.py
   guardlint check --select local/no-id walk.py
   git restore walk.py
   ```
6. **Look at what else it finds**, with `guardlint check --select local/no-id` on the whole project. Read each finding
   as in step 7 below. The same mistake in other places shows that the rule is worth having. If most findings are
   fine as they are, narrow the rule or limit it to [some folders](configuration.md#settings-for-one-rule). If that does not help, drop it.
7. **Commit the rule together with the fix**, and name the rule in your answer to the comment. Say too what it can't find.

## Steps

1. **Say what is banned and what to do instead**, in one sentence each. If you can't say what
   to do instead, ask before you add the lint. This becomes the `message`, which an agent acts on: name
   the better way first, and then any workaround that would be just as bad.
2. **Check that nothing has it already.** Run `guardlint rules`, and look in Ruff's and the type
   checker's rules. If one of those covers it, turn that on instead.
3. **Pick the simplest kind that works**, from the table below.
4. **Write the `bad` and `good` snippets first.** Put in `bad` the code that prompted the lint,
   and other ways to write the same thing. Put in `good` the replacement, and harmless code that
   looks similar.
5. **Write the lint.** Settings go in `guardlint.toml` at the root of the project, or under
   `[tool.guardlint]` in `pyproject.toml`. Use the file the project already has.
6. **Run `guardlint test`** until it exits with 0 and prints no warning about your lint. To run
   only yours, add `--select local/your-id`, or `--select python/your-id` for one in Python.
7. **Run `guardlint check`** on the whole project and read every finding:
   - The lint is right: fix the code.
   - The lint is right, but this code is a justified exception: add
     `# guardlint: ignore[local/your-id] the reason` on that line.
   - The lint matches something it was not meant to: add that code to `good`, and narrow the lint.
8. **Commit the lint together with the fixes and exceptions.**

Keep the lint simple and let it report every match. Do not narrow it to hide code that should be
judged. Do not run `guardlint baseline --allow-more` to make findings go away: whether to accept
old violations is for the project's owner to decide.

## Which kind

| You want to ban | Use | Full name of the lint |
| --- | --- | --- |
| A function, class, method or module, under any alias | [`[[ban]]`](#a-ban) | `local/your-id` |
| A shape of code, such as a call with a certain argument | [`[[pattern]]`](#a-pattern) | `local/your-id` |
| Wording in comments, strings or the file as a whole | [`[[text]]`](#a-text-rule) | `local/your-id` |
| Imports of one part of the project in another, as in MVVM | [`[[layer]]`](configuration.md#layers-which-part-may-import-which) | `local/your-id` |
| Anything that depends on types, or needs logic | [Python](#a-rule-in-python) | `python/your-function` |

Prefer a ban to a pattern when both would work: a ban follows aliases, and a pattern compares
spelling. All four examples below work as they are.

### A ban

```toml
[[ban]]
id = "no-os-system"
names = ["os.system"]
message = "Use subprocess.run with a list of arguments."
bad = ["import os as o\no.system('ls')", "from os import system\nsystem('ls')"]
good = ["class Fan:\n    def system(self) -> None: ...\nFan().system()"]
```

Use the full name of what you ban: `builtins.print`, `requests.Session.get`. A name that does not
exist is an error.

When a method's name is common, such as `get`, `close` or `execute`, and the project has few type
hints, the lint reports many calls that "may be" it. If most of them are not, add `unknown = "ignore"`
to the ban. Then only certain uses are reported, so say in your summary that others can be missed.

### Layers

To keep one part of the project from using another, ban the module and say where:

```toml
[[ban]]
id = "domain-no-infra"
names = ["infra"]
message = "The domain must not know about infra. Pass it what it needs."

[rules."local/domain-no-infra"]
only-in = ["src/domain"]
```

### A pattern

```toml
[[pattern]]
id = "no-shell-true"
match = "subprocess.run($$$_, shell=True)"
message = "Pass a list of arguments and drop shell=True."
bad = ["subprocess.run(command, check=True, shell=True)"]
good = ["subprocess.run(['ls'], check=True)"]
```

`$X` stands for one expression, statement or name. `$$$X` stands for any number of them. Named
arguments match in any order.

### A text rule

```toml
[[text]]
id = "no-banner-comments"
regex = '^#\s*[-=]{5,}'
in = "comments"
message = "Remove the banner. Split the module if it needs sections."
bad = ["# ======\nx = 1"]
good = ["# a - b\nx = 1"]
```

`in` is `"comments"`, `"strings"` or `"file"`. Put the expression in single quotes, so that TOML
leaves its backslashes alone.

### A rule in Python

Name the file in the settings:

```toml
[python-plugins]
paths = ["lint/rules.py"]
```

Then write `lint/rules.py`:

```python
from collections.abc import Iterator

from guardlint import Use, rule


@rule(
    uses=["datetime.datetime.now"],
    help="Pass a timezone, as in datetime.now(timezone.utc).",
    bad=["from datetime import datetime\ndatetime.now()"],
    good=["from datetime import datetime, timezone\ndatetime.now(timezone.utc)"],
)
def no_naive_now(use: Use) -> Iterator[str]:
    """Bans reading the clock without a timezone."""
    if use.is_call and not use.arguments:
        yield "this time has no timezone"
```

The function runs once for each use of a name in `uses`. Yield a message for each problem. The
name of the function becomes the name of the lint, here `python/no-naive-now`, and the docstring
is required. [Rules in Python](python-plugins.md) lists what a rule is given, and how to check
whole files.

## Rules from review comments

Each belongs to a comment that a review might have. Copy one that fits, or start your own from it.

**"Don't use `id()` to tell objects apart."** The `id()` of an object that is gone can belong to a new one. While something
keeps the objects, as in a search for cycles, `id()` is right, and needs an exception that says what keeps them.
The objects themselves in a set, or `node in seen` with a list, are no replacement: those compare with `==`, so
two equal nodes in different places count as one:

```toml
[[ban]]
id = "no-id"
names = ["builtins.id"]
message = "Compare with `is`, not `==` or `in`. To look objects up, keep each one beside its id, as in `{id(node): node}`, and say so in an exception. `id()` can be the same for a new object once the old one is gone."
bad = [
    "def visit(node, seen):\n    if id(node) not in seen:\n        seen.add(id(node))",
    "def same(a, b):\n    return id(a) == id(b)",
    "def in_order(nodes):\n    return sorted(nodes, key=id)",
]
good = [
    "def visit(node, seen):\n    if not any(node is other for other in seen):\n        seen.append(node)",
    "def visit(node, seen):\n    seen[id(node)] = node  # guardlint: ignore[local/no-id] seen keeps the node",
    "def find(id: int) -> int:\n    return id",
]
```

**"This changes an object that every caller shares."** `logging.getLogger()` without a name gives the same logger to the whole program,
so changing it changes what every other module logs:

```toml
[[pattern]]
id = "no-root-logger-change"
match = [
    "logging.getLogger().setLevel($$$_)",
    "logging.getLogger().addHandler($$$_)",
    "logging.getLogger().removeHandler($$$_)",
    "logging.root.setLevel($$$_)",
    "logging.root.addHandler($$$_)",
    "logging.root.removeHandler($$$_)",
    "$ROOT = logging.getLogger()",
    "$ROOT: $_ = logging.getLogger()",
]
message = "Change the logger of this module, `logging.getLogger(__name__)`. Only the start of the program sets up logging for all of it."
bad = [
    "import logging\nlogging.getLogger().setLevel(logging.DEBUG)",
    "import logging\nlogging.root.removeHandler(logging.root.handlers[0])",
    "import logging\nroot = logging.getLogger()\nroot.setLevel(logging.DEBUG)",
    "import logging\nroot: logging.Logger = logging.getLogger()\nroot.setLevel(logging.DEBUG)",
]
good = ["import logging\nlogging.getLogger(__name__).setLevel(logging.DEBUG)"]

[rules."local/no-root-logger-change"]
allow-in = ["src/shop/__main__.py"]
```

Put the file that starts your program in `allow-in`. The rule also reports `log = logging.getLogger()` when `log` is only read or
written to, because a pattern can't follow the name to see what happens to it. Often `logging.getLogger(__name__)` is better there too.
Otherwise it needs an exception. A pattern compares spelling, so repeat the lines with `getLogger()` if your code has
`from logging import getLogger`, and with `L.getLogger()` and `L.root` if it has `import logging as L`.

For a function of your own that gives every caller the same object, such as a
cached `load_settings()`, match `load_settings().update($$$_)` and `load_settings()[$_] = $_`. A pattern
looks at one statement, so it misses `settings = load_settings()` followed by `settings.update(...)`. If the
object has a class of its own, ban the method of that class instead. That follows the object from
one statement to the next.

**"This call needs a `timeout`."** A pattern can't say that something is missing. A rule in Python can:

```python
from collections.abc import Iterator

from guardlint import Use, rule


@rule(
    uses=["subprocess.run", "subprocess.call", "subprocess.check_call", "subprocess.check_output"],
    help="Pass `timeout=`, and decide what happens when the time is up.",
    bad=["import subprocess\nsubprocess.run(['git', 'fetch'], check=True)"],
    good=[
        "import subprocess\nsubprocess.run(['git', 'fetch'], check=True, timeout=60)",
        "import subprocess\ndef run(*args, **options):\n    return subprocess.run(*args, **options)",
    ],
)
def no_missing_timeout(use: Use) -> Iterator[str]:
    """Bans waiting for another program without a time limit."""
    given = any(argument.keyword == "timeout" or argument.text.startswith("**") for argument in use.arguments)
    if use.is_call and not given:
        yield "this waits for ever if the program hangs"
```

It goes in a file that [`[python-plugins]`](#a-rule-in-python) names. It leaves out calls that pass on `**options`, because the
time limit may be in there.

## Lints to copy

All three come from mistakes that coding agents made in trials, and none is certain. Copy the ones that suit
the project.

**A value that only a comment keeps equal.** Agents write a constant twice and note that it is "the same
as" the other:

```toml
[[text]]
id = "no-second-copy"
regex = '\bsame (value )?as `*(\w+\.)*[A-Z][A-Z0-9]*_[A-Z0-9_]+|\b[Kk]eep ((this|these|it|them|both) )?(in (sync|step)|the same as)|\b([Mm]ust|[Hh]as to) (stay|be kept) (in sync|equal|the same)'
in = "comments"
message = "Import the value, or move it to a small module that both sides can import. If that is not possible, add a test that compares the two. Rewording or deleting the comment is no fix."
bad = [
    "CACHE_MIB = 1024  # the same as model.DEFAULT_CACHE_BYTES",
    "LIMIT = 1  # keep in sync with app.py",
]
good = ["# the same steps as below\nLIMIT = 1"]
```

**A program that restarts itself with other environment variables.** Agents did this only after the user had
changed a setting, so the next ordinary start ran without them. The ban can't tell whether that is so. It asks
at the right moment, and code that is right needs an exception:

```toml
[[ban]]
id = "no-exec"
names = ["os.execv", "os.execve", "os.execvp", "os.execvpe"]
message = "Check at every start whether the program needs this environment, not only after the action that led here. Otherwise the next ordinary start runs without it."
bad = ["import os\nos.execve('a', [], {})"]
good = ["import os\nos.getcwd()"]
```

**An object that equals any text.** An agent wrote this to pass tests that contradicted each other. It makes every
comparison with a text succeed. In about 21,000 files from PyPI and Python's library, the pattern found nothing:

```toml
[[pattern]]
id = "no-equal-to-any-text"
match = """
def __eq__(self, $OTHER):
    $$$_
    if isinstance($OTHER, str):
        return True
    $$$_
"""
message = "Compare the value, as in `return self.value == other`. If only a test asks for this, the test may be wrong: say so. `return isinstance(other, str)` is no fix."
bad = [
    "class Code:\n    def __eq__(self, other):\n        if isinstance(other, str):\n            return True\n        return False",
    "class Code:\n    def __eq__(self, other: object) -> bool:\n        if isinstance(other, str):\n            return True\n        return NotImplemented",
]
good = [
    "class Code:\n    def __eq__(self, other):\n        if isinstance(other, str):\n            return self.value == other\n        return NotImplemented",
]
```

## Lints to copy for tests

An agent can make a failing test pass by emptying or skipping it. Much of this is found already:

| The test | Found by |
| --- | --- |
| `assert True`, or an assertion inside a `try` that hides its failure | `tests/no-unfailing-assert`, on by default |
| A test function with only a docstring, or a docstring and `pass` | `structure/no-empty-function`, off by default |
| `except Exception: pytest.skip(...)` | `tests/no-skip-on-error`, on by default |
| `# assert total == 3` | Ruff's `ERA001` |
| `assert (total == 3, "wrong")`, `assert total == total`, `assert total == 3 or True` | Ruff's `F631`, `PLR0124` and `SIM222` |

These two find what is left. Both go in a [file for Python rules](#a-rule-in-python).

**A test with nothing in it** counts as passed. The rule leaves out tests that are skipped, because those don't, whether
the skip is on the test, on its class or in `pytestmark`:

```python
import ast
from collections.abc import Iterator

from guardlint import File, file_rule


@file_rule(
    help="Call the code and assert what it should do, or delete the test. To leave it out for now, use "
    "`@pytest.mark.skip(reason=...)`, so that it does not count as passed.",
    bad=[
        "def test_a():\n    pass",
        "class TestA:\n    async def test_a(self):\n        '''Checks a.'''\n        ...",
        "import pytest\n@pytest.mark.usefixtures('db')\ndef test_a():\n    return",
    ],
    good=[
        "def test_a():\n    assert f() == 1",
        "import pytest\n@pytest.mark.skip(reason='needs a GPU')\ndef test_a():\n    pass",
        "import unittest\n@unittest.skip('needs a GPU')\nclass TestA:\n    def test_a(self):\n        pass",
        "import pytest\npytestmark = pytest.mark.skip(reason='needs a GPU')\ndef test_a():\n    pass",
        "import pytest\n@pytest.fixture\ndef test_client():\n    pass",
        "class FakeFile:\n    def close(self):\n        pass",
    ],
)
def no_empty_test(file: File) -> Iterator[tuple[ast.AST, str]]:
    """Bans tests that do nothing, and so always pass."""
    if is_left_out(file.tree):
        return
    classes = [node for node in file.tree.body if isinstance(node, ast.ClassDef)]
    for scope in [file.tree, *(node for node in classes if not is_left_out(node))]:
        for test in scope.body:
            if (
                isinstance(test, (ast.FunctionDef, ast.AsyncFunctionDef))
                and test.name.startswith("test")
                and not is_left_out(test)
                and all(does_nothing(line) for line in test.body)
            ):
                yield test, f"`{test.name}` does nothing"


def is_left_out(node: "ast.Module | ast.ClassDef | ast.FunctionDef | ast.AsyncFunctionDef") -> bool:
    """Whether it is skipped, by a decorator or by `pytestmark`, or is a fixture."""
    marks = [] if isinstance(node, ast.Module) else [ast.dump(mark) for mark in node.decorator_list]
    for line in node.body:
        if isinstance(line, ast.Assign) and "'pytestmark'" in ast.dump(line.targets[0]):
            marks.append(ast.dump(line.value))
    return any("skip" in mark or "'fixture'" in mark for mark in marks)


def does_nothing(line: ast.stmt) -> bool:
    """Whether it is `pass`, `...`, a docstring or a `return` of nothing."""
    if isinstance(line, (ast.Expr, ast.Return)):
        return line.value is None or isinstance(line.value, ast.Constant)
    return isinstance(line, ast.Pass)
```

It misses an empty test inside an `if` or a class within a class. If code outside of your tests has functions whose names start
with `test`, such as `test_connection`, set [`only-in`](configuration.md#settings-for-one-rule) to the folder with the tests.

**A test that is skipped, or expected to fail, without a reason.** The rule can't judge a reason that is given, so read
those in review:

```python
import re
from collections.abc import Iterator

from guardlint import Use, rule


@rule(
    uses=["pytest.skip", "pytest.xfail", "pytest.mark.skip", "pytest.mark.xfail"],
    help="Fix the test or the code. If the test can't run or pass here, give the cause, as in "
    "`skip(reason='needs a GPU')`. That it fails is no reason.",
    bad=[
        "import pytest\n@pytest.mark.skip\ndef test_a():\n    assert f() == 1",
        "import pytest\n@pytest.mark.skip()\nclass TestA: ...",
        "from pytest import mark\n@mark.xfail(strict=True)\ndef test_a():\n    assert f() == 1",
        "import pytest\nCASE = pytest.param(1, marks=pytest.mark.xfail)",
        "import pytest\ndef test_a():\n    pytest.skip('')",
        "import pytest\n@pytest.mark.skip(reason=None)\ndef test_a():\n    assert f() == 1",
    ],
    good=[
        "import pytest\n@pytest.mark.skip(reason='needs a GPU')\ndef test_a():\n    assert f() == 1",
        "import pytest\ndef test_a():\n    pytest.skip('needs a GPU')",
        "import pytest\ntry:\n    f()\nexcept pytest.skip.Exception:\n    raise",
    ],
)
def no_unexplained_skip(use: Use) -> Iterator[str]:
    """Bans skipping a test, or expecting it to fail, without a reason."""
    if not use.certain or not (use.is_call or ".mark." in use.name):
        return
    given = [argument for argument in use.arguments if argument.keyword in (None, "reason")]
    if all(re.fullmatch(r"None|[a-zA-Z]*['\"\s]+", argument.text) for argument in given):
        yield f"`{use.text}` gives no reason"
```

For `unittest`, Pyrefly reports `@unittest.skip` without a reason, but only in a project that has settings for it: the `basic`
preset, which it uses otherwise, does not.

**How often they are right.** We tried both on about 2,000 test files from 51 packages, and read every finding:

| Lint | Findings | Right | The others |
| --- | --- | --- | --- |
| `no-empty-test` | 26 | 16 | Nine in pytest's own examples and test data, empty on purpose, and a test of a decorator |
| `no-unexplained-skip` | 30 | 28 | Two short names, as in `xfail = pytest.mark.xfail`, that are given a reason where they are used |

Nine of the 16 empty tests switch off one from a base class, which a skip with a reason does too, and visibly. Some of the 28
have the reason in a comment beside them. In `reason=`, pytest prints it.

## If something goes wrong

| Output | What to do |
| --- | --- |
| `this bad example was not flagged` | The lint is too narrow, or the snippet does not show the code you mean. Include its imports, as in a real file |
| `has no bad example` | Add a `bad` snippet. This is a warning, so `guardlint test` still exits with 0 |
| `does not exist, so a rule about it would never match` | Correct the spelling, and write the full name, such as `os.system` |
| `there is a folder ..., but nothing in it is called ...` | The same, or correct the spelling |
| `needs its module` | Write `builtins.getattr`, not `getattr` |
| `the package ... is not installed` | Install the project's dependencies, or set `python` to its environment. If the package is part of the project, add its folder to `src`. Until then, bans on methods of that package do not work |
| `unknown field` | A setting is misspelt. The message lists the ones that exist |

Exit codes: 0 is clean, 1 means findings or failed examples, 2 means guardlint could not run. Do
not treat a 2 as a pass.

[Configuration](configuration.md) has every setting. To add a lint to guardlint itself, for
everyone, see [CONTRIBUTING.md](../CONTRIBUTING.md#adding-a-rule).
