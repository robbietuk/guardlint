# guardlint

guardlint is a Python linter for agentic workflows. It checks code as AI agents write it,
and tells them what to look at again before a person has to.

Agents write code quickly and repeat the same habits: reaching for `getattr`, hiding an
exception, leaving a comment about code that is gone. Asking for better code in a prompt
helps only some of the time. A lint runs every time.

> **Status: being built.** Nothing is released yet, and this page describes the design.
> The [table below](#what-exists-today) shows what is planned and where to follow it.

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

Take a lint that bans `getattr`. All three functions should be reported:

```python
from builtins import getattr as g


def email(user: User) -> str:
    return getattr(user, "email")


def name(user: User) -> str:
    return g(user, "name")


def load_handler(module: ModuleType, handler_name: str) -> Handler:
    return getattr(module, handler_name)
```

The assessment is where they part ways:

| Finding | Does it apply? | What happens |
| --- | --- | --- |
| `email` | Yes, the attribute is known | Write `user.email` |
| `name` | Yes, it is the same problem under another name | Write `user.name` |
| `load_handler` | No, the name is only known at run time | Keep it, with an exception that says why |

The planned form of that exception names the lint and gives the reason, on the line itself:

```python
    return getattr(module, handler_name)  # guardlint: ignore[attributes/no-dynamic-access] the plugin loader needs the name at run time
```

## In an agent's loop

1. The agent changes some code.
2. guardlint reports every finding, each with its location, the lint, and what to do instead.
3. The agent assesses each finding, then fixes it or records an exception with a reason.
4. guardlint runs again, and passes only when every finding has been dealt with.
5. The reviewer reads the exceptions in the diff, instead of hunting for the patterns.

The same check is meant to run in pre-commit and in CI, so a finding cannot be skipped
by not running it.

Exceptions keep the assessment honest. Each must give a reason, and one that no longer
matches anything is itself a finding. A planned command lists every exception with its
reason, so the assessments can be reviewed together. If a lint's findings rarely apply in your project,
limit it to the folders where they do, or remove it.

## Where the lints come from

When the same review comment keeps coming back, turn it into a lint. guardlint is a core
library written in Rust, and every lint is a plugin. Simple lints will need only a config
file, and more involved ones can be written in Python.

Run it beside [Ruff](https://docs.astral.sh/ruff/) and your type checker. guardlint does
not format code, check standard style or report type errors.

## What exists today

The goals, decisions and research are written down. The code is in progress in
[pull request 12](https://github.com/robbietuk/guardlint/pull/12).

| Part | Follow it |
| --- | --- |
| Core library that recognises renamed and indirect uses | [#1](https://github.com/robbietuk/guardlint/issues/1) |
| Lints from a config file | [#2](https://github.com/robbietuk/guardlint/issues/2) |
| Command line, and exceptions with reasons | [#3](https://github.com/robbietuk/guardlint/issues/3) |
| `getattr` and other dynamic attribute access | [#5](https://github.com/robbietuk/guardlint/issues/5) |
| Hidden exceptions, weakened types, leftover comments | [#6](https://github.com/robbietuk/guardlint/issues/6) |
| Lints written in Python | [#7](https://github.com/robbietuk/guardlint/issues/7) |
| Adopting it on old code, so only new findings fail | [#8](https://github.com/robbietuk/guardlint/issues/8) |
| Installing with pip or uv, and the pre-commit hook | [#9](https://github.com/robbietuk/guardlint/issues/9) |
| Ten more code smells to try as lints | [#13](https://github.com/robbietuk/guardlint/issues/13) |

Some lints depend on the type of a value, such as a ban on one class's method. Where the
code has no type hints, guardlint cannot be sure. The plan is to report those cases as
possible findings rather than drop them, unless the lint opts out.

## More

- [Goals](docs/goals.md)
- [Decision log](docs/decisions.md): what was decided along the way, and why
- [Research](docs/research/README.md)

## Licence

[Apache-2.0](LICENSE)
