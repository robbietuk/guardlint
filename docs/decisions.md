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

## 18. Rules that Ruff or Pyrefly already has are off by default

**Why:** the owner said "if they're covered by something else, we don't need to cover it." That
was about a list of ideas, and it is applied here to the rules that exist. All 13 were compared
with Ruff 0.17.8 and Pyrefly 1.5.3, on their own examples and on httpx, Rich and Flask. Three
are covered: `no-any`, `no-cast` and `no-defined-outside-init`. The other ten are not, or only
for some forms: Ruff finds `getattr(x, "name")` but not `getattr(x, name)` or `hasattr`.
On those packages Pyrefly found 325
of the 329 uses of `Any`: it missed one in a class's bases, one in a module's `__getattr__`, and
two on lines with a `type: ignore`.
They are off and not deleted, so that this is easy to undo. Deleting them is an issue.
**To change:** easy, in `covered_elsewhere`.

## 19. A run that finds no Python files is an error

**Why:** a wrong `exclude`, or a worktree inside an ignored folder, made guardlint check nothing
and pass. Single files are different, because pre-commit names files that may all be excluded.
**To change:** easy.

## 20. Building the fallback with a call does not make it less silent

**Why:** `return {}` after an error was reported and `return dict()` was not, because any call
counted as handling the error. A call now counts only when it is a statement of its own, such as
`log.warning(...)`, or when it is given the error. On six packages this added about 49 findings to 218.
A call in a condition, a loop's header, `with` or `yield` does not count either: it only chooses or
builds the fallback. On Django, networkx, Rich, httpx and Flask with what they need, that added 21
findings to 865. A line with only `error` on it, or `_ = error`, is not a use of the error.
**What this still misses:** `cache.clear(); return None`, since nothing says which calls record.
**To change:** easy.

## 21. "Now" in a comment counts only when it describes the code

**Why:** `# Now remove the edges` tells the reader what the next step does. On six
packages this wording made up 61 of the 143 findings of `no-change-notes`, and about one of them
was a note about an edit. `# Now uses the cache` is still reported.
**To change:** easy.

## 22. A pattern says what must be there, not everything that is there

**Why:** `run($$$_, shell=True)` missed `run("x", shell=True, check=True)`, and a pattern for
every class missed classes with bases. A rule that silently misses its target is the worst kind
of mistake here. So named arguments match in any order, and a function or class pattern accepts
the decorators, bases, return type and `async` that it does not mention, next to those it does.
Every way to fill the blanks is tried. Code with too many ways is reported as a possible match,
because giving up quietly would be a miss. A blank that could never
match, such as one inside a string, is now an error.
**To change:** easy now, hard once projects have written patterns.

## 23. The middle number of the version rises when guardlint can find more

**Why:** for a linter, new findings are what an upgrade breaks. Projects can then accept `0.2.*`
without getting any. Ruff uses its middle number in much the same way. The version is written
once, in `Cargo.toml`.
**To change:** easy before the first release.

## 24. Strict lints for our own Rust code, on a pinned Rust

**Why:** agents write this code too, so it gets the kind of limits that guardlint puts on Python:
no `unsafe`, no `unwrap` that hides why it can't fail, no unused reach. Clippy's `pedantic` group
is on, apart from seven lints that are listed with reasons in `Cargo.toml`. Rust is pinned
because each new one brings new lints, which would fail unrelated pull requests.
**To change:** easy, in `Cargo.toml` and `rust-toolchain.toml`.

## 26. Less noise from truer messages and settings, not from fewer matches

**Why:** reviewing ten or so findings of each rule showed which ones are mostly noise (issue 25).
Decision 7 says to report every match, so leaving some out by default would hide real ones: "no
longer" mostly describes what happens at run time, but "this setting no longer has any effect" is a
note about an edit, and no simple test tells them apart. So on six packages (855 files) the
default settings still report the same 2,162 places. What changed is what they say, and what a
project can leave out itself:

| Rule | What changed | Findings before | After |
| --- | --- | --- | --- |
| `no-dynamic-access` | A name that is not a plain string gets its own message, and advice | 510 | 510, of which 155 with the new message |
| `no-change-notes` | The message says *may*. `allow` takes phrases | 85 | 85 |
| `no-unfinished` | The same | 222 | 222 |
| `no-compat` | The same | 42 | 42, or 32 with "legacy Windows" and "Windows legacy" allowed |
| `no-silent-fallback` | `allow` takes errors | 267 | 267, or 135 with the four errors below allowed |
| `max-file-lines` | `count = "code"` | 66 | 66, or 19 with it |

The four errors are `KeyError`, `StopIteration`, `AttributeError` and `ImportError`. They are not
allowed by default, because a hidden `AttributeError` or `ImportError` is often a real bug.
`max-file-lines` counts every line by default because Pylint does (decision 15).

An allowed error is compared by spelling and not followed through imports, so an alias is reported
rather than missed. A class of your own that is also called `KeyError` would be allowed by mistake.
The comment rules say *may* for every wording, `TODO` too. Listing which wording is doubtful was
tried, and still made false claims about "workaround" and "added by". `guardlint test` skips the
built-in bad examples that a project allows, so its settings can't make them fail.
**To change:** easy. Each default is one value, and can change on its own.
