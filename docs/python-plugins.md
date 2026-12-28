# Rules in Python

Start with a ban, a pattern or a text rule in the [configuration](configuration.md). Write a
rule in Python when it has to look at arguments or types, or follow its own logic.

```toml
[python-plugins]
paths = ["lint/rules.py"]      # files, or folders with everything in them
time-limit = 60                # seconds for each rule, and for loading each file; default: 60
```

```python
from collections.abc import Iterator

from guardlint import Use, rule


@rule(
    uses=["logging.Logger.info", "logging.Logger.error"],
    classes=["clinic.models.Patient"],
    help="Log patient.id, never the patient record.",
    bad=["import logging\nfrom clinic.models import Patient\nlogging.getLogger().info('x', Patient())"],
    good=["import logging\nlogging.getLogger().info('x', 7)"],
)
def no_patient_in_logs(use: Use) -> Iterator[str]:
    """Bans passing a patient record to a logger."""
    for argument in use.arguments:
        if argument.classes:
            yield f"`{argument.text}` is a patient record"
```

This rule is called `python/no-patient-in-logs`. It is selected, ignored and tested like any
other, and the first line of its docstring is its summary.

In a folder, guardlint loads every `.py` file, also in the folders inside it. It leaves out files and folders whose name starts
with `_` or a dot, virtual environments, and links to folders. So start the name of what only helps the rules, such as `_helpers.py` or
`_tests`, with `_`. A file that `paths` names and that has no rules is an error, and one in a folder is a warning.

- **`@rule`** calls the function once for each use of a name in `uses`, through any alias.
  Return or yield a message for each problem. See `Use` and `Argument` in
  [the package](../python/guardlint/__init__.py) for what it is given.
- **`classes`** names the classes a rule looks for, and `argument.classes` has those that the
  argument may be an instance of. A subclass counts, and so does a part of a union such as
  `Patient | None`. Another class with the same name does not, and a name that does not exist is an error.
  A class with a second name, as after `Old = New`, can be given by either,
  and one made by `namedtuple(...)` by the name it is assigned to. Some made in other ways, such as by `make_dataclass(...)`,
  are refused. A named tuple is a `builtins.tuple`, a function, a method
  or a lambda is a `types.FunctionType` or `types.MethodType`, a module is a `types.ModuleType` and a class is a `builtins.type`.
  A function of `builtins`, such as `len`, is a `types.BuiltinFunctionType`.
  It is empty when the type is not known, for what is inside a container such as `list[Patient]`,
  for a type variable with a bound, and for an alias that refers to itself without a `type` statement.
  It is also empty for a value that is only known as a `Callable`, so a lambda counts only where it stands and not
  as `f` after `f = lambda: 1`. Nothing is found for `builtins.object`.
  What a class inherits from a package that is not installed is not seen either. `argument.type` is text for messages. Don't compare it:
  for `Patient | None` it is not `Patient`, and for `0.1` it is `float*`.
- **`@file_rule`** calls the function with each whole file. Yield a use, a line number, or
  a node of `file.tree`, with a message. This is slower, because every file is parsed again in Python.
  That happens once for all these rules: on Django, with 909 files, one rule that looks at every
  node took 1.3 s and ten took 5 s. The rules share `file.tree`, so do not change it.
  `file.lines` has the lines as Python counts them. `file.source.splitlines()` also splits at
  form feeds and a few other characters. In a notebook, a command such as `%time` or `!ls` is `...` in `file.tree`,
  and `size?` is `size`, because Python can't read them. `file.source` and `file.lines` keep them.
- **`@file_rule(uses=[...])`** also gives the uses of those names, for a rule about the code around
  them. See [below](#rules-about-the-code-around-a-use).
- **`bad` and `good`** are lists of examples for `guardlint test`. One string is one example.
- **`run(*args, **options)`** gives a rule two arguments without a `keyword`, whose `text` is
  `*args` and `**options`, with the stars.
- **Code that several files need** goes in a file whose name starts with `_`, next to the rules:
  `from ._helpers import WORD`, or `from .._helpers import WORD` from a folder inside. Without the dot, Python takes a `_helpers` of the project's
  environment first, and inside a function it can find the one of another folder with rules.
  A file with rules can be imported in the same ways, and its rules still run once. One imported without the dot may be unable to use
  the dot itself, and what another file changes in it, as in `rules.LIMIT = 5`, may not reach the copy whose rules run. Both work if every
  file imports it with the dot.

A rule must decide about each file, or each use, on its own. guardlint does not promise which files a rule sees or
how often: pre-commit names only some, and `check --since` runs the rules on old code too, in the same
process. A rule that remembers what it saw in other files would give answers that depend on that.

## Rules about the code around a use

`file.uses` has the same uses that `@rule` gets one at a time. `file.node(use)` is the node of
`file.tree` for a use: the call, or the name if it is not called. For a name inside a string it is the string.
On Python 3.9, a name in an import gives the statement, and one in an f-string gives the string. `file.parents(use)` goes through the nodes
around it, from the inside out. This rule finds blocking calls in `async` functions, through any alias:

```python
import ast
from collections.abc import Iterator

from guardlint import File, Use, file_rule


@file_rule(
    uses=["time.sleep"],
    help="Use `await asyncio.sleep(...)`.",
    bad=["from time import sleep as wait\nasync def f():\n    wait(1)"],
    good=["import time\ndef f():\n    time.sleep(1)"],
)
def no_blocking_in_async(file: File) -> Iterator[tuple[Use, str]]:
    """Bans blocking calls in `async` functions."""
    for use in file.uses:
        for parent in file.parents(use):
            if isinstance(parent, (ast.FunctionDef, ast.Lambda)):
                break
            if isinstance(parent, ast.AsyncFunctionDef):
                yield use, f"`{use.text}` blocks the event loop"
                break
```

Yield the use rather than its node where you can: when the type of an object is not known, the finding is
then marked as only possible. The function is called for files without a use too, because a
rule may be about what is missing. Start with `if not file.uses: return` if yours is not, before it
touches `file.tree`, and those files are never parsed.

## How they run

guardlint runs the files in a separate process, with the project's own Python, so a rule can
import every package that is installed there. The project's own modules are only among those if the project is
installed too, as `uv sync` and `pip install -e .` do. That has to be Python 3.9 or newer. `print` is safe and goes to the error output. A rule that
raises, asks for input or names a line that does not exist stops the run with exit code 2, because
a crashed check must not look like a clean one. The error names the rule, the file and the line.

So does a rule that takes longer than `time-limit` to check all the files, and the error names it.
If guardlint itself is stopped, a rule that is still running is too: at once, or soon after its
time limit if it is inside C code that blocks Python, such as a slow regular expression.

guardlint does not stop programs that a rule started, and does not wait for them either. Give them a time limit of their own, as with
`subprocess.run(..., timeout=10)`. What they print once guardlint is done can be lost, and
printing it can end them: send the output of a program that should run on elsewhere.

A file that the project's Python can't read, for example because its syntax is newer, is reported as
`guardlint/not-checked` for each rule that reads `file.tree`, or looks around a use with `file.node` or
`file.parents`. The other files are still checked. Set `python` to a Python that can read it, or list the
file in `allow-in` for the rule.

Python rules are code from the repository, and `guardlint check` runs them. So do `rules`,
`test`, `exceptions`, `baseline` and `hook`. For a repository that you do not trust, use
[`--no-python-plugins`](configuration.md#commands), which all but `baseline` have. `hook` runs them only for the
[project that the agent was started in](configuration.md#telling-an-agent-after-each-edit).
