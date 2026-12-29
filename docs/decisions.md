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

- a banned method on an object with no known type is reported as possible, not dropped (decision
  44 narrows this);
- built-in rules are on by default, apart from those in decisions 18 and 40;
- the output asks for each finding to be fixed or given a written reason;
- a reason is required, stale exceptions are errors, and `guardlint exceptions` lists every
  reason for review.

**To change:** easy. `unknown = "ignore"` turns the first off for one ban.

## 8. Built-in plugins see Ruff's syntax tree, but never ty

**Why:** wrapping the whole syntax tree in our own types would be thousands of lines to keep
in step. ty is the part that changes most, so it stays behind one module, `semantic`.
Built-in rules ask questions through `FileContext` instead.
**To change:** moderate.

## 9. Resolve only names that could match

**Why:** working out what a name refers to is the slow part. A name is resolved only if it is
spelled like the target or imported under another name from somewhere that leads to it.
Where the file also assigns to that name, as in `print = partial(print)`, what the name holds
at each use decides. An import stops counting once something surely takes its name over: a function or
class without a decorator, an import of one, or a literal. Everything else counts as uncertain and
keeps being reported: an import in `try`, a function that may run before that, or what a call or a decorator gives back.
An attribute of a module with another name than the target, such as `socket.error` for `OSError`, is resolved only if the text of
that module, and of those it leads to, says that it may be one.
**Why not every attribute:** measured on 29 December 2026, on 331 files of Python's library. Resolving every one took about 10
times as long as a whole run with the default rules, and only asking ty which of the imported names are modules about 6 times.
Reading the text of the modules costs about 1%.
**Why not through classes and objects,** as in `Shop.fetch` or `self.fetch` after `fetch = getattr` in the class: it was built
and measured on the same day, and left out. It gave 3 of the 36 new findings, one of them doubtful, against 33 through modules, for
most of the lost time. The assignment itself is already reported, and an exception there would stop covering the uses in
the class. A subclass may also put something else there, so a finding would not be certain.
**What this misses:** those, names that an installed package made, because reading those takes time and seldom finds any (see
decision 10), and the other cases under "Known gaps" in [the evaluation](evaluation.md). The place that created the other name
is flagged when it is an assignment.
**To change:** easy, at the cost of speed.

## 10. A ban that names something that does not exist is an error

**Why:** a typo would otherwise switch the rule off without anyone noticing. A package that is
not installed is different: that is a warning, and matching falls back to import names. So is a
folder with the package's name but no such module in it, such as `docker/` with a Dockerfile, or one
part of a namespace package. A misspelt name in a namespace package is therefore only a warning. The same goes for a name
that a module mentions and may make with its `__getattr__`.
**Why not an error:** lint jobs often run without the project's dependencies, and functions are
still found by import name there, also where one of the project's own modules re-exports them.
Installed packages are not searched for re-exports, because that takes time and seldom finds any. A
star import that brings the name from the missing package counts even if a later star import
replaces it, because star imports can form a circle. Failing would make people drop the ban. The
warning is shown where it was easy to miss instead: in pre-commit, and as an annotation on GitHub.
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
baseline` refuses to add any, unless a person passes `--allow-more`. What is recorded for each
violation is in decision 27.
**To change:** easy.

## 15. Rules from Pylint keep Pylint's limits

**Why:** moving from Pylint should not change what is allowed. Only checks that Ruff 0.16.9
does not have were added: `attribute-defined-outside-init`, `too-many-lines` and
`too-many-instance-attributes`. The last also counts the fields of an attrs class where Pylint
misses them, as with `@attr.s(auto_attribs=True)`.
**To change:** easy, with `max` in the rule's settings.

## 16. The pre-commit hook that installs itself has its own repository

**Why:** pre-commit builds a hook from the repository that offers it. From this one, that would compile
guardlint on every machine, which needs Rust and takes minutes. So
[guardlint-pre-commit](https://github.com/robbietuk/guardlint-pre-commit) holds only a hook and one dependency,
guardlint from PyPI, as Ruff does. The hook in this repository stays, and runs the guardlint that the project
installed.

- **That repository looks for the newest version on PyPI itself,** every six hours, and tests the hook before
  it adds the tag. A step in the release here would need a stored token for another repository.
- **The hook's version is separate** from the guardlint that runs in CI, so the two can disagree until both are
  upgraded. The README says so, and the hook with `uv run` avoids it.
- **An environment outside `.venv` is not found,** except an active conda environment (decision 80). pre-commit puts its own in
  place of the active one. guardlint then warns that the packages are not installed, and
  [pre-commit](configuration.md#pre-commit) has the ways around it.

**To change:** easy, but people's settings name that repository, so it has to stay.

## 17. Wheels only, no source package yet

Replaced by decision 56.

## 18. Rules that Ruff or Pyrefly already has are off by default

**Why:** the owner said "if they're covered by something else, we don't need to cover it." That
was about a list of ideas, and it is applied here to the rules that exist. All 13 were compared
with Ruff 0.17.8 and Pyrefly 1.5.3, on their own examples and on httpx, Rich and Flask. Three
are covered: `no-any`, `no-cast` and `no-defined-outside-init`. The other ten are not, or only
for some forms: Ruff finds `getattr(x, "name")` but not `getattr(x, name)` or `hasattr`.
On those packages Pyrefly found 325
of the 329 uses of `Any`: it missed one in a class's bases, one in a module's `__getattr__`, and
two on lines with a `type: ignore`.
They were off and not deleted at first, so that this was easy to undo. On 28 December 2026 the owner decided to delete
`no-cast` and `no-defined-outside-init`, which leaves less to maintain. `no-any` stays, because a rule that bans `Any` and
`object` as types may need it. Pyrefly also reports attributes created in `setUp` or in a helper of `__init__`, which
`no-defined-outside-init` accepted. A project that still names a deleted rule is told what to use instead.
`no-swallowed-errors` joined them later. The comparison had used Ruff's defaults, and with `check-typed-exception` its
`S110` and `S112` find 311 of 319 on six packages. The cost: without any settings, nobody hears about swallowed errors.
**To change:** easy: remove `off_by_default` from the rule. A deleted rule has to come back from git's history.
For `object`, see [decision 69](#69-any-and-object-are-banned-by-two-rules-both-off-by-default).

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
A call in a condition, a loop's header, `with` or `yield` does not count either: it only chooses or
builds the fallback. On Django, networkx, Rich, httpx and Flask with what they need, that added 21
findings to 864. A line with only `error` on it, or `_ = error`, is not a use of the error.
Two calls count also when they are returned, because they say what went wrong: one to a logger, as in `return log.warning(...)`,
and `sys.exit(...)`.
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
So does a pattern for `try` with other handlers, `as`, `else` and `finally`: in eight packages the
one in our guide found 63 of 84 handlers that only `pass`.
Every way to fill the blanks is tried. Code with too many ways is reported as a possible match,
because giving up quietly would be a miss. A blank that could never
match, such as one inside a string, is now an error.
**To change:** easy now, hard once projects have written patterns.

## 23. The middle number of the version rises when guardlint can find more

**Why:** for a linter, new findings are what an upgrade breaks. Projects can then accept `0.2.*`
without getting any, apart from exceptions that a fixed false alarm leaves unused. Ruff uses its middle number in much the same way. The version is written
once, in `Cargo.toml`.
**To change:** easy before the first release.

## 24. Strict lints for our own Rust code, on a pinned Rust

**Why:** agents write this code too, so it gets the kind of limits that guardlint puts on Python:
no `unsafe`, no `unwrap` that hides why it can't fail, no unused reach. Clippy's `pedantic` group
is on, apart from seven lints that are listed with reasons in `Cargo.toml`. Rust is pinned
because each new one brings new lints, which would fail unrelated pull requests.
**To change:** easy, in `Cargo.toml` and `rust-toolchain.toml`.

## 25. A pattern compares stars, `**` in a dictionary and f-string conversions

**Why:** `lambda *a: 1` also matched `lambda **a: 1`, and `{a: b, **c}` matched `{**a, b: c}`,
because the comparison dropped the difference. Leaving out a star, a `**` or a conversion still
says nothing about it: `f"{$X}"` accepts `f"{x!r}"`, a plain `$A` accepts `*args`, and `**$$$X`,
`*$$$X` and `{$$$K: $V}` take any entries or parameters. Making those strict would have caused
misses, as in decision 22. A format such as `:>10` does have to be in the pattern.
**What this still ignores:** the bare `*` and `/` between parameters, `lazy` on an import, and
whether a type parameter has a bound or a default. The text inside an f-string is compared as it
is spelled, without its `r` prefix. A `$$$` blank that is used twice but takes only keys in one place can
still mix up `a: b` and `**a`: `f({$$$K: b}, {$$$K: $_})` matches `f({a: b}, {**a, **b})`.
**To change:** easy now, hard once projects have written patterns.

## 26. A rule in Python gets 60 seconds for the whole project

**Why:** a rule with an endless loop stopped guardlint forever and did not say which rule it was.
A limit for each file would not depend on the size of the project, but Python would have to report
after each one. The default is long because stopping a rule that works is worse than waiting for
one that does not. The limit is for each rule, and for loading each file, so the error can name
what was stuck.
**When guardlint itself is stopped:** Python notices that its input closed, which works on every
system however guardlint was stopped. Code that blocks all of Python, such as a slow regular
expression, runs on until the time limit.
**To change:** easy.

## 27. The record names each violation, and starting one takes `--allow-more`

**Why:** the record held a count for each file and rule, so fixing one violation made room for
another, and deleting the file let an agent record everything again. Now:

- Each violation is recorded by the code of its statement and the function or class around it.
  Comments are left out, so that a reason given for one violation does not make its neighbour new.
  Line numbers change with every edit. The code alone is not enough, because
  `except Exception:` looks the same everywhere. The text is stored as it is, so a reviewer
  can read it. Only what comes after 200 characters is replaced by a hash.
- Having no record counts as having an empty one, so `guardlint baseline` refuses there too. Looking
  in the git history for a deleted record was the alternative. It needs git and a full clone,
  and a first record is made only once, so one extra option costs less.
- `--allow-more` can name rules. Adding a rule is when a project uses it most, and accepting
  everything then would let new violations of the other rules in as well.
- `check --exact-baseline` fails when recorded violations are gone. It is an option because
  failing on every fix would get in the way while working. It is meant for CI.

**What this costs:** a recorded violation counts as new once its statement changes (decision 46 leaves
the layout out of that), or its
function, class or file is renamed. It then has to be fixed or given a reason, as with code that
is touched anyway. Fixing one of several violations in a statement makes the others new.
**What this misses:** replacing a violation by one with the same code in the same function,
such as `except Exception: pass` around something else. A recorded class, function or file that is
too big can also grow further. And nothing on the agent's own machine can stop it from using
`--allow-more` or editing the record, so the documentation says how to require a person's review
of that file on GitHub.
**To change:** easy before the first release, since the file's format changes with it.

## 28. Less noise from truer messages and settings, not from fewer matches

**Why:** reviewing ten or so findings of each rule showed which ones are mostly noise (issue 25).
Decision 7 says to report every match, so leaving some out by default would hide real ones: "no
longer" mostly describes what happens at run time, but "this setting no longer has any effect" is a
note about an edit, and no simple test tells them apart. (For blocks such as `.. versionchanged::` in a docstring
there is one, so those are left out since. They document a change for users.) So on six packages (855 files) the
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

## 29. A ban covers every use that may reach the target

**Why:** each of these got past a ban: `super().commit()`, `self.commit()` when a base class has
no known type, `os.environ = {}`, `os.path.join` after `import os`, and names from a star import.
- What a base class with no known type may define is reported as possible. A base that is written
  as `Any` does not count, since every `Mock()` in a test has one.
- What `self`, `cls` or `super()` lacks is reported as possible too, since a mixin gets it from the class it is
  joined with. With `commit`, `get`, `close`, `execute` and `start` banned, that added 6 possible findings to 2,250 in
  Django, SQLAlchemy, pandas, Celery and five more packages. All 6 were in a mixin, a wrapper or a base class. Looking for a class that joins
  both would miss those that other projects make. A class with `@final` and an enum with members are left out.
- Assigning to an attribute is a use of it, also as `self.name = value` in a subclass. Assignments
  in the class that has the attribute are not, because they create it. After assigning over a base
  class with no known type, reading `self.name` is not reported again.
- A star import also brings the banned names that the other module imported under a new name.
- `importlib.import_module("subprocess")` and `__import__("subprocess")` count as imports.
- One report for the import of a banned module is enough, so its uses are reported only where no
  import names it. For a package that is not installed, uses are reported too, because
  `from package import name` does not say whether `name` is a module.
- After `from package import *` from a package that is not installed, a name counts until every
  path through the code has bound it again. Code in a `try` may stop at any point, and a function
  may run before the code below it.

**What this misses:** a banned module that another project file imports under a new name,
`self.save()` after a class only sometimes does `self.save = other`, and, for names from such a
star import, `name += 1` and a function inside a function that uses `global`.
Also `import_module` calls with a computed name, or where the file does not import `import_module` or
`importlib` by name, or calls it by another one, as in `load = importlib.import_module`.

## 30. A string counts as a type when ty reads it as one, or when it stands where a type goes

**Why:** quoting a type was a way around any ban on it. ty knows which strings are types, so
`d["Any"]` and `Literal["Any"]` are left alone. But ty skips code that never runs, some places such
as `cast("Any", x)` in a decorator, and strings that it refuses, such as `r"Any"`, which Python
accepts. So a string is also read when it stands in an annotation, a type alias, a base class, an
argument of `cast`, `NewType`, `TypeVar` or `assert_type`, or in the brackets of a class or a form
from `typing`, but not of an enum. Those go by scope and imports alone, and
are reported at the whole string.
Only strings that hold a word that could lead to a banned name are looked at, which keeps this fast.

## 31. One run uses one settings file, and says which when that is not obvious

**Why:** `guardlint check project` from outside the project used to ignore its settings. Paths
outside the current folder's project now bring their own. Inside it, the project's settings still
hold everywhere, even for a folder with its own: otherwise pre-commit would judge a file by which
other files changed with it. For the same reason, paths that need different settings are an
error. guardlint names the settings that a named path has and that are not used.
**To change:** easy.

## 32. An exception above a statement covers the statement, but not a body

**Why:** formatters split long statements, and the exception should not stop working. Covering the
body of a function or class would hide findings that nobody looked at.
**To change:** easy.

## 33. Code that is nested too deeply is not parsed

**Why:** the parser, ty and the rules all need more stack for each level, and Rust can't recover when
it runs out, so one such file stopped the whole run. Operators and brackets inside each other are
now counted first, and beyond 10,000 or 1,000 the file is reported. Python 3.13 can't compile such
code either, and 3.14 gives up at a few times more. What is only long, such as `a or b or c`, does
not count. Threads get 64 MB of stack, which is only used when needed. The check takes 6 to 8% of
the processor time of a run. It is only this little because most files hold too few brackets,
blocks and operators, which a quick look shows.
After an error, the parser can go back and read code as text or text as code, mostly around an
f-string that is never closed, and in a notebook it can find a command. Only the parser knows where,
so a file with enough code after such a place is parsed once more, and what the parser read is
counted. That is slow, so it is not done for f-strings that are plainly right. In their
braces, those have no line breaks, other f-strings, quotes of their own kind or brackets that don't
match, and no strings with braces or backslashes. The parser gets more stack when it needs it (its
option `stacker`, as in Ruff).
A long string that can be a type is counted as code too, if it is valid code. ty reads such a string
even where its closing quote is missing.
**What this still misses:** a long string that stands where a type goes and is not valid code. A few
kinds of broken code nest more deeply for the parser than is counted. No common mistake does that
thousands of times.
**What this gets wrong:** a value in quotes can look like a type in a call, in a list or after
`x: str =`. If it holds a formula that is over the limits, the file is not read.
**To change:** easy.

## 34. What is left out is kept as narrow as possible

**Why:** skipping too much is a silent miss, and skipping too little shows up as a finding. So `*`
in `exclude` and `allow-in` no longer crosses folders, and an exception above several comments
covers only the first: before, a TODO added below it later would have passed. One at the end of a
long string no longer covers other code on the string's first line.
**To change:** easy before the first release, hard after.

## 35. Two findings that look like false alarms stay

**Why:** `return lambda: error` in an `except` is still a silent fallback, because Python deletes
`error` when the handler ends, so calling that function fails. A lambda given to a call, or with
`error=error`, does use it. And after `global print; print = len`, a later `print(2)` is still
reported, because ty gives every use in the file the new meaning. Believing it would miss the uses
before the assignment.
**To change:** easy for the first, hard for the second.

## 36. Releases are tried on TestPyPI first, as `.devN` versions

**Why:** a version can be uploaded only once, so a trial must not use up a real one. The number
comes from the run, so the version and changelog in the repository stay as they are and CI's
check of them still holds. The workflow proves who it is to TestPyPI (trusted publishing), so there
is no token to store or leak. It starts by hand, because uploads are public. CI and the trial build
wheels with the same steps, in `package.yml`.
**To change:** easy.

## 37. A script of our own collects the third-party licences

**Why:** `cargo-about` is the usual tool, but the crates of Ruff and ty are published
without a licence file, and each would need its own entry with a checksum. It also leaves out
the standard library and what is copied inside a crate, such as typeshed. The script copies the
texts word for word, and stops when a crate has none. The file is committed, so that installing
from a checkout includes it and a new licence shows up in review.
**To change:** easy.

## 38. Tests are grouped by the part of guardlint they are about

**Why:** all the tests of the command were in one file of 3,783 lines, in the order they were
written. Now `crates/guardlint/tests/check/` has a file for each thing a user would name: bans,
types in quotes, patterns, the built-in rules, Python plugins, exceptions, the record of old
violations, settings, files and output. A source module is a worse guide, because most of these tests run through
nearly all of them. The files are modules of one test program, so the build links it once and
the helpers are shared. Unit tests stay in the file they test until they get in the way of
reading it: those of `pattern.rs` were a third of the file, so they are in `pattern/tests.rs`.
**To change:** easy.

## 39. Each wheel is run on the kind of machine it is for

**Why:** `pip install` failed where there was no wheel, because there was no source package until
decision 56. There are now wheels for Linux and Alpine on x86-64 and ARM, macOS on Intel and ARM, and
Windows on x86-64. GitHub has a machine of each kind for public repositories, so every wheel is
tested on the processor it is for, and all but the one for Intel Macs are built there too (decision 71).
The Alpine wheels are built and tested in containers.
The trial release does not install those from TestPyPI.
**On Alpine, memory comes from `mimalloc`:** with the allocator of its C library, checking 327 files
took 1.9 s instead of 0.45 s. With `mimalloc` it takes 0.4 s. All systems use it now (decision 49).
**What has no wheel:** Windows on ARM, and Linux older than glibc 2.17 or musl 1.2.
**To change:** easy. Each system is a line in `package.yml`.

## 40. Rules whose findings seldom lead to a change are off by default

**Why:** the owner chose this for `max-instance-attributes`, `no-dict-access` and `no-unfinished`,
after a trial on three projects where 4 of their 26 findings were worth a change. Findings that
are nearly always excepted teach people and agents to except without looking. Two of the rules
had few findings there: 3 and 6. The earlier review in [evaluation.md](evaluation.md) judged
`no-unfinished` useful on mature libraries. It is on again, with fewer words, since decision 66.
The rules still report every match when they are on. guardlint turns them on for its own code.
Looking up one name, such as `vars(x)["name"]`, has since moved from `no-dict-access` to `no-dynamic-access`: it
does the same as `getattr`, so leaving it out was a way around that rule.
**To change:** easy: remove `off_by_default` from the rule.

## 41. Rules in Python share each file, and get the project in parts

**Why:** each rule used to get its own copy of every file and parse it again, so ten rules took
10.6 s on Django. Now a file is parsed once for all of them. That takes 5 s, mostly for the
rules' own work. The syntax trees of a large project would not all fit in memory, so the rules
check 8 MB of source at a time.
**What it costs:** the rule that uses `file.tree` first pays for the parsing within its time limit,
and a rule that changes the tree changes it for the others.
**Also:** each folder of rules is a package of its own, so two folders can both have a
`_helpers.py`.
**To change:** easy, but rules may come to rely on relative imports.

## 42. A version tag starts a release, and a person approves the upload

**Why:** a version on PyPI can't be replaced, only hidden. So the tag runs all of CI first, and the
packages uploaded are the ones CI built and installed. The approval is a setting of the `pypi`
environment. GitHub creates an environment that is missing without any protection, so the workflow
checks for the approval first and stops without it.
**What is pinned:** every action that runs before the upload, by commit, because any job of the run
can replace the packages. So is maturin. Release builds don't use the compiler cache. The images
that the Linux packages are built in are not pinned.
**To change:** easy.

## 43. CI builds its packages with less optimization than a release

**Why:** the packages were nearly all of CI's 7 to 17 minutes. Link-time optimization repeats
work on ty and Ruff in every build, up to six minutes on an Intel Mac, and no cache can help. So
CI builds with the `ci` profile, which leaves it out and optimizes the rest lightly. Releases and
trial releases get all of it: link-time optimization alone took a check of 5,282 files from 6.0 s
to 5.5 s.
**What this can miss:** a fault that only full optimization causes shows up in a trial or at the
version tag, not in the pull request. The tag still builds, installs and runs every package
before anything is uploaded.
**The tests get more optimization, not less:** they start guardlint again and again, and an
unoptimized ty made that slow. Light optimization halves their time. Only CI does this, because it
makes the first build slower.
**When it is still slow:** the first run after an upgrade of Rust finds no cache, and after an
upgrade of Ruff's and ty's libraries it finds little that it can use. That took 8 minutes.
**To change:** easy: `PROFILE` in `package.yml`, `profile.ci` in `Cargo.toml`, and the test job in
`ci.yml`.

## 44. What can hardly be the target is not reported as possible

**Why:** decision 7 reports a banned name on any object with no known type. On changedetection.io
0.71.5 without its tests, a ban on `requests.get` and `requests.Session.get` gave 3,756 findings for two real uses, and
nobody can assess that many. Now a ban leaves out two kinds, unless it sets `unknown = "report"`:

- **A function of a module.** `thing.dumps()` is `json.dumps` only if somebody passed the module around.
- **An awaited call, when what the target returns is known and can't be awaited.** The same goes for
  `async with`, and for `async for` as a statement.

Several names of one ban in one place are one finding. As text, only the first 20 possible findings of
a rule are printed, with the number of the others. They still count, and JSON has them all.
**What this misses:** `json = load("json")` followed by `json.dumps()`, and a wrapper that makes an
ordinary method awaitable without type hints. A result with an unknown base class, or that is just an
`object`, counts as one that may be awaited.
**What it does not solve:** 1,877 possible findings are left there, all for `requests.Session.get`. Only
`unknown = "ignore"` helps with a name as common as `get`, so the documentation and the output say so.
Leaving them out by default would hide real uses: in Datasette, about half of the possible ones were.
**To change:** easy.

## 45. The hook for coding agents is a command of its own

**Why:** Claude Code shows an agent what a hook found only with exit code 2 and on standard error.
`check` exits with 1 and prints to standard output, which pre-commit and CI rely on. `guardlint hook`
reads which file was edited, so no script around it is needed and it works on Windows. When it can't run
it exits with 1, which tells the person: an agent can't always repair the settings, and
should not be stopped by them.
**What this misses:** a rule about an edit's effect on other files. CI checks the whole project.
**To change:** easy. Other agents have other formats, and can get an option.

## 46. An exception and a recorded violation survive a formatter

**Why:** `ruff format` moved exceptions to the closing bracket, where they no longer worked, and made a
third of the recorded violations in six packages of the standard library new.

- An exception behind a closing bracket covers the lines from where that bracket opened. It may cover
  another finding between them, as an exception above the statement does.
- Recorded code is compared without white space, round brackets, backslashes, a comma before a closing
  bracket, and the kind of quotes. The record still holds the code as it was written, so people can read
  it. With every rule on, 3 of 736 violations in those packages came back after formatting.
- What opens a block is recorded as a whole, since a formatter may put brackets around a condition. This
  and code over 200 characters are recorded differently from 0.1.0. In ten packages, 855 of 7,124
  violations recorded by 0.1.0 counted as new, most of them in the headers of functions. Reading both
  forms was the alternative. It is not worth its code, because 0.1.0 was a few hours old.

**What this misses:** swapping a violation for another one that differs only in those characters.
And `if x: f()` on one line: a formatter splits it in two, and moves the comment to the second one.

**What still changes a record,** besides splitting such a line, or two statements with a `;` between them:

- `'a' 'b'` joined to `"ab"`, and a dropped `u` before a string;
- a number or an escape in a string written in another way, such as `0XFF`, `1E5`, `1.` and `"\xAB"`;
- a dropped `;` at the end of a line, and brackets put around the comma in `a, = f()`;
- a comment that ends up beside other code, for a violation in that comment.

With every rule on, `ruff format` made 314 of 31,691 violations (1.0%) new, in the standard library and the packages installed beside it.
Most were lines split in two and moved comments. 18 were joined strings, a `u` and numbers, and none was a final `;`.

These stay, because the record has only the text of the code, and existing records must keep matching:

- Code over 200 characters is a hash of the comparison above, so any other comparison would lose it.
- In shorter code, that comparison has dropped the round brackets. Joining what looks like two strings would then make `x("a")("b")`
  and `x("ab")` the same, and `0XFF` could be the end of a name. Reading the code as it was written instead does not
  help everywhere: a line of a docstring is recorded alone, and nothing says that it is text and not code. There, `1E5` and `1e5`
  or a `;` more or less can be two violations, and one could hide behind the record of the other.

So the guide says to format first and record afterwards.

**To change:** the comparison is easy to change, and what is recorded is hard, because records are kept.

## 47. Rules about newer Python are a group that is off, and follow the project's Python

**Why:** the owner asked for a lint against old-style generics, and for lints like it to be optional.
They are in the plugin `modern`, so one selector turns them all on. A rule says in `needs_python` which
Python its replacement needs. On a project that supports an older one it does not run, because following
it would break the project. That is said in one line for all of them, so that no rule is silently off.
**Which generics:** `no-old-generics` reports the declaration of a type variable, not its uses. Without
declarations there is no old style left, and one finding covers one change. Ruff 0.17.8 has `UP046` and
`UP047` for the uses, but these skip methods, classes that are generic only through a base class such as
`class Names(Box[T])`, and protocols. In eight packages, such as pydantic and SQLAlchemy, with 977
declarations, they reported none of 536 generic methods and none of 259 such classes. The fix also leaves
the declaration behind. `no-old-generics` found every declaration. Pyrefly 1.5.3 has no rule for this.
**What it leaves to Ruff:** `typing.List` (`UP006`) and `TypeAlias` (`UP040`), which it finds except
in quotes.
**What this misses:** `V = TypeVar` followed by `V("T")`, and a type variable imported
from a package that is not checked. `X = list[int]`, an alias without `TypeAlias`, looks like any other assignment. A `pyproject.toml` further down in a
monorepo is not read for its version, and neither is Poetry's own `python` setting.
**To change:** easy.

## 48. When CI fails on main, Claude proposes a fix but can't apply it

**Why:** the owner asked for an agent that looks into it and proposes a solution. The repository is
public, so what can start the agent and what it can reach matter more than its convenience.
**Who can start it:** only a push to main whose CI failed. Pull requests, forks, issues and comments
can't, and Claude reads none of them.
**What it can reach:** Claude runs in a job that can only read the repository, and its commands run
in a sandbox without the credential. No later step of that job uses a secret, because those
commands can replace programs that it runs. A second job, which has no Claude credential and never
runs the fix, opens the issue and the pull request, which a person reads before merging.
**What it can cost:** see the limits in [CONTRIBUTING.md](../CONTRIBUTING.md). It takes only a
subscription token, not an API key, so runs count towards a plan's limits instead of an API bill.
**Why not Claude's own GitHub action:** it would do the same here, with a GitHub App and many more
settings to get right. One command with the version pinned can also be tried outside GitHub.
**What is not done:** failed jobs are not run again first. That would hide failures that come and go.
**To change:** easy: the limits and the model are in `main-failure.yml`.

## 49. guardlint asks ty only where the syntax can't rule a finding out

**Why:** half the time went into working out the scopes of whole files, mostly to learn that
`getattr` is still the builtin, or that an import does not lead to anything banned. Now guardlint
first looks at the syntax:

- A name that nothing in the file binds is the builtin, so no scopes are needed.
- An import can only lead to a banned name if the files on the way import it. Their text tells,
  and only those that may do so are parsed.
- A file that has none of the wording of a rule about comments is not searched comment by comment.

Each of these may say "maybe" too often, which costs time, but must never say "no" wrongly. That
would lose a finding or, for a name that the file binds, report one that is not there. When the
syntax can't tell, as with a star import, ty is asked as before.
**Also:** `mimalloc` hands out memory on every system, and the database of ty is not taken apart
before the program ends.
**Result:** 5,282 files took 2.0 s instead of 4.0 s, and the standard library 0.24 s instead of
0.49 s, on four cores. With all rules on and 25 more names banned, all 163,738 findings were the
same as before, but that saves only a fifth to a third of the time.
**To change:** easy: each check is a function that can be left out: `names_that_may_be_bound` and
`may_lead_to_target` in `guardlint_core`, and `anywhere` in the comments plugin.

## 50. A rule in Python names the classes it looks for, and a file rule can have uses

**Why:** a rule could only compare the text of a type, which missed unions and subclasses and matched
other classes with the same name. Handing over the full names of all parents was the alternative. It
fails without a word when a rule names a class by where it is imported from, such as
`sqlalchemy.orm.Session`, instead of where it is defined. Names in `classes` are resolved like those
of a ban, so either works, a misspelt one is an error, and only rules that ask cost time.

A file rule with `uses` is called for every file, also without a use. "Every view needs this
decorator" is about files that lack it, and skipping them would hide what the rule is for. A tree is
only made when a rule asks for it.
**What this misses:** classes inside containers, the bound of a type variable, and what a type that is
not known may be. A rule can't see that a class inherits from another one indirectly.
**To change:** hard once people have written plugins.

## 51. The rules in `modern` leave out what Ruff and Pyrefly have, and go by the stubs for what is there

**Why:** the owner chose all fifteen from the list in [#128](https://github.com/robbietuk/guardlint/issues/128),
which has what Ruff 0.17.8 and Pyrefly 1.5.3 reported on an example of each.
**Which Python has what:** `no-import-fallback` may only report an import that can't fail, on any version from the
project's oldest to the newest. It reads that from the stubs of the standard library that ty brings, so there is no
list of our own to keep up to date. Those stubs no longer say what came after 3.9, so the rule needs 3.10. It does
need a list of what a Python may lack although the stubs have it: `readline`, what needs `ssl`, and what
came with a security fix, such as `tarfile.data_filter` in 3.11.4. To check that list, every name in the
stubs was tried on real versions of Python on Linux.
**What is left out on purpose:** findings where the newer way would not do the same, as far as guardlint can
tell: a kept value that is reset or that a base class fills in, `return_exceptions=True`, a `Counter`, and a helper that warns about others. This is stricter than
[decision 7](#7-rules-are-simple-and-complete-and-judging-them-is-a-separate-step), because the advice
would be wrong, not only unwanted.
**Tried on:** 16 popular packages, such as Django, Pydantic and Poetry, as if they needed only the newest
Python. Most support older versions, so this tested what the rules match, not how useful they are. Two
misses came up and were fixed: a loop from a method, and a dictionary with `None` as its default.
**What this misses:** a fallback for a name that ty's stubs don't have, a backport that is not on the
list, `contextlib.suppress(ImportError)`, a value kept with `hasattr`, `warnings.warn(DeprecationWarning("..."))`, and warnings with
a category of the project's own.

## 52. Code for every operating system is checked, wherever guardlint runs

**Why:** ty gave code for other systems no type. A ban on a method missed it with `unknown = "ignore"`,
and the same commit could pass on a Mac and fail in CI. Now `sys.platform` can be anything.
**What this misses:** the same for `sys.version_info`. Code for another Python version than the project's
still has no types, and what it finds is only possible.
**To change:** easy.

## 53. A rule can refuse exceptions, and rules in Python can be left out

**Why:** an exception passes with any reason of four letters, and an agent can write one. guardlint can't know who
wrote a comment, but a project can protect its settings. So `inline-exceptions = false` leaves only
those. It is off by default, because most rules are meant to be judged by whoever is there.
**Rules in Python** are code of the project, and only reading their names runs it. `--no-python-plugins` leaves
them out with a warning, so that such a run can't look complete. `baseline` does not have it, because it
would drop their records. guardlint doesn't ask before it runs them, since pre-commit and CI can't answer.
**Programs that git's settings name** are treated the same, because git starts them as whoever runs it. In a project
that may run its rules they stay on, or files in Git LFS would all count as changed. Only the hook keeps them off in the
other worktrees of the agent's project.
**To change:** easy.

## 54. The project's own typed rules come first, and Ruff could make guardlint unnecessary

**Why:** the review of 0.1.0 compared guardlint with Semgrep and ast-grep
([#109](https://github.com/robbietuk/guardlint/issues/109)). guardlint was ahead where a type comes from another
file and the code has type hints. Without hints, a pattern of a few lines did better. So the README says who
guardlint is for and when to choose another tool, and work on rules of a project's own goes before more
built-in ones.
**What would change the project:** Ruff getting custom rules that can use types. Then guardlint should offer a way
to move its rules there and stop adding features. Built-in rules that Ruff or a type checker takes over can go.
**To change:** easy.

## 55. `check --since` compares the findings of two versions

**Why:** filtering by changed line is simpler, but misses what a change causes on a line it did not
touch, such as a call that now returns a banned type. So the old version is checked too, and compared
as recorded violations are.

- **The old version is never checked out.** It is the files on disk, with what git had stored in place of those
  that changed. It therefore uses the same environment and the same generated files that git ignores, and
  nothing is written to the project or its repository.
- **It starts where the branch left the given commit,** as a pull request on GitHub does. Otherwise a
  finding that somebody fixed on `main` meanwhile would look new.
- **Today's settings and rules hold for both.** A project can then add a rule without recording old
  violations first.
- **Only files with findings are read again,** so a clean run takes no longer. On a project of 78
  files with about 120 findings, `--since` took 0.4 s instead of 0.15 s.
- **A commit that is missing is an error** that says what to fetch, since CI often clones only the latest one.
- **`exceptions --since` compares what the exceptions silence** in the same way. The lines around a comment would not do: an exception
  for a whole file would be new whenever the first import changes. Another reason for the same code is not new.

**Checked:** for 24 pairs of commits of that project, with every rule on, the result was the same as
recording the old version's violations and checking the new version against them.
**What this misses:** weaker settings, what a changed submodule causes elsewhere, and an old finding that is swapped for one with the same
rule, function and code.
**To change:** easy.

## 56. PyPI gets a source package too

**Why:** decision 17 left it out, because "no matching version" is clearer than a long build that breaks.
Now all common systems have a wheel, so only people without one ever build it: on Windows on ARM, or
on another processor, such as RISC-V. For them it is this or nothing, though none of these systems is
tested. The owner asked for it on 25 December 2026.

- **CI builds guardlint from it** in every run, with the quick profile, and checks this repository with
  the result. So a file missing from the package shows before a release.
- **It is not built from PyPI after a release**, because that takes minutes and the same file was tested.

**What this costs:** without a wheel, pip now builds for minutes. It stops if Rust is too old or there is no C
compiler. If there is no Rust at all, maturin may download it into the user's cache.
**To change:** easy, for the next version.

## 57. Messages rule out the workarounds too

**Why:** told only what to do instead of `getattr`, an agent went from a loop over names to one `getattr` for each name,
and then to `lambda: module.name` on a `module` typed as `Any`. Nothing was reported any more, and the
type checker still could not check the names. The owner asked for messages that lead away from this.

- **The rule still reports the same.** Finding every such workaround would need rules that guess.
  Saying that they are no fix costs nothing.
- **Every built-in message was read again.** All of them said what to do instead. Outside `modern`, most
  now also name the easy ways around them, after the better way. The rules in `modern` name one exact replacement each, so they
  stayed as they were.
- **The text after all findings says it for every rule,** so a project's own bans have it as well. The JSON
  and GitHub formats only have the message of each rule.
- **An empty `message` is an error.** A rule in Python may still leave `help` empty,
  because it writes the message of each finding itself.

**What this misses:** whether agents now do better has not been measured.
**To change:** easy.

## 58. After a shell command, the hook asks git what changed

**Why:** in a trial, all eight agents changed files with shell commands, and two never used the edit tools, so
the hook never ran for them. A command doesn't say which files it changed, and guessing that from its text would miss most
scripts.

- **Only what changed since the hook last looked is checked**, going by what is in each file. Otherwise every `ls` would
  repeat the same findings. An edit counts as looked at too, but is always answered itself.
- **The record is in git's own folder**, one for each worktree. There it can't be committed, and needs no line in
  `.gitignore`. It is not per session: a new agent doesn't hear again what the last one ignored, but the
  commit does. If the record can't be opened, that is an error for the person, since the agent would hear the same after every command.
- **A problem with some files doesn't hide findings in others.** The agent gets the findings, and the files with the problem are
  looked at again after the next command.
- **Two hooks at once wait for each other**, so that a finding is said once.
- **With two agents in one checkout, the one whose hook runs first hears it,** and the author of the change may hear nothing. A
  record for each session would not cure that. Subagents have the `session_id` of the agent that started them, so it would have to be one for each
  agent. A new agent would then hear about everything that nobody committed yet, or start from what others were told and still miss its own first change.
  After that, each agent would hear about the unfinished work of all the others, and might "fix" it. Agents that were
  each started in a worktree of their own don't have the problem, because each worktree has its own record. A subagent in a worktree, or an agent that moved
  into one, or is in a worktree session of the desktop app, can still take what changed in the folder that `CLAUDE_PROJECT_DIR` names, because the hook looks there too.
- **It also looks in the folder that `cwd` in its input names.** In a worktree session of Claude's desktop app, the hook runs in the main
  checkout and only `cwd` names the worktree. That folder is no more trusted than any other where the agent may be now. If it makes no sense, it is left out.
- **Rules in Python run only for the project that the agent was started in.** They are code, and editing a file is not a choice to run what
  another project brings. Its bans and patterns still run. The same project in another worktree counts as its own, if the
  repository that the agent was started in lists that worktree and git finds the same history from there. Otherwise, asking git whether both are in one repository is not enough: an
  unpacked archive has no repository of its own. So a project below a starting folder without settings loses its Python rules in the hook, and so does every
  project when `CLAUDE_PROJECT_DIR` is missing. The folder where the agent is now may be anywhere.
- **Checking when the agent wants to finish** was the alternative. It needs no record, but the findings come late,
  and an agent that doesn't fix them must not be kept going for ever.

**Checked:** with Claude Code 2.1.358, a command that failed after changing a file and one that succeeded both showed the
agent the finding, and `ls` between them showed nothing. In a repository with 10,000 files, a command that changes nothing
costs about 0.13 seconds, nearly all of it for `git status`.
**What this misses:** a change that the same command commits, ignored files, notebooks, and submodules that the agent is not in. It also reports what the person,
another agent or a merge changed and nobody committed yet, because git can't tell who did it.
**To change:** easy.

## 59. Rules from what agents got wrong, even when no error is hidden

**Why:** the first rules came from known code smells. In a trial, the serious mistakes of agents were of other
kinds, and guardlint said nothing about them. The owner asked for rules from what agents really do, with
messages that lead to something better.

- **A plugin of its own, `guesses`,** holds what the code states as a fact without knowing it: that an import worked, why
  something failed, how large a missing value is. The helper that hides errors belongs with `exceptions`.
- **They leave out code where the mistake can't happen.** `Path(module.__file__)` raises for `None`, and so do
  `module.__file__.lower()`, `module.__file__[:-3]` and `+`, so nothing goes on as if the import had worked. A helper that raises in the end, such as one that tries three times, hides nothing. An `assert` about an error's text is a test. `def f(width=None)` says that the caller may leave
  it out, not that something is unknown.
- **`no-number-for-unknown` is off by default.** It had 57 findings in six packages, and many are fine, such as `width or 80`.
- **`no-error-hiding-helper` looks in one file.** Following imports to the body of a function needs more from the core.
- **Two rules are only for copying,** in [Adding a lint](adding-lints.md#lints-to-copy), because they ask a question more than they find a mistake.

**What this misses:** most of the serious mistakes in that trial. Seven of 17 were code that looks fine and
behaves wrongly, which needs a test. [Evaluation](evaluation.md#rules-from-mistakes-that-agents-made) has the numbers.
**To change:** easy.

## 60. Rules from habits that became common, and a plugin for tests

**Why:** the owner asked for more lints against what agents tend to do, with messages that lead to something better. The mistakes
of one trial are few, so this time habits were counted in recent packages and in packages from before coding agents.
[The notes](research/agent-habits/README.md) have all that were tried.

- **A plugin `tests`.** Five of the nine are about tests that pass whatever the code does. An agent that reads "all tests passed" believes them.
- **On by default if most findings that were read should change.** Of the three rules with many findings, 20 each were read, and of the other three all 34.
  `no-get-chain` is off because settings files are read that way.
  `no-discarded-argument` is off because Google's Python style guide recommends `del` for an unused argument, and because many
  findings are in methods, where a base class may decide the arguments. `no-existence-test` is off because "not `None`" is sometimes the whole answer.
- **`x in (1, 2)` counts as either-or,** because Ruff's `PLR1714` suggests a set, `x in {1, 2}`, for `x == 1 or x == 2`.
- **What a loop sets, and what the test is given, is left out.** "Each item is a or b" is a rule about the items, not a doubt about the answer.
- **`no-error-as-result` leaves out functions with a decorator,** except those from the standard library that only wrap, such as `staticmethod`. A web framework calls them and says how to answer. Methods that a framework calls
  without a decorator are still reported, and need an exception or `only-in`.
- **`no-skip-on-error` is only about catching everything.** `except OSError` around making a symbolic link is how to find out that the system has none.

**What this misses:** whether agents write better tests after reading the messages has not been measured.
**To change:** easy.

## 61. Pull requests are tested on Linux, and main and releases everywhere

**Why:** the owner asked for it. A pull request used to start 16 jobs, and on 27 December 2026 some of them waited more than four minutes
for a machine and then ran for one to three. In the seven failed runs of CI until then, the tests failed on one system
alone in four, on two branches.

- **A pull request** runs every test on Linux, and builds and installs the Linux package and the source package.
- **Main, a release and a run started by hand** run every test on Linux, macOS and Windows, and build all seven wheels.
- **Main no longer cancels** the run of an older commit, so it is clear which one broke something.

**What this misses:** a mistake that only shows on macOS or Windows reaches main first. The *Main is failing* workflow then
opens an issue, and nothing is released, because a release runs everything again. For a change that could behave differently
there, start CI by hand on the branch before merging.
**To change:** easy.

## 62. Hidden files are checked once git tracks them

**Why:** pre-commit names every changed Python file, hidden ones too, but a run on the whole project left them out. So their old violations
failed a commit and could not be recorded, and CI never saw them. Tracking them says that they are the project's own, as for files
that `.gitignore` lists. What git does not track, such as `.tox`, mostly belongs to tools.
**Instead of** skipping hidden files that are named. That would also make both agree, but nothing would check the scripts in `.github`.
**To change:** easy.

## 63. A folder of Python rules includes the folders inside it

**Why:** `paths = ["lint"]` looked at one level only, so a rule in `lint/api` never ran, and nothing said so. A file without a rule is
probably a forgotten `@rule`, so it is an error when `paths` names it. In a folder it can also be a helper, so it
is a warning, and a name that starts with `_` says that it is one.
A file in a folder inside is loaded as a part of the folder that `paths` names, so it can use helpers from above, and a rule that a
file further up imports from it runs once.
**What this can break:** tests or examples kept in a folder of rules are loaded now, and so is the `__init__.py` of a subfolder with rules. Start the name of
a folder without rules with `_`.
**To change:** easy.

## 64. The hook sees the project as `guardlint check` does

**Why:** Claude Code can work in a worktree in `.claude/worktrees`, and still names the folder where the session started. The hook then used the
settings and the record of that folder, so `include` and `only-in` matched nothing, and it said nothing about any file. It also told the
agent about files that a run on the project skips, such as throwaway scripts in a folder that git ignores.

- **A repository inside the project uses its own settings,** as pre-commit does there. That covers worktrees, clones and submodules. One without
  settings follows those around it, as before.
- **The settings file is named,** because an agent must not repair `src/a.py` in the wrong folder.
- **`--config` chooses the settings of the agent's own project only,** since the same command hears about files of others. In another worktree
  it means the file at the same place there, and it is an error if that is missing, as it is for `check`. It is no permission to run Python from elsewhere: rules
  in Python run only if the file is in the agent's project and in the same repository.
- **Ignored files and untracked hidden files are left out.** A folder that `include` names is taken as it is, as in a run. They are not remembered, so the hook looks at them once git tracks them.

**What this misses:** a new script in `.github`, until `git add`. pre-commit checks it then.
**To change:** easy.

## 65. The hook lists only the first findings, after how to fix them

**Why:** 5,000 banned calls in one file gave the agent 294,183 bytes, with the advice at the end. Claude Code cuts a hook's output
above 10,000 characters to a preview of the first 2,000. Its [documentation](https://code.claude.com/docs/en/hooks) says that about standard output
and the texts in JSON, and names no limit for standard error, which the hook uses. We take the same one, because the agent's attention is
limited anyway.

- **At most 20 findings of each rule,** counted apart for certain and possible ones, as decision 44 does for possible ones. When that is over
  8,000 bytes, there are fewer of each rule, but at least one. The rest is left for warnings. Long help texts don't count against the
  first 2,000 bytes of further findings.
- **The total, the number left out and the advice come first,** so they survive when something cuts the text.
- **They are spread over the files,** and files with findings that are left out are named. When those are too many, the command names the
  folder that they are in, because after a command the agent doesn't know which files changed.
- **Files with findings that were left out still count as looked at.** Otherwise the agent would hear about them after every
  command until all are fixed, also when it has a reason not to.
- **It gives the command that lists them all.** That leaves out rules in Python if the hook did, because the agent must not run the code of
  a project that nobody has chosen to run.

**What this misses:** with a hundred rules or long help texts, one finding of each can still be too long. An agent that doesn't run the command
hears nothing more about what was left out until the file changes. pre-commit and CI still report it.
**To change:** easy: `FOR_AGENT` and `AGENT_READS` in `output.rs`.

## 66. The rule against unfinished work is on, for clear wording only

**Why:** agents leave a `TODO` or "for now" behind and then say that the task is done. The owner chose to turn `no-unfinished` on again, without the
words that often mean something else, such as "stubbed", "temporary" and "placeholder". A phrase stayed when at least about nine in ten of its
uses in real code meant unfinished work: [the numbers](evaluation.md#wording-that-means-unfinished-work). "Temporary fix" is in, because
there the word has only one meaning.
**Why not leave it to Ruff:** its `FIX` rules find `TODO`, `FIXME`, `XXX` and `HACK` at the start of a comment. They don't read docstrings or the
middle of a comment, and know no phrases, which are what is left when an agent avoids the word `TODO`. `TD` is about how a `TODO` is written.
Both are off until a project selects them. The four words are repeated here so that the rule works without that, and because
guardlint asks for a reason, or a link to an issue, on the line. A project that uses `FIX` can allow the words here.
**What this breaks:** projects get new findings. In a project that had the rule on, exceptions for the dropped words are unused, which fails until
they are removed, as after any change that finds less. Phrases with those words in `allow` are still accepted, though they do nothing:
settings that worked must not stop a run.
**What this misses:** "# Placeholder." above an empty function. A `[[text]]` rule can ban the word where it is not normal. Also "hack" and "xxx" in
lower case, `todo:` in a docstring, which is mostly a parameter, and "todo" with only a word behind it, as in "# todo fix this". That is also how
"# todo items are sorted" starts, and "todo" means "all" in Spanish and Portuguese. Ruff's `FIX` finds the ones that start a comment.
**What it reports wrongly:** `XXX` that stands for letters or digits, as in `chatcmpl-XXX`, "# Todo" as a title, "# Todo: el texto",
code in a comment about a variable of that name, as in `# todo: list[str] = []` and `# todo(item)`, and "for now-deprecated".
**To change:** easy. It is one pattern.

## 67. A reason in another comment does not count as an exception

**Why:** the owner decided it on 28 December 2026. Code sometimes says already why it is right, in a comment above or after a
`noqa`, and guardlint still asks for the reason in its own form. But only an exception names the rule, is listed by
`guardlint exceptions`, and is reported when it is no longer needed. The guide shows
[how to write the reason once](configuration.md#when-a-comment-already-gives-the-reason).
**Instead of:**

- accepting the comment above a `type: ignore`. guardlint can't tell whether it is about the ignore.
- accepting the reason after `noqa: BLE001` or `S110` for `no-swallowed-errors` and `no-silent-fallback`. It answers the same
  question, but the rules would then miss matches that nothing lists.

## 68. Releases on GitHub carry the programs from the wheels

**Why:** machines without pip, and tools such as mise, need a plain download. The wheels already hold a program for each system,
tested on it, so the last job of a release takes it out of each instead of compiling again. `.github/pack_programs.py` does that, and CI
runs it on every package that it builds.

- **It comes after everything else,** so a failure there leaves PyPI and the release's notes as they are. Running the job again replaces the files with the same ones.
- **The names have the system as Rust spells it, and no version.** mise and ubi recognise that, and a link to the newest release stays the same.
- **GitHub signs where the files were built.** `gh attestation verify FILE --repo robbietuk/guardlint` checks it.

**What this misses:** the programs are not signed for macOS, which takes a paid Apple developer account.
**To change:** easy, but other projects may rely on the names.

## 69. `Any` and `object` are banned by two rules, both off by default

**Why:** the owner approved a ban on both on 28 December 2026. `Any` switches checking off, and `object` accepts everything, so both let code avoid
saying what a value is. Neither Ruff nor Pyrefly finds `object`, and a plain ban on the name also reports `object()`.

- **Two rules, not one.** `no-any` has users, settings and records already, and a project may want only one of them. `no-any` stays although Pyrefly's
  `explicit-any` finds the same, so that a ban on both does not depend on another tool.
- **Off by default.** Of 31 findings of `no-object` that were read, 23 were right as they are: see [how well it works](evaluation.md#banning-object-as-a-type).
- **Only the `other` of `__eq__` and `__ne__` is left out,** because `object` itself has it like that and type checkers want the same. In other places where
  `object` may be right, such as `__contains__` or a `TypeGuard`, a narrower type is often possible, so they need an exception with a reason.
- **`*args: object` counts,** also when it is only passed on: a `ParamSpec` says what is passed.
- **`no-any` no longer suggests `object`.** That led straight from one ban into the other.

**What this misses:** the bare `Alias = object`, which could be a value.
**To change:** easy.

## 70. The GitHub Action installs the version in the `Cargo.toml` beside it

**Why:** a release's tag has to be the version in its `Cargo.toml`, or the release stops. So the file always says which
version belongs to the action, also at a commit id, which is the safest way to name an action. Releasing needs no extra step.
**Instead of** reading the tag that the workflow names, which says nothing at a branch or a commit id, or a setting for the version,
which could disagree with the tag.

- **Everything is checked unless `since` is given,** because a change in one file can affect another.
- **`since: auto` fails for events that it does not know.** `pull_request_target` is one: it checks out the main branch, so
  nothing would be new, and the check would always pass. For a pushed tag it checks everything, for the same reason.
- **It uses no other actions and gets no token,** so there is nothing else to trust or keep up to date. It installs with the
  runner's Python, in a folder of its own.

**What this misses:** at a branch, the action is mostly newer than the guardlint that it installs. Between the change of the
version and the upload to PyPI, it fails there.
**To change:** easy, except the names of the settings.

## 71. An ARM Mac builds the wheel for Intel Macs, and an Intel one tests it

**Why:** the Intel Mac took 12 to 17 minutes in each of the first four releases, and the next slowest package, mostly Windows, 6 to 9. In a trial
with a release's settings and no cache, an ARM Mac built the same wheel in 7 minutes and an Intel one tested it in half a minute.
Both ways, the wheel is for macOS 10.12 and newer.

- **The test is a job of its own,** which gets the wheel that was built and does what the other jobs do with theirs. Nothing is published unless it passes.
- **It waits for all wheels,** although it needs only one, because one list of systems is easier to follow. That costs up to a minute or two.

**What is slowest now:** Windows, and sometimes the ARM Macs.
**To change:** easy: the `macos-x86_64` line and the `macos-intel` job in `package.yml`.

## 72. A wording counts as a note about an edit only if it nearly always is one

**Why:** `no-change-notes` is on by default, so each new wording gives every project new findings. "Fixed:", "New:", "Formerly", "Originally,"
and "this now returns" were added because at most about one in five in real code was about something else:
[the numbers](evaluation.md#wording-that-narrates-an-edit). The older words were not measured again.
**What this misses:** "Fix: ...", which can also be something to do or advice, and "We now use a cache", which reads like a step of a calculation. Agents
write both. Also "Originally returned None", since without a comma or "this" the word is mostly about who wrote the code. A `[[text]]` rule can ban
these where they are not normal.
**What it reports wrongly:** "Fixed:" and "New:" as labels with a capital letter, as in `# New: https://...` for the form of an address.
**To change:** easy. It is one pattern.

## 73. A rule that compares files reads all of them, and reports where it is asked to

**Why:** pre-commit and the hook name only the files that changed. A rule about copied code or import cycles would miss a pair when
one half did not change, and would call an exception for it unused.

- **The rule says so itself,** and only then is more read. Without such a rule, nothing is slower.
- **`allow-in` and `only-in` say where it reports, not what it reads.** A copy of code in an allowed file is still a copy. To keep files
  out of the comparison too, use `exclude`, or leave them out of `include`.
- **When a file can't be read, none of its exceptions are called unused, and no recorded violation gone,** because
  the other half may be in there.
- **`--since` compares the old files with each other,** so a finding is new only if it was not there with all the old code.
- **Rules in Python can't do this yet.** They decide about each file on its own, as [their page](python-plugins.md) says.

**What this misses:** a change that breaks such a rule only in files that did not change is not seen before a run on the whole project.
**To change:** harder now that four rules in `structure` depend on it.

## 74. A rule can compare two versions, only in `check --since`

**Why:** a rule that sees only today's code can't tell a test that a change switched off from one that never ran. `check --since` can already
read the older version, without checking it out. Each file sets aside what a rule needs to know about it, in both versions, and the rule compares
the two when all files are read.

- **A plain check says that it can't run such a rule,** unless only `all` selected it, and fails if there is no other. To pass
  without a word would look as if nothing had been taken away. Comparing with the last commit by itself would give another answer after each commit.
- **Test by test, by name.** Going by file, as AgentLint does, misses a test that is skipped beside others that still run.
- **An exception goes on the line of the `def`, and is never unused.** The next check has nothing to compare it with, so it would
  otherwise fail as soon as the change is merged. The price is that an old one stays until someone deletes it.
- **Only tests that are skipped now.** Removed error handling, removed tests and removed assertions were tried too, and left out: see
  [how well it works](evaluation.md#what-a-change-takes-away). People move and drop those on purpose all the time, and there is no end to the
  ways in which something else can check the same.
- **The old version has to be plainly a test that ran.** Looking for the ways in which it may have been skipped had no end: each review found another, such as
  a decorator, a fixture or a base class. So the rule knows a few things that never skip a test, and anything else keeps it silent. That misses
  half of the skipped tests that were found by hand, but false alarms weigh more.
- **Off by default,** in a plugin of its own, so that `select = ["tests"]` stays as it is.
- **Not for rules in Python yet,** and not in the hook, which sees one edit at a time.

**What this misses:** a test that is removed or renamed, or that checks less than before.
**To change:** easy, except the name of the rule. It says "weaker" and not "skipped" so that other ways to weaken a test can be added.

## 75. Layers say which part of a project may import which

**Why:** issue #163 asks for a check that keeps the model, view model and view apart. A ban with `only-in` can already do it, but takes a ban and
a table for each layer, which name each folder again as a module. A misspelt folder in `only-in` then goes unnoticed when only
some files are checked, as in pre-commit. `[[layer]]` names each folder once, and one that does not exist is always an error.

- **Any layers, not only MVVM.** The project that the issue names has five. A `[mvvm]` table would have fitted three of them, and would need as
  much explaining.
- **Each layer lists what it may import,** and there is no order from top to bottom. In MVVM the view may not reach past the view model, which an
  order would allow.
- **A layer is a ban underneath,** so it finds what a ban finds, and exceptions, the record and `allow-in` work as they do elsewhere.
- **Imports are compared with every name that a layer's folder has from the folders in `src`, and relative ones with the folder.** One name was not
  enough: it missed `import src.app.model` without a word.
- **No guess about where imports start.** Below a folder called `src`, they start there, also when a folder on the way has no `__init__.py`. Elsewhere,
  where the packages and the default of `src` don't agree, guardlint stops and says what to set. A guess missed imports without a warning in
  some projects, and reported those of other packages in others. The cost is one line of settings in a project with `app/model` and no `app/__init__.py`.
- **A set `src` that seems to lack a folder is a warning,** not an error, because the packages are only a hint: in `packages/org/app/model`, `org` can be
  a namespace package. Adding the folder ends the warning, and does no harm if nothing is imported that way.
- **A layer with a name from the standard library is an error,** because `import http.client` in the view is not about the project's `http`.
- **The GUI toolkit has no setting of its own.** One ban with `allow-in` says it.
- **Nothing for the rest of MVVM yet,** such as objects of the model that reach the view, or a view that writes the state of its view model. Those rules
  have to prove themselves in that project first.

**What this misses:** a name that an allowed layer passes on, as in `from app.viewmodel.book import Page`, and what is reached through code in no layer.
**To change:** hard once projects use it, because it is a setting.

## 76. `guardlint setup claude` only adds to the settings, and the time of the hook's record says when it ran

**Why:** people had to copy the hook into `.claude/settings.json`, older copies miss what shell commands change, and a hook that never runs
looks the same as code without findings.

- **It changes the text of the file, not its parsed content,** so order, layout and unknown keys stay. A file that isn't valid JSON is
  refused. No new library is needed.
- **An older hook gets a second block for what it lacks,** with the same command and options. Widening its matcher would also widen that of
  other hooks in the same block. The command says what it added.
- **It uses the folder that it is run in,** because Claude Code reads the settings of the folder that it is started in. Guessing another one,
  such as the top of the repository, would be wrong for those who start it elsewhere. Only the local settings are also looked for at the root of
  the repository or its main checkout, where Claude Code keeps them.
- **`--uv` writes the program and its arguments apart,** so no shell reads them, and one file works on every system.
- **`--check` starts only the guardlint of the `PATH`,** with `hook --help`, which shows whether it knows the hook and leaves no trace. Whether uv has a
  guardlint for a project depends on markers, groups, workspaces, versions and what is installed. Reading its files gave wrong answers, and asking uv can install
  packages and run code of the project. A program that the settings name by its path can come with a project that was just cloned. For both, it says "not checked"
  and names the command to try.
- **It knows only plain forms of the hook,** those that it writes and a few close to them. Of any other command that names guardlint, `--check`
  says that it was not checked, and nothing changes or removes it. To tell whether `guardlint hook || true` works, or what else a command does,
  it would have to understand the shell. The price is a second hook beside a compound one that works, and the command shows both.
- **`--check` belongs to the same command** instead of a `guardlint status`, since what it looks at differs for each agent.
- **The hook sets the time of its record in git's folder,** also when there is nothing to check. That adds one short call of git to each run. Nothing
  else is kept for that, and nothing is sent anywhere.

**What this misses:** hooks from plugins, organisations and scripts of your own, a uv that finds no guardlint, the time outside git, and whether the agent's `PATH` is the same as
that of the terminal.
**To change:** easy. Other agents can follow, each with a name of its own after `setup`.

## 78. Text without an encoding is a rule of its own, although Ruff finds part of it

**Why:** Ruff's `PLW1514` is still in preview and knows a path only where it is made or annotated. It found 72 of the 112 findings in
eight packages, and nothing that guardlint missed. See [how well it works](evaluation.md#text-without-an-encoding).

- **What counts is what Python warns about** under `-X warn_default_encoding`. That gives a line to draw, and a way to check the rule.
- **`subprocess` counts too.** UTF-8 can be wrong there, because the other program decides, so the advice is to name the encoding that it uses.
- **Off by default.** Much of it is only ever ASCII, or runs only on systems that use UTF-8.
- **It stops at Python 3.15,** which uses UTF-8 by itself. A project that still supports an older Python needs the rule for that one.
- **`open` on an object with no known type is left out,** because many classes have one. `read_text` and `write_text` are reported as possible.

**What this misses:** a program that is started with `PYTHONUTF8=0` on Python 3.15.

## 80. In a hook, an active conda environment adds to pre-commit's own

**Why:** pre-commit points `VIRTUAL_ENV` at the environment that it made for the hook, so a ban on a method of an installed package found
nothing there, while `guardlint check` in the same terminal did. `CONDA_PREFIX` still reaches the hook.

- **It is looked in second, and does not replace pre-commit's.** So `additional_dependencies` keep working, and rules in Python keep the
  Python and the packages that they had. `python` in the settings and the project's `.venv` come before both, and then conda is not used.
- **Only in an environment that pre-commit or prek made,** known by its name or a file in it. A hook with `language: system` or `uv run` has
  the environment that somebody chose.
- **Not conda's `base`,** which is often active by chance.
- **No setting to turn on.** Only those who read the warning would find it, and for the others the hook would go on missing what it
  promises to find. It changes nothing for a project with `.venv` or `python`, or without conda.

**What this misses:** findings can differ between people with different active environments, as they do for `guardlint check`. The guide says how to
avoid that. Rules in Python can't import packages from conda in the hook. An active environment made by `venv` outside `.venv` is still
not found, and if one is active on top of conda's, the hook looks in conda's.
**To change:** easy.

## 81. A monthly workflow proposes the newest Ruff and ty libraries

**Why:** they are pinned (decision 2), so without a reminder nothing upgrades them, and it gets harder the longer it waits.
**Instead of** Dependabot, which doesn't know that `salsa` must be the version that Ruff asks for, and doesn't write the licences.

- **Failing tests still give a pull request,** because the upgrade is then mostly done and its branch is the place to go on. Only a
  failed build gives an issue.
- **No secret.** CI on a pull request that a workflow opens with its own token waits for approval and covers only Linux, so
  the workflow also starts `ci.yml` itself, on every system.
- **Two jobs.** The new libraries run code while they are built and tested, so that job can only read. The
  job that can write never runs them, and refuses a patch for any file but `Cargo.toml`, `Cargo.lock` and the licences.
  The libraries could still alter the patch within those files, so a person reads it before merging.
- **Findings and speed are compared by hand,** because someone has to judge whether a different finding is right.

**To change:** easy: the day is in `upgrade-libraries.yml`, and the rest in `upgrade_libraries.py`.

## 82. A Protocol does not hide a banned method, when the class of that method fits it

**Why:** the advice against `getattr` is to write a Protocol, and with one, `db.commit()` was the Protocol's own method. The ban on
`sqlite3.Connection.commit` then said nothing, although a `Connection` is what gets passed.

- **Only when the whole class fits,** names and types, as a type checker sees it. Going by the name of the method alone would report
  `store.get(...)` for a ban on `dict.get`.
- **Always as possible,** because the object may be of any other class that fits. `unknown` in the ban decides, as for objects with no known
  type. A setting of its own would answer the same question twice.
- **Not after a test that rules the class out,** as in the `else` of `if isinstance(db, sqlite3.Connection):`.
- **Rare:** bans on 56 common methods, such as `Logger.info`, `dict.get` and `socket.close`, gave 25 more findings in 2,350 files of 20
  packages, beside 17,658 others. All 25 were on objects that can be of the banned class, such as a `Closable`.

**What this misses:** a subclass that fits when the class itself does not, and `self` inside the Protocol.

## 84. An import cycle is what runs in a circle when a file is imported

**Why:** Ruff can't find cycles, because it looks at one file at a time. Agents import whatever they need where they are, so files
soon depend on each other. `structure/no-import-cycles` is the first built-in rule that [compares files](#73-a-rule-that-compares-files-reads-all-of-them-and-reports-where-it-is-asked-to).

- **Imports in functions and for types don't count.** Those are the two usual ways out of a cycle, and the program starts whatever the order.
  Pylint counts the ones in functions, and so reported 106 cycles in five packages where nothing runs in a circle:
  [the comparison](evaluation.md#import-cycles). The help still says not to move an import into a function for this, because it hides the problem.
- **One finding for each import, not for each cycle.** The number of cycles can grow without limit, and a finding needs a place where someone can
  fix it, except it or record it. Each names only its shortest cycle.
- **`from shop import cart` leads to the submodule alone.** Python does look at `shop/__init__.py` too, but that has started already, and it
  is how modules of a package are meant to import each other. If their own package doesn't define the name and there is no such file, it
  is probably compiled or generated, and leads nowhere.
- **The `__init__.py` of another package counts** when something inside that package is imported, because Python runs it first. That is so
  even if what is asked for is not found.
- **Off by default.** Many cycles work, and it makes a check of one file as slow as one of the whole project.
- **It is in `structure`,** because a new plugin could have the name of one that a project wrote itself.

**What this misses:** `importlib.import_module`, and files behind a symbolic link.
**To change:** easy.

## 85. Copies are found by the shape of a body, and what is left of the first ideas is not built

**Why:** [issue 13](https://github.com/robbietuk/guardlint/issues/13) lists 24 ideas, and names a flag that switches between two functions, a function that only calls another one,
and state in a module as the first to try. The first two were counted again, and most of what they found is fine as it is, so they are not
rules. Copied code was thought to be hard, but rules can compare files now, and it had the most useful findings of all that were tried.

- **Names of variables, functions and classes may differ, attributes and methods may not.** With attributes free too, `items.sort()` and `items.reverse()` are the
  same, and there are about a third more groups. Texts may differ, because a copy nearly always has its own error messages. But they don't count
  for the size, and when little is left without them, they have to be the same: two tables of texts are no copy because both are tables.
- **Whole functions only.** Comparing any few lines finds more, and what to do about it is less clear.
- **The size is fixed, and in nodes of the syntax tree,** at 30. Lines depend on the formatter. A setting can come when someone needs one.
- **Fields are compared within one kind of class.** A pydantic model beside a data class with the same fields is usually the check on what comes in. The issue
  itself names that as a false alarm.
- **State in a module was built and taken out again.** Only 14 of its 31 findings were useful: the others were registries, and tables that belong to
  the whole program. It also reported functions that run only while the module is imported, and changes to an object that a dictionary holds. To
  leave those out takes the type of every changed object, which was slow, and following the calls.
- **Both are off by default:** a project may well have copies on purpose, and comparing files makes a check of one file as slow as one of the whole project.

**What this misses:** [Known gaps](evaluation.md#known-gaps) has the list. Whether agents copy less after reading the messages has not been measured.

## 87. A promise in the docstring counts, but only in a rule that is off by default

**Why:** in [a study](https://arxiv.org/abs/2612.02421), agents cleared the warning about a handler and still swallowed the error. Logging it or catching less was
enough for the linters. Only the docstring says that the caller needs the error.

- **Off by default,** because in finished code 1 of 54 findings was right, and in the study's repairs 153 of 153.
- **No setting that runs it only with `--since`.** `check --since --select` does that already. A rule that is silent in a plain `check` would surprise
  those who turn it on.
- **Errors are compared by type,** so a project's own errors, aliases and base classes count. If a type is not known, as for a package that is not installed, the
  last part of the name has to be the same.
- **Any raise in the handler is enough,** also of another error, since the caller then hears that something failed.
- **Hardly anything that happens after the handler is followed,** only a raise at the end of the function or in the `else` of the loop. A version that also followed
  flags, lists of errors, conditions and nested blocks was built, in commit `c07f7d8`. It took 1,086 lines instead of 392. Both report 153 of the 162 wrong
  repairs in the study and none of the 269 right ones. In finished code the long version made 45 findings and the short one makes 54, and in both 1 is right.
  Nine false alarms fewer are not worth the upkeep in a rule that is meant for changes.
- **Sentences count only if they promise,** such as "Raise ValueError if" at the start of one, or "must raise". Docstrings often mention an error that something else raises.
- **`print` still counts as a record in `no-silent-fallback`.** Of 22 handlers that only print, 5 should change. See
  [how well it works](evaluation.md#what-agents-do-with-a-handler-that-swallows-an-error).

**What this misses:** a change that deletes the promise too, and the shapes in [Known gaps](evaluation.md#known-gaps).
**To change:** easy.

## 88. What the hook leaves out to stay short, and how it remembers what it said

**Why:** an agent pays for everything in its context again on every later turn, and the hook is what it sees most of guardlint.

- **The line of code is under each finding.** In [a small study](https://arxiv.org/abs/2608.13568), a list of places led to 15.2 file reads per task,
  and the same list with the code to 3.2. `guardlint check` stays as it is, because people and scripts read that.
- **Leaving out what was there before is an option,** `--since`, with the meaning that it has in `check`. Some projects want agents to clean up what they
  touch, and nothing should fall silent after an upgrade. `guardlint setup claude` doesn't write it: an older guardlint on
  the machine of someone who shares the settings would refuse to run, and the agent would hear nothing.
- **It says when findings are gone, and only then.** With exit code 0, Claude Code shows the agent only JSON on standard output, in
  `additionalContext`. The sentence says that guardlint no longer finds them, not that the file is clean, because an exception
  also makes a finding go away. What is recorded or older but still there doesn't count as gone.
- **What each agent has heard is in a second file in git's folder.** The first one is read by older versions, and is about files and not about agents. Agents are
  told apart by `session_id`, and subagents by `agent_id`. Hooks with other options have an entry of their own, because they look for other things. The file has the whole path of each file with open findings, so that a check at the end of a turn can
  look at those files again. If it can't be read or written, the agent hears everything, and nobody gets an error.
- **The whole advice of a rule comes once in 30 minutes for each agent,** and its first sentence otherwise. An agent that never sees the advice is worse off than one
  that sees it twice. The input of the hook doesn't say that a conversation was shortened. Only another event does, `SessionStart` with the source `compact`, which existing
  settings don't have. So the short text also says what to do and which command prints the rest, and the time is a guess. Advice in a text so long
  that Claude Code may cut it doesn't count as given.
- **A finding is known again by its rule, its function and its code,** as in the record. A rule that looked for similar code would call new mistakes old ones.
- **When the comparison fails, everything is listed.** Too much is better than an agent that hears nothing.

**What this misses:** an agent whose conversation is shortened or rewound gets the short advice for up to half an hour. A finding also counts as back
when only an exception for it was taken out. A finding that comes back in slightly different code. A file
that was deleted, committed, or put back as it was in the last commit by a command is not looked at, so nothing says that its findings are gone. Whether agents do better
with any of this has not been measured.
**To change:** easy: `REPEAT` in `told.rs`, `WIDTH` in `place.rs`.

## 89. Of three small rules from papers, two are built, and each finds only the plainest case

**Why:** [issue 362](https://github.com/robbietuk/guardlint/issues/362) has three ideas that look at one file. Each was counted first:
[the numbers](evaluation.md#small-rules-from-papers).

- **`no-empty-function` looks only at functions at the top of a file.** A method with only a docstring is mostly there for others to override, and one file doesn't say so.
- **A function that is passed on, or that says that it does nothing, is left out.** Whoever writes "does nothing" in the docstring has told the caller, which is all the rule wants.
- **`no-hidden-global` looks only at variables that stay `None`.** The issue proposes any assignment that the function never reads. Ruff's `F841` has most of those, and the rest found nothing of use. The one
  real bug was in a function that does read its variable. What shows the mistake is that another function reads a value that can only be `None`.
- **No rule for an `__eq__` that returns `True` without comparing.** 30 of these were found, and all are right. For any text, as an agent wrote it, there were none, so that is a pattern to copy.
- **`no-empty-function` is off by default.** It was on at first, because all 21 findings in packages mostly without tests were right. In 15 packages with tests, 2 of 7 were, after grammars and
  doctests were left out. The others were data for tests. A docstring can say in many ways that a function does nothing on purpose, and a longer list of words would never be complete.
- **`no-hidden-global` is on by default,** although it finds little: one finding, a real bug, in about 28,000 files.

**What this misses:** [Known gaps](evaluation.md#known-gaps) has the list.
**To change:** easy.

## 92. A ban on a name that a library removed says so, and goes by names, not by types

**Why:** agents write names from memory that a library has dropped, and guardlint stopped at them as if they were misspelt.

- **A setting, `removed = true`,** because nothing else tells such a name from a misspelt one. If two bans have the name, both need it.
- **A name that is there after all is a warning, not an error.** The same settings may run with an older version of the library, and an upgrade
  can bring a name back. The ban works in both cases.
- **A method that is gone from a class that is still there gives a warning.** The ban finds it only where the code names the class. Finding it on an
  object takes the type, and a type checker that has it reports the method already. An error would stop the run after an upgrade.

**What this misses:** a misspelt name with `removed = true`, unless the ban has a `bad` example, and the methods of a class that is gone too, except where the
code names the class.
**To change:** easy.

## 93. `guardlint rules --without-findings` lists a project's idle rules, and never fails

**Why:** [in one company](https://arxiv.org/abs/2611.25918), 44% of the rules taken from reviews were never used. But a rule without findings may be the reason that
nothing is there, so guardlint can't judge it.

- **An option of `rules`,** not of `check`, whose output is for what has to be fixed.
- **Code in `allow-in` counts as a match,** since a rule such as "only `storage` may commit" finds nothing anywhere else when it works.
- **The record counts too,** also a violation that is gone, because that one shows that the rule was of use.
- **Built-in rules are left out.** Nobody has to maintain them.
- **No history.** When a rule last found something would say more, but guardlint keeps nothing between runs.

## 95. An unused private function is one that no file mentions, and the rule is off by default

**Why:** agents leave the old helper behind when they write a new one. Ruff and Pyrefly don't report it. [All of the 51 findings](evaluation.md#private-functions-that-nothing-uses)
read outside of test data should go.

- **It looks for the name, not for what the name means.** Any mention in a string or as an attribute is a use, whatever it is about. That misses some, and hardly
  ever reports a function that something does use. Following every name through ty would find a few more and take much longer.
- **A bare name in another file is no use,** because that file can't have the function without an import. Without this, 17 of the 110 findings in the source packages
  would be missed, such as functions that were moved and left a copy behind. (The 96 in the evaluation are fewer, because hermes-agent counts there with all its tests.)
- **Nothing is reported while a file can't be read.** The only use may be in there, and the advice is to delete the function.
- **A function that only tests use is not reported.** There were 14, and 7 of them only reset something between tests.
- **Methods are left out.** Whether something uses one depends on classes that inherit from it, and on frameworks.
- **Off by default, although its findings are right.** One rule that [compares files](#73-a-rule-that-compares-files-reads-all-of-them-and-reports-where-it-is-asked-to) makes every
  commit and every edit as slow as a run on the whole project, for everyone. And a hook would report each helper that an agent writes before
  the call.

**What this misses:** [Known gaps](evaluation.md#known-gaps) has the list.
**To change:** easy.

## 96. When the agent wants to stop, the hook asks once about what it told this agent

**Why:** nothing looked again when an agent said that it was done, so a finding that it ignored stayed until the commit. In
[a study of Claude Code](https://arxiv.org/abs/2607.26819), one message after a violation fixed 16 of 19 runs. That this holds for findings of a
linter is an inference. The check after each edit stays, since one only at the end comes late.

- **It asks only about what the hook told this agent, and what is still there.** The event comes after each answer, also when the agent only explained something. git can't tell who
  made a change, so a look at all changes would send the agent to work on what the person is in the middle of. The price: what no hook saw stays unsaid.
- **Older findings in a file that the agent changed are asked about too,** because the hook told it about them. Whoever doesn't want that after an edit
  has the record or `--since`, and both hold here as well.
- **It can't keep an agent going without end.** It says nothing when `stop_hook_active` is set. A finding that it asked about counts as asked, also for later
  turns, until the hook after an edit or command tells the agent about it again. An agent that keeps a finding on purpose is told to add the exception comment, or to tell the person.
- **It answers with JSON and exit code 0,** although code 2 with the text on standard error does the same. At these events, Claude Code takes a text on
  standard error with `No such file` in it for a hook that is missing, and the text can hold any line of code.
- **An older setup without these events still passes `--check`,** which says "not set up". The hook does the rest without them, someone may not want them, and a check that
  passed must not fail after an upgrade. Running `guardlint setup claude` adds them, as decision 76 says for everything that is missing.
- **A guardlint that doesn't know the events does nothing there.** 0.4.0 exits with 0 and prints nothing, so shared settings do no harm.

**What this misses:** files that no hook looked at, as after a background command; findings left out of a long list; everything outside a git repository. When another hook
keeps the agent going, what it breaks after that is not asked about at the end of the turn. It has not been tried in a session of Claude Code, only with the
input that its documentation describes. Whether agents fix more this way has not been measured.
**To change:** easy: `check_at_end` in `hook.rs`.

## 97. Scripts left in the top folder are named at the end of a turn, and only if the agent surely made them

**Why:** agents write `repro.py` or `final_test.py` into the top folder to try something, and leave them there. In
[raw patches by seven models](https://arxiv.org/abs/2612.23351) for three projects, 236 of 712 do, by our own count.

- **It is advice and not a rule.** Only the agent knows what a file is for, and while it works, the file may be needed. So it hears of it once, when it wants
  to stop, and the text asks first whether it is still needed.
- **Only files that the tool `Write` made count.** Claude Code says when that tool made a new file. After a shell command, git shows new files without saying whose they are. An
  agent that is asked to delete a file of the person's could do real harm, and git could not bring the file back. The price: it misses scripts that a shell command wrote.
- **The project has to have its Python files in folders, and no scripts at the top.** Otherwise a script there is normal.
- **One mention of its name in another file is enough to leave it alone,** as a whole word, whatever the word means there. Patterns for imports, commands and settings missed
  `import os, repro`, `py_modules = repro` and `flask --app repro`, and a wrong note can cost a file that is needed. git searches what it tracks, for one name after the other and
  for 10 at most: for several at once, it took 38 seconds in a table of 9 MB with one of the names in each line. New files that it does not track are read only up to a size, because git would search data of any size.

**Measured:** in those 712 patches, 579 of the 595 new files in the top folder would be named, in 229 patches. 8 have a usual name, and the patch mentions 8 elsewhere.
What the rest of each project says was not looked at, nor how the files were made, so the real number is lower. In the whole history of 23 projects by people, among them Flask, Requests, Rich and
Datasette, 54 Python files were added to the top folder after the first commit, and 4 would have been named, such as `run-tests.py`. 3 of them are gone from there
today. So a new script at the top is rare in such projects, but when a person does ask for one, this is a false alarm that costs a turn.
**What this misses:** scripts whose name is a common word, such as `test.py`, those from shell commands, in other folders or committed, and other kinds of files, such as `IMPLEMENTATION_SUMMARY.md`.
**To change:** easy: `unused_scripts` in `changes.rs`.
