# Adding a lint

Follow these steps to add a lint to a Python project that uses guardlint. They are written for
a coding agent, and work as well for a person. Commands and settings call a lint a *rule*.

If guardlint is not on your `PATH`, put `uv run` in front of each command, or activate the
project's environment.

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

## Lints to copy

Both come from mistakes that coding agents made in a trial, and neither is certain. Copy the ones that suit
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
