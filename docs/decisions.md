# Decision log

Each entry says what was decided, why, and how hard it is to change. Newest last.

## 1. The name is guardlint

**Why:** guardrails enforced by linting. On December 23, 2026 it was free on PyPI and
crates.io. Two tiny GitHub repositories have similar names, neither with any stars.
**To change:** easy until the first release, hard after.

## 2. Built on Ruff's and ty's libraries, at one pinned version

**Why:** ty's engine works out what a name refers to and what type a value has. Nothing
else fast enough offers that. The libraries have no stability promise, so the version is
pinned exactly, `Cargo.lock` is committed, and only the core crate talks to ty.
**To change:** hard. This is the foundation.

## 3. Plugins come first, not last

**Why:** the research report suggested config rules first and plugins later. The owner
asked for a core library with plugins from the start, and that wins.
**To change:** not planned.

## 4. PETProjectionDataVisualization supplies code, not a test bed

**Why:** the request was "a nice test bed, but let's not do it. You can bring a lot of
the code in from there." This was read as: do not wire guardlint into that repository, but
use its code for good and bad examples and for trying the rules out.
**To change:** easy.

## 5. Apache-2.0 licence

**Why:** the owner's other public Python project uses it, and it is compatible with the
MIT licence of Ruff and ty.
**To change:** easy while there is one contributor.

## 6. GitHub issues are the to-do list

**Why:** the owner asked for issues, pull requests and Actions to be the record. Work is
tracked there, not in a file. Automatic Claude review and triggers is an issue for later.
**To change:** easy.

## 7. Rules are simple and complete, and judging them is a separate step

**Why:** the owner's purpose for guardlint is agentic workflows: "the lints are going to be
stupid, but need to be complete. And then they need to be assessed against whether they are
applicable." This was read as: report every match, even a doubtful one, and make the
judgement explicit. So:

- a banned method on an object with no known type is reported as possible, not dropped;
- built-in rules are on by default;
- the output asks for each finding to be fixed or given a written reason;
- a reason is required, stale exceptions are errors, and `guardlint exceptions` lists every
  reason for review.

**To change:** easy. `unknown = "ignore"` turns the first off for one ban.

## 8. Built-in plugins see Ruff's syntax tree, but never ty

**Why:** wrapping the whole syntax tree in our own types would be thousands of lines to keep
in step. ty is the part that changes most, so it stays behind one file, `semantic.rs`.
Built-in rules ask questions through `FileContext` instead.
**To change:** moderate.

## 9. Resolve only names that could match

**Why:** working out what a name refers to is the slow part. A name is resolved only if it is
spelled like the target or imported under another name from somewhere that leads to it.
Where the file also assigns to that name, as in `print = partial(print)`, what the name holds
at each use decides.
**What this misses:** a target reached through an attribute with a different name, such as
`compat.read` where `compat` renamed `getattr`. The place that created the other name is
flagged when it is an assignment.
**To change:** easy, at the cost of speed.

## 10. A ban that names something that does not exist is an error

**Why:** a typo would otherwise switch the rule off without anyone noticing. A package that is
not installed is different: that is a warning, and matching falls back to import names.
**To change:** easy.

## 11. The project's `.venv` comes before an activated environment

**Why:** pre-commit runs hooks inside an activated environment that holds only the hook. Using
that one would make every rule about a third-party package silently weaker.
**To change:** easy. The `python` setting overrides both.

## 12. Python plugins run in one separate process, and get only what they ask for

**Why:** the research measured this at under a tenth of a second on a million lines, and it
means users never need Rust. A rule names what it wants, and the core sends each use with its
arguments and their types. The process uses the project's own Python. The Python side is
built into the program, so projects do not have to install anything for it.
**To change:** hard once people have written plugins. The interface is small for that reason.

## 13. A failing plugin stops the run

**Why:** in CI and with agents, a check that crashed must not look like a check that passed.
**To change:** easy.

## 14. The record of old violations may only shrink

**Why:** otherwise an agent can make a new violation disappear by recording it. `guardlint
baseline` refuses when a count went up, unless a person passes `--allow-more`. Counts are per
file and rule, as in ESLint, because line numbers change with every edit.
**To change:** easy.

## 15. Rules from Pylint keep Pylint's limits

**Why:** moving from Pylint should not change what is allowed. Only checks that Ruff 0.16.9
does not have were added: `attribute-defined-outside-init`, `too-many-lines` and
`too-many-instance-attributes`.
**To change:** easy, with `max` in the rule's settings.

## 16. The pre-commit hook uses the guardlint the project installed

**Why:** pre-commit would otherwise compile guardlint on every machine, which needs Rust and
takes minutes. After the first release, a small mirror repository can install it from PyPI,
as Ruff does.
**To change:** easy after a release.

## 17. Wheels only, no source package yet

**Why:** a source install needs Rust 1.98 and several minutes. Failing with "no matching
version" is clearer than a long build that breaks.
**To change:** easy.
