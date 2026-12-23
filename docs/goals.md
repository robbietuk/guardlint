# Goals

guardlint enforces the programming rules that a formatter, a standard linter and a type
checker let through. It is meant first as a guardrail for code written by AI agents:
when a review comment keeps coming back, it should become a rule.

## What the first version must do

1. **Core library with plugins.** The core reads files, works out names and types, and
   reports. Every rule lives in a plugin, including the ones that ship with guardlint.
2. **Match meaning, not spelling.** Banning `getattr` also catches `builtins.getattr`,
   `from builtins import getattr as g` and `look = getattr`, and does not flag your own
   method called `getattr`.
3. **New rules without Rust.** Bans, code patterns and text rules in a config file, and
   Python plugins for what config cannot express.
4. **Fast enough to forget.** Under a second for a normal commit, and at least ten times
   faster than Pylint doing the same checks.
5. **Easy to install.** `pip install` or `uv add`, with no Rust needed. The same command
   runs by hand, in pre-commit and in CI.
6. **Rules are tested by example.** Each rule carries bad and good snippets, and
   `guardlint test` fails when a rule misses a bad one or flags a good one.
7. **Can be adopted on old code.** Existing violations can be recorded, so only new ones fail.
8. **Messages an agent can act on.** Each says where, which rule, and what to do instead.

## Not goals

- **Formatting, import order and standard style.** Ruff does this well; run both.
- **Type errors.** Use ty, Pyrefly, mypy or Pyright.
- **Every Pylint check.** Ruff already has many of them. The target is the useful ones
  nobody has made fast.
- **Other languages**, until the Python version has proved itself.

## How we will know it works

| Goal | Check |
| --- | --- |
| Catches what it should | Every bad snippet is flagged and no good snippet is, in CI |
| Works on real code | Findings on a real project are read one by one, and false alarms are written down |
| Speed | A benchmark against Pylint on the same files, published with how to repeat it |
| Installs | CI builds the package on Linux, macOS and Windows, installs it with `pip` and `uv`, and runs it |
