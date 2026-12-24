# guardlint

guardlint is a Python linter for agentic workflows. It checks code as AI agents write it,
and tells them what to look at again before a person has to.

Agents write code quickly and repeat the same habits: reaching for `getattr`, hiding an
exception, leaving a comment about code that is gone. Asking for better code in a prompt
helps only some of the time. A lint runs every time.

> **Status: early.** guardlint works, but it is not on PyPI yet, so for now you
> [build it yourself](#try-it). [Known gaps](#known-gaps) lists what it still misses.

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

The same check runs in [pre-commit](docs/configuration.md#pre-commit) and in CI, so a
finding cannot be skipped by not running it.

Exceptions keep the assessment honest. Each must give a reason, and one that no longer
matches anything is itself a finding. `guardlint exceptions` lists them all with their
reasons, so the assessments can be reviewed together. If a lint's findings rarely apply in
your project, limit it to the folders where they do,
[allow what is normal there](docs/configuration.md#allowing-what-is-normal-in-your-project), or
remove it.

## Where the lints come from

When the same review comment keeps coming back, turn it into a lint. guardlint is a core
library written in Rust, and every lint that ships with it is in a plugin. For your own,
simple lints need only a [config file](docs/configuration.md#your-own-rules), and more
involved ones can be [written in Python](docs/python-plugins.md).

Run it beside [Ruff](https://docs.astral.sh/ruff/) and your type checker. guardlint does
not format code, check standard style or report type errors.

## Try it

You need Python 3.10 or newer, and Rust from [rustup](https://rustup.rs). The first build
takes a few minutes.

```sh
git clone https://github.com/robbietuk/guardlint
pip install ./guardlint
```

Then, in your own project:

```sh
guardlint check        # report every finding
guardlint rules        # list the lints, and which ones run
guardlint exceptions   # list the exceptions, with their reasons
```

## Known gaps

A lint should be complete, so a miss is a bug. These are known:

- Names inside string annotations, such as `x: "Any"`
  ([#17](https://github.com/robbietuk/guardlint/issues/17)).
- Calls to a banned function through an attribute that renames it, such as `Box.grab`
  after `grab = getattr` in the class
  ([#18](https://github.com/robbietuk/guardlint/issues/18)).
- Some uses of a ban, such as `super().commit()`
  ([#24](https://github.com/robbietuk/guardlint/issues/24)).

A ban on one class's method depends on knowing the type of the object. Where nothing says
what it is, guardlint reports the call as possible rather than drop it, unless the ban opts out.

Next are the [first release on PyPI](https://github.com/robbietuk/guardlint/issues/16) and
[more ideas for lints](https://github.com/robbietuk/guardlint/issues/13).

## More

- [Configuration](docs/configuration.md): settings, your own lints, exceptions, commands
- [Lints in Python](docs/python-plugins.md)
- [How well it works](docs/evaluation.md): speed, coverage and false alarms
- [Contributing](CONTRIBUTING.md)
- [Goals](docs/goals.md)
- [Decision log](docs/decisions.md): what was decided along the way, and why
- [Research](docs/research/README.md)

## Licence

[Apache-2.0](LICENSE)
