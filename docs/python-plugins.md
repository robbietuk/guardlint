# Rules in Python

Start with a ban, a pattern or a text rule in the [configuration](configuration.md). Write a
rule in Python when it has to look at arguments or types, or follow its own logic.

```toml
[python-plugins]
paths = ["lint/rules.py"]      # files, or folders: every .py file not starting with `_`
time-limit = 60                # seconds for each rule, and for loading each file; default: 60
```

```python
from collections.abc import Iterator

from guardlint import Use, rule


@rule(
    uses=["logging.Logger.info", "logging.Logger.error"],
    help="Log patient.id, never the patient record.",
    bad=["import logging\nclass Patient: ...\nlogging.getLogger().info('x', Patient())"],
    good=["import logging\nlogging.getLogger().info('x', 7)"],
)
def no_patient_in_logs(use: Use) -> Iterator[str]:
    """Bans passing a patient record to a logger."""
    for argument in use.arguments:
        if argument.type == "Patient":
            yield f"`{argument.text}` is a patient record"
```

This rule is called `python/no-patient-in-logs`. It is selected, ignored and tested like any
other, and the first line of its docstring is its summary.

- **`@rule`** calls the function once for each use of a name in `uses`, through any alias.
  Return or yield a message for each problem. See `Use` and `Argument` in
  [the package](../python/guardlint/__init__.py) for what it is given.
- **`@file_rule`** calls the function with each whole file. Yield a line number, or a node of
  `file.tree`, with a message. This is slower, because every file is parsed again in Python.
  That happens once for all these rules: on Django, with 909 files, one rule that looks at every
  node took 1.3 s and ten took 5 s. The rules share `file.tree`, so do not change it.
  `file.lines` has the lines as Python counts them. `file.source.splitlines()` also splits at
  form feeds and a few other characters.
- **`run(*args, **options)`** gives a rule two arguments without a `keyword`, whose `text` is
  `*args` and `**options`, with the stars.
- **Code that several files need** goes in a file whose name starts with `_`, next to the rules:
  `from ._helpers import WORD`. Without the dot, Python takes a `_helpers` of the project's
  environment first, and inside a function it can find the one of another folder with rules.

A rule must decide about each file, or each use, on its own. guardlint does not promise which files a rule sees or
how often: pre-commit names only some, and `check --since` runs the rules on old code too, in the same
process. A rule that remembers what it saw in other files would give answers that depend on that.

guardlint runs the files in a separate process, with the project's own Python, so a rule can
import anything the project can. That has to be Python 3.9 or newer. `print` is safe and goes to the error output. A rule that
raises, asks for input or names a line that does not exist stops the run with exit code 2, because
a crashed check must not look like a clean one. The error names the rule, the file and the line.

So does a rule that takes longer than `time-limit` to check all the files, and the error names it.
If guardlint itself is stopped, a rule that is still running is too: at once, or soon after its
time limit if it is inside C code that blocks Python, such as a slow regular expression.

Python rules are code from the repository, and `guardlint check` runs them. Treat checking an
untrusted repository like running its tests.
