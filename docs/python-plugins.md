# Rules in Python

Start with a ban, a pattern or a text rule in the [configuration](configuration.md). Write a
rule in Python when it has to look at arguments or types, or follow its own logic.

```toml
[python-plugins]
paths = ["lint/rules.py"]      # files, or folders: every .py file not starting with `_`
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
  `file.tree`, with a message. Every file is parsed again in Python, so this is slower.
  Lines are counted as Python counts them. `file.source.split("\n")` agrees with that for most
  files, but `splitlines()` also splits at form feeds and a few other characters.

guardlint runs the files in a separate process, with the project's own Python, so a rule can
import anything the project can. `print` is safe and goes to the error output. A rule that
raises, asks for input or names a line that does not exist stops the run with exit code 2, because a crashed check must not look like a clean one.

Python rules are code from the repository, and `guardlint check` runs them. Treat checking an
untrusted repository like running its tests.
