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

## 19. A run that finds no Python files, or runs no rule, is an error

**Why:** a wrong `exclude`, or a worktree inside an ignored folder, made guardlint check nothing
and pass. Single files are different, because pre-commit names files that may all be excluded.
`select = []` and `ignore = ["all"]` had the same effect, and so did an empty `guardlint.toml` next to
settings in `pyproject.toml`: those are errors too. Switching off one rule or path is a choice, so
`guardlint exceptions` lists it for review.
**To change:** easy.

## 20. Building the fallback with a call does not make it less silent

**Why:** `return {}` after an error was reported and `return dict()` was not, because any call
counted as handling the error. A call now counts only when it is a statement of its own, such as
`log.warning(...)`, or when it is given the error. On six packages this added about 49 findings to 218.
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

## 26. One run uses one settings file, and says which when that is not obvious

**Why:** `guardlint check project` from outside the project used to ignore its settings. Paths
outside the current folder's project now bring their own. Inside it, the project's settings still
hold everywhere, even for a folder with its own: otherwise pre-commit would judge a file by which
other files changed with it. For the same reason, paths that need different settings are an
error. guardlint names the settings that a named path has and that are not used.
**To change:** easy.

## 27. An exception above a statement covers the statement, but not a body

**Why:** formatters split long statements, and the exception should not stop working. Covering the
body of a function or class would hide findings that nobody looked at.
**To change:** easy.

## 28. Code that is nested too deeply is not parsed

**Why:** the parser, ty and the rules all need more stack for each level, and Rust can't recover when
it runs out, so one such file stopped the whole run. Operators and brackets inside each other are
now counted first, and beyond 10,000 or 1,000 the file is reported. Python 3.13 can't compile such
code either. What is only long, such as `a or b or c`, does not count. Threads get 64 MB of stack,
which is only used when needed. Counting adds about 2% to a run.
**What this still misses:** nesting inside a string annotation is not counted.
**To change:** easy.
