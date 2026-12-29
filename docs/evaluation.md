# How well it works

Measured on December 23 and 24, 2026, on 4 cores, with version 0.1.0 before release.

## Speed

`python benchmark/run.py path/to/guardlint path/to/code` runs the same checks in
guardlint and in Pylint 4.2.1, each starting from nothing. The `getattr` ban in Pylint is
[a small checker](../benchmark/pylint_getattr.py) that infers what is called.

| Code | Files | Lines | guardlint | guardlint, default rules | Pylint |
| --- | --- | --- | --- | --- | --- |
| Pylint's own source | 189 | 53,819 | 0.15 s | 0.13 s | 4.70 s |
| One real project | 32 | 3,528 | 0.06 s | 0.03 s | 1.49 s |
| Python 3.13's library and its installed packages | 6,508 | over 2.2 million | | 3.7 s | not run |

The speeds are from December 24. guardlint was 23 to 35 times faster on the same checks, over
three runs of the benchmark on each of the first two. The default rules were timed when ten
were on, and three of those are now off. They can take less time than the four checks, because
`no-defined-outside-init` is one of the four and was already off. That rule has since been removed, so the
benchmark now runs the other three.

## Does it find everything?

- **Dynamic attribute access.** A separate script searched the standard library for every use
  of `getattr`, `setattr`, `hasattr` and `delattr` by spelling. guardlint reported 6,573 of
  6,583 lines. The other 10 are correct to skip: the name there is a parameter or a local
  variable. It also found 296 lines the search could not, such as
  `attrgetter`.
- **Attributes created outside `__init__`.** guardlint found 70 on Pylint's source and Pylint
  found 74. The two count differently: guardlint reports each attribute once per class, and
  accepts `setup_method` as a place to create them.
- **No crashes** on any of the 6,508 files.

## On a real project

One real project passes Pyrefly in strict mode with no errors. The first version of
guardlint, with every rule on, reported 47 findings in the 43 files under `src`, `scripts` and
`packaging`: 20 dynamic attribute accesses, 8 hidden errors, 6 large classes, 6 casts, 5
unexplained ignores, one use of `Any` and one of `vars`. All of them match what their rules
ban. Whether each should change is for the project to decide.

An earlier version had one false alarm: the rule about comments that narrate an edit matched
"new values may need wider tiles". That word was removed from the rule.

## A second look

Three reviewers who had not built guardlint tried to break it on December 23, 2026, and ran it on
attrs, Flask, httpx, networkx, pydantic and Rich: 855 `.py` files and 307,675 lines.

- **No crashes** on any file, and at most 0.3 s and 129 MB for one package.
- **Nothing missed by spelling.** A separate script found no `getattr`, `cast`, `Any` or empty
  handler that guardlint had missed, apart from string annotations, which are found now.
- **Speed holds.** On httpx and networkx it was 41 and 66 times faster than Pylint. The two do not
  report the same number of findings: Pylint skips folders without an `__init__.py`, and does not
  accept `setup_method` as a place to create attributes.
- **They did find ways to pass without being checked**, such as code that ty thinks can't run,
  a worktree inside an ignored folder, and `return dict()` as a fallback. Those are fixed, each
  with a test.

About ten findings of each rule were read and judged by one reviewer, before the fixes. "Useful"
means that a careful reviewer would want it changed or explained.

| Rule | Useful | Noise | Message not true |
| --- | --- | --- | --- |
| `no-unexplained-ignore` | 10 | 0 | 0 |
| `no-unfinished` | 11 | 0 | 3 |
| `no-compat` | 10 | 0 | 4 |
| `no-defined-outside-init` | 10 | 0 | 4 |
| `no-cast` | 6 | 4 | 0 |
| `no-any` | 4 | 6 | 0 |
| `no-swallowed-errors` | 4 | 6 | 0 |
| `max-instance-attributes` | 4 | 6 | 0 |
| `no-dynamic-access` | 3 | 7 | 0 |
| `max-file-lines` | 3 | 7 | 0 |
| `no-silent-fallback` | 2 | 8 | 0 |
| `no-dict-access` | 2 | 8 | 0 |
| `no-change-notes` | 0 | 1 | 13 |

`no-defined-outside-init` and `no-cast` have since been removed: see [decision 18](decisions.md).

These are mature libraries, not code that an agent just wrote, so the share that is useful on new
code may be different. `no-change-notes` was narrowed because of this table.

Since then, the messages of the comment rules say "may", and a project can allow what is
normal in it. On the same six packages, allowing four common errors, two phrases about old Windows
consoles, and counting only code takes the findings from 2,162 to 1,973.
[Decision 28](decisions.md) has the numbers for each rule.

## Three more projects

On December 24, 2026, guardlint ran with its default rules on three projects, partly written by coding
agents. It made 172 findings. Claude read each one and called it useful when it would change the code
because of it, which is stricter than in the table above.

| Rule | Useful |
| --- | --- |
| `no-swallowed-errors` | 4 of 4 |
| `no-change-notes` | 2 of 2 |
| `no-dynamic-access` | 14 of 35 |
| `no-silent-fallback` | 4 of 12 |
| `max-instance-attributes` | 4 of 17 |
| `no-dict-access` | 0 of 3 |
| `no-unfinished` | 0 of 6 |

The other 93 were from `no-unexplained-ignore`. At least 31 of those comments suppressed nothing, so
they should be deleted ([issue 78](https://github.com/robbietuk/guardlint/issues/78)). `max-instance-attributes` and
`no-dict-access` are now off by default: see [decision 40](decisions.md). So is `no-swallowed-errors`, because Ruff
finds nearly all of the same: see [decision 18](decisions.md).

## Rules from mistakes that agents made

On December 26, 2026, four rules were built from the mistakes in 16 solutions that coding agents wrote for four tasks in
one project. They were written after seeing the mistakes, so the first column says that they work, not how often they would help elsewhere.

| Rule | In the new code, without tests | In six packages (138,000 lines) |
| --- | --- | --- |
| `no-unproven-import` | 5 findings, in all 4 solutions of one task | 1 |
| `no-cause-from-error-text` | 6, in 6 of the 8 solutions of two tasks | 3 |
| `no-error-hiding-helper` | 5, in 5 solutions | 0 |
| `no-number-for-unknown` | 4, in all 4 solutions of one task | 57 |

The packages are the ones [named here](research/agent-mistakes/README.md). Whether an agent that reads these messages
writes better code has not been measured.

## Rules from habits in recent code

On December 27, 2026, about 30 habits were counted in 13 recent packages, most of them tools for AI, 6,700 files, and in 15 well-known packages
from 2021, 1,650 files, which are older than coding agents. Nine became rules. Nobody knows which files an agent wrote, and the
two groups do different things, so this shows where to look, not what agents do. Some counts come mostly from one package. [The notes](research/agent-habits/README.md) name the packages.

| Rule | 2026 | 2021 | Most in one 2026 package |
| --- | --- | --- | --- |
| `exceptions/no-error-as-result` | 340 | 2 | 236 |
| `tests/no-either-or-assert` | 376 | 19 | 115 |
| `tests/no-guarded-assert` | 49 | 1 | 38 |
| `tests/no-unfailing-assert` | 16 | 2 | 8 |
| `tests/no-test-detection` | 10 | 2 | 8 |
| `tests/no-skip-on-error` | 8 | 0 | 4 |
| `guesses/no-get-chain`, off by default | 595 | 6 | 380 |
| `structure/no-discarded-argument`, off by default | 260 | 0 | 162 |
| `tests/no-existence-test`, off by default | 134 | 17 | 52 |

Claude read 20 findings, picked at random, of each of the three most frequent rules that are on by default, from the 2026 packages. That was before the last changes to these rules, which moved the counts a little:

- **`no-guarded-assert`:** 18 were in tests that also pass when the code finds nothing.
- **`no-either-or-assert`:** 15 could name one answer. The rest had two right ones, such as an offset that depends on the date.
- **`no-error-as-result`:** 12 left it to the caller to notice the failure. The other 8 were the reply to a chat command or to a language model,
  where text is the result. Most of these are in one package.

All 34 findings of the other three that are on by default looked like real cases.

## Wording that means unfinished work

On December 28, 2026, `no-unfinished` was narrowed to wording that nearly always means unfinished work. Each phrase was counted in the
comments and docstrings of 28,800 files: Python 3.13's library, the 4,600 files of packages installed beside it, and 57 packages from PyPI, 42
of them recent and mostly tools for AI. Claude read a random sample of each and asked whether the comment says that the code is not
finished, or only meant to last until something better comes. A few packages are there in two versions.

| Kept | Found | Read | Unfinished |
| --- | --- | --- | --- |
| `TODO` | 3,097 | 70 | 70 |
| `XXX` | 367 | 80 | 72 |
| `FIXME` | 211 | 30 | 29 |
| `HACK` | 45 | 35 | 31 |
| "for now" | 478 | 110 | 104 |
| "not implemented yet", "not yet implemented" | 41 | 28 | 27 |
| "temporary fix", "hack", "solution", "workaround" or "implementation" | 13 | 12 | 12 |
| "in a real implementation", "real implementation would" | 7 | 7 | 7 |
| "for the time being" | 5 | 5 | 5 |
| `todo`, `Todo`, `@todo` and `fixme` where a comment or a section of a docstring starts with them, as below | 28 | 28 | 26 |

| Left out | Found | Read | Unfinished |
| --- | --- | --- | --- |
| "placeholder" | 1,341 | 20 | at most 2 |
| "temporary", "temporarily" | 1,138 | 20 | 1 |
| "workaround" | 229 | 50 | few: mostly about mistakes in other programs |
| "hack" in lower case | 186 | 70 | few: ugly, but meant to stay |
| "not implemented" without "yet" | 140 | 30 | about 5: mostly what a class or system does not have |
| "stubbed" | 37 | 12 | 0 |
| `todo:` at the start of a line in a docstring: mostly a parameter with that name | 6 | 6 | 0 |
| `# todo` or `# Todo` with only a word behind it: also a title, or about a list of to-dos | 12 | 12 | 7 |
| "work in progress" | 14 | 12 | 7 |
| "for the moment" | 9 | 9 | 6 |
| "in a production environment" and the like | 4 | 3 | 1 |

"Not supported yet" was left out too: it mostly tells users about a limit, sometimes one of another program. "Simplified implementation" and
"placeholder implementation" were found too seldom to judge. With the old wording there were 7,797 findings, now there are about 4,300.

Not in capitals, `# todo` counts with a colon, `(`, a dash or nothing behind it. In a docstring, `Todo:` at the start of a line and
`.. todo::` count too.

Ruff's `FIX` rules, which are off by default, report comments that start with one of the four words, in any case, also behind another
comment on the line. In the packages from PyPI, they miss 410 of the 1,483 findings: all the phrases, and to-dos in docstrings and in the middle of comments.

## Wording that narrates an edit

On December 28, 2026, more wordings were tried for `no-change-notes`. They were counted in the comments of about 130,000 files: what is
installed in a cloud image, 70 packages from PyPI, mostly tools for AI, and 1,427 packages picked at random from those on PyPI with a word such as `mcp`, `agent` or
`claude` in their name, nearly all from 2025 and 2026. Claude read each different comment, or a sample where the table says so, and asked whether
it compares the code with an earlier version. A wording stayed if at most about one in five did not.

| Added | Read | About an edit |
| --- | --- | --- |
| `# Fixed:`, `# FIXED:` | 16 | 15 |
| `# New:`, `# NEW:` | 31 | 30 |
| `# Formerly` | 19 | 18 |
| `# Originally`, with a comma or "I", "there", "this" or "we" behind it | 21 | 21 |
| "this now returns", "uses", "calls" and so on, anywhere and also in docstrings | 8 | 8 |

21 of the 33 notes with "New" come from two packages. Of the 12 others, 11 are about an edit.
In a second set of 1,431 packages with such names, `New:` was wrong 26 of 70 times, always in one package that lists paths as `# Old: /path` and
`# New: /path`. So a path that starts with `/` doesn't count. In that set the new wordings added 3.1% to the findings, or 1.7% without the package with the most.

| Left out | Read | About an edit |
| --- | --- | --- |
| `# Fix:` | 81 | about 56. The others say what is still to do, give advice, or describe how data is repaired |
| `# fixed:`, `# new:` in lower case | 5 | 0: labels for a state or a value |
| "we now use", "we now return" and so on | 12 | 8. The others are steps of a calculation |
| "it now uses", "it now returns" and so on | 10 | 7. The others are about another program, or about what happens while it runs |
| `# Fixed` without a colon | 45 of 346 | about 5. The others are "fixed width", "fixed seed", or fixed in another program |
| `# Originally` otherwise | 27 | few: mostly who wrote the code, or where it is from |
| `# Enhanced` | 89 | at most half: often a title, as in "Enhanced metrics" |
| `# Improved` | 17 | about 6 |
| `# Simplified` | 50 of 74 | few: mostly "simpler than the real thing" |
| `# Modified` | 65 of 188 | few: mostly data that was modified, or a notice that a licence asks for |
| `# Switched to`, `# Switched from` | 4 | 1 |
| `# Rewritten`, `# Migrated` | 67 | few: mostly the middle of a sentence |

"Improved:", "Enhanced:", "Refactor:", "Modified:", "was:" and "As requested" were found at most four times each, which is too few to judge. In the 70
packages and the installed ones, the rule went from 4,567 findings to 4,599, and lost none. That was before
wording that goes on in the next line counted, but the comments that were read include those.

## The first run on six packages

On December 28, 2026, guardlint, built from `main` after 0.4.0, ran with its default settings on the packages (wheels, so nearly without tests) of requests 2.34.2, click 8.5.1,
httpx 0.29.0, Rich 15.0.0, openai-agents 0.30.0 and AgentLint 2.16.4. Of the 184 commits in AgentLint's repository, 109 name Claude as co-author.

| Rule | requests | click | httpx | Rich | openai-agents | AgentLint | All |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `no-dynamic-access` | 46 | 32 | 31 | 49 | 1,065 | 34 | 1,257 |
| `no-silent-fallback` | 34 | 31 | 22 | 37 | 307 | 91 | 522 |
| `no-unexplained-ignore` | 71 | 41 | 22 | 24 | 128 | 9 | 295 |
| `no-compat` | 10 | 4 | 0 | 11 | 74 | 15 | 114 |
| `max-file-lines` | 2 | 3 | 2 | 6 | 41 | 1 | 55 |
| `no-change-notes` | 3 | 1 | 2 | 2 | 39 | 2 | 49 |
| `no-unfinished` | 10 | 1 | 1 | 2 | 11 | 12 | 37 |
| The other nine | 0 | 0 | 0 | 0 | 29 | 1 | 30 |
| **All** | **176** | **113** | **80** | **131** | **1,694** | **165** | **2,359** |

Version 0.1.0 made 2,511 there: 167 in requests and 137 in click. `no-swallowed-errors`, with 296, is off by default since, and `no-change-notes`
went from 15 to 1 in click, because it leaves out `.. versionchanged::` blocks. The three rules at the top make 88% of what is left.

Claude read 15 findings of each of those three, picked at random, two or three from each package, and asked whether the code should change:

| Rule | Useful | The rest |
| --- | --- | --- |
| `no-unexplained-ignore` | 7 of 15 | Right as they are, such as an import without types. Only the reason is missing |
| `no-dynamic-access` | 6 of 15 | Names known only at run time, and attributes that only some systems or versions have |
| `no-silent-fallback` | 3 of 15 | Optional packages, or an answer that says what the error means, such as `return False` in a function that asks whether something works |

In AgentLint, 7 of the 9 findings of `no-unexplained-ignore` were `# noqa: BLE001` comments that suppress nothing, because
that rule of Ruff is not on there. Ruff's `RUF100` finds these.

## Banning `object` as a type

On December 28, 2026, `typing/no-object` made 1,474 findings in the newest versions of ten packages: 909 in openai, 458 in anthropic, 41 in
LangChain's core, 39 in pydantic and 27 in attrs, FastAPI, Flask, Rich, httpx and networkx together. `typing/no-any` made
6,412 there. The standard library itself has hardly any type hints, so it says nothing here.

- **Nothing missed by spelling,** next to a script that searched the annotations of all ten, except in two classes of openai that have a field
  called `object`. See below.
- **Claude read 31, picked at random,** two to five from each of the eight packages with findings. 8 could name a better type, such as a traceback, or
  keyword arguments that were then passed on with a `# type: ignore`. The other 23 were right as they are: a module's `__getattr__`,
  functions that take a type hint or anything at all, and data that nobody has described. That is why the rule is off by default.

## What a change takes away

On December 28, 2026, Claude compared commits of public projects with the commit before each, and read every finding.

**A wider version was tried first and dropped.** On 450 commits of pip, aiohttp and Scrapy, 15 of 39 findings were right: the change did take something away, and nothing took its place.

| It reported | Right |
| --- | --- |
| A function that lost its `except` handlers or its `raise` | 4 of 9 |
| A test that lost assertions, was skipped or was removed while the code stayed | 11 of 30 |

Most of the others were refactoring: the check had moved, or the old behaviour was dropped on purpose. One of the right ones was a check in
pip's copy of distlib that a file name can't lead outside a package.

**A test that lost its last assertion was tried next, and left out too.** A script found 3 of these in 3,549 commits of Celery, Poetry, Black and
httpx, and 1 was right. The other 2 had asserted only a warning that is gone. More conditions made it quieter, until it found none of the 3. Yet each
review still found new false alarms, because so much else can check the same: a helper, a fixture, a decorator, or `check=True`.

**`changes/no-weaker-test` reports only a test that is skipped now.** The same script found 6 tests in those commits that were skipped or marked `xfail`,
and all 6 were right. guardlint itself reports 3 of them, all in Poetry, on the 4 commits that they are from. It stays silent about the 3 in Celery because
they had a decorator of their own, `flaky`, and helpers in that file can skip tests: the rule reports only what was plainly a test that ran. It reports nothing
on the newest 40 commits of Celery that change a line with a skip in the tests. The other commits were not checked with guardlint. The script did not look for all ways to skip a test, such as a tuple of marks.

These are commits that people reviewed and merged. How often an agent weakens a test this way was not measured.

## Text without an encoding

On December 28, 2026, `guesses/no-default-encoding` ran on aider, cookiecutter, huggingface_hub, MkDocs, Nox, pip-tools, Poetry and Sphinx,
769 files. It made 112 findings, most of them in aider and none in Nox, Poetry and Sphinx. One was only possible.

- **Ruff's `PLW1514` found 72 of them,** and nothing else. It missed 34 calls that open, read or write a file, mostly on an attribute, an item of a
  loop or a path made with `/`, four calls in `subprocess`, one log file and one temporary file whose mode is an argument.
- **Claude read 30, picked at random.** 7 handle text that can hold any character, such as a user's shell settings, a log and the
  output of a program. 15 are tests, which write plain ASCII, and the other 8 seem to be only ASCII too, such as a commit id. Those work
  on every system, which is why the rule is off by default.

## What agents do with a handler that swallows an error

In [a study from 2026](https://arxiv.org/abs/2612.02421), agents had to clear a lint warning about a handler that swallows an error, although the
docstring says that the error must reach the caller. The authors published the code that the agents wrote, and hidden tests say which repairs are
right. On December 29, 2026, guardlint ran on 162 wrong and 269 right ones. The code is synthetic, and a finding counts when it is inside a `try` of
the function that had the warning.

| Checks | Wrong repairs reported | Right repairs reported |
| --- | --- | --- |
| The rules of `exceptions` that are on by default | 91 (56%) | 6 (2%) |
| `no-broken-promise` alone | 153 (94%) | 0 |
| Both | 153 (94%) | 6 (2%) |

**A handler that breaks a promise.** `no-broken-promise` was written after seeing this data, whose docstrings all say plainly what must happen, so 94% shows
that it works and not how much it would find elsewhere. The study's own checker finds 153 and 0 too. In finished code the rule is nearly always
wrong. In the 15 packages from PyPI named below it made 14 findings, and in the library of Python 3.13 with the packages installed beside it 40. Claude read all 54, and one is
a broken promise: a search tool in crewai-tools returns the text of an error where its docstring promises `ValueError`. Most of the others are about a
`try` that has nothing to do with the promise, or try another way when the first one fails. So the rule is off by default, and
[meant for changes](configuration.md#promises-in-docstrings).

**Loops that try again: tried and taken out.** `no-swallowed-errors` reports a loop that catches an error, tries again, and raises when no attempt
worked. Leaving those loops out took away 11 of 325 findings in 14 of the packages, 1,773 files. Claude read all 11, and in each the failure still
gets out. In the study it took away none: 86 of the rule's 109 findings on right repairs are in such loops, but all of these end in `return None`, and
only the docstring says that this is meant. Three reviews each found another loop where it hid an error, such as one that gives up with
`return None` or `break` before the attempt, one where a round that worked goes on, and a broad `except` under another name. So the rule
still reports all of these loops. It is off by default.

**A `print` in the handler.** `no-silent-fallback` takes any call that is a statement of its own as a record of the error, also `print("bad")`. In the
study, the rules that are on by default report 91 of the wrong repairs and 6 of the right ones. If a `print` that does not mention the error
didn't count, that would be 122 and 7. In real code it would seldom be right: the 15 packages have 4 such handlers, and the library of Python
3.13 with the packages installed beside it has 37. Claude read the 4 and 18 of the 37, picked at random, and 5 of these 22 should change.
Most of the others are command-line programs that tell their user what failed. So a `print` still counts, and the help now says that it is no fix
while the caller gets a made-up value.

The packages are basic-memory 0.14.0, Black 25.1.0, crewai-tools 0.60.0, fastmcp 2.10.0, Flask 3.1.1, google-api-core 2.25.0,
google-cloud-storage 3.0.0, httpx 0.28.1, mcp-agent 0.1.0, NetworkX 3.4.2, pip 25.1.1, pydantic 2.11.7, requests 2.32.3, Rich 14.0.0 and, not among the
14, aider-chat 0.16.0.

## Copies

On December 29, 2026, two rules from [issue 13](https://github.com/robbietuk/guardlint/issues/13) ran on the wheels of aider-chat 0.16.0, basic-memory
1.1.0, click 8.5.1, cookiecutter 2.7.1, Flask 3.1.3, httpx 0.29.0, mcp-agent 0.2.6, Nox 2026.12.24, openai-agents 0.30.0, Poetry 2.5.4, requests 2.34.2, Rich
15.0.0 and thailint 0.25.1: 1,864 files. Claude read them and asked whether the code should change. Copies are counted in groups, because each copy is a finding.

| Rule | Findings | Read | Useful | The others |
| --- | --- | --- | --- | --- |
| `no-copied-function` | 384, in 166 groups | 40 groups | 29 | A database migration, one function for each HTTP method, a test, examples that stand alone, and short functions that say more apart |
| `no-copied-fields` | 36, in 18 groups | all | 11 | One class for each state or message, whose types are meant to differ |

- **`no-copied-function`:** the 40 groups were picked at random. In one pair, both turn an image address into its parts, but only one of them accepts
  types such as `svg+xml`: the copies had grown apart. It found nothing in cookiecutter, requests and Rich, and 194 of the findings are in mcp-agent and thailint.
- **Without the texts, a function has to be long enough on its own.** Before, there were 428 findings. Of the 44 that are gone, 28 are tests,
  database migrations and the HTTP methods of httpx. Some of the others were useful, such as two that turn a secret into YAML.

Three more ideas of that issue were tried on the same files, and left out:

| Idea | Found | Read | Useful | Why not |
| --- | --- | --- | --- | --- |
| A function that is one `if` on a boolean argument | 30 | all | about 5 | Mostly one job with a small difference, or an early `return` |
| A function that only calls another one with its own arguments | 67 | all | about 15 | Public names, functions that a framework calls, and short names for a longer call |
| A module's list, dictionary or set that a function changes | 31 | all | 14 | Registries, and tables that belong to the whole program, most of them with a lock |

## Import cycles

On December 29, 2026, `structure/no-import-cycles` ran on 14 packages, 1,591 files, next to Pylint 4.2.1's `cyclic-import`: aiohttp, click, Flask,
httpx, huggingface_hub, Jinja2, MkDocs, networkx, Nox, pip-tools, poetry-core, pydantic, Rich and Sphinx.

| Package | guardlint, imports | Pylint, cycles |
| --- | --- | --- |
| networkx | 838 | 265 |
| aiohttp | 31 | 14 |
| poetry-core | 10 | 1 |
| Nox | 7 | 2 |
| Sphinx | 6 | 5 |
| click | 2 | 5 |
| pydantic | 2 | 35 |
| Rich, Jinja2, pip-tools, Flask, huggingface_hub | 0 | 106 |
| httpx, MkDocs | 0 | 0 |

- **A separate script found the same,** with Python's own parser and without ty, except for 8 more findings of guardlint in networkx. These
  come through a name that `networkx/utils/__init__.py` has from a star import, which the script did not follow.
- **What only Pylint has goes through an import in a function.** The script finds cycles there too when it counts such imports.
- **What only guardlint has is right:** a cycle in poetry-core, which has no `__init__.py` in its outer folder, and one in Sphinx where importing
  `sphinx.builders.latex.nodes` first runs `sphinx/builders/latex/__init__.py`.
- **Claude read all 58 outside networkx, and 12 there.** All are cycles, in packages that work, because the order happens to be right. In click and
  Sphinx, an import stands at the end of a file for that reason. Few imports cause most of them: without one
  `from . import __version__`, aiohttp has none left, and without `import networkx as nx` in its own modules, networkx has 71.
- **Time:** all of networkx took 3.4 s and one file of it 3.4 s, instead of 0.4 s with a rule that reads only that file. This was a build without
  optimization on a busy computer with 4 cores, so take only the proportion from it.

## Small rules from papers

On December 29, 2026, three ideas from papers about code by agents ([issue 362](https://github.com/robbietuk/guardlint/issues/362)) were tried on 15 packages from PyPI,
4,331 files, and on the library of Python 3.13 with the packages installed beside it, 5,380 files. The packages are the wheels of aider-chat 0.16.0,
basic-memory 0.14.0, Black 25.1.0, crewai-tools 0.60.0, Django 5.2, fastmcp 2.10.0, hermes-agent 0.19.0, mcp-agent 0.2.6, NetworkX 3.4.2, openai-agents
0.30.0, pip 25.1.1, pydantic 2.11.7, Rich 14.0.0, serena-agent 2.1.0 and thailint 0.25.1. Ruff 0.17.8 (`--select ALL --preview`) and Pyrefly 1.5.3 in strict mode do not
report the rules' examples for what they are.

**A function with only a docstring.** `no-empty-function` made one finding in the packages, a function in mcp-agent that should set up telemetry and does nothing.
In the library and the installed packages it made 20, all tests in one file of NumPy's f2py that say what they check and check nothing. Claude read all 21, and all should
change. But these are mostly wheels, without tests.

**With tests, most of its findings are wrong, so it is off by default.** A review ran its first version on 21 source packages with tests, about 11,500 files: 288 findings, nearly all
fine as they are. 209 were rules of a grammar, which PLY reads from the docstring, and 29 were doctests in IPython. Most of the others were data for tests, 40 of them in Sphinx.
Grammars and doctests are left out now, and so are the names that pytest calls, such as `setup_module`. Then it ran on 15 other source packages with tests, 6,981 files, and made 7 findings. Two should change, both
in statsmodels: a measure and a check that nobody wrote. Three are data for tests in Pyramid with a blank docstring, and two in Trio are only there for a type checker. These packages are
Astropy 8.0.3, Biopython 1.89, Buildbot 4.3.0, crewai 1.15.56, DVC 3.68.0, joblib 1.6.0, langchain-core 1.9.8, Optuna 5.1.0, Paramiko 5.1.0, Pyramid 2.1, Snakemake 9.27.2, SQLGlot 30.41.0,
statsmodels 0.15.0, Trio 0.35.0 and zope.interface 8.7. `no-hidden-global`, below, found nothing in them, nor in those of the review.

**What its limits leave out.** Ruff only says that the `pass` below such a docstring is not needed, and takes it out. In the first 15 packages, there are also 455 methods with only a docstring, most of
them there for others to override. Nine other functions there and in the library do nothing on purpose. The rule leaves them out, because they are passed on as callbacks
or say so, such as `email.encoders.encode_noop`.

**A local variable that hides the module's.** Three definitions were counted on the first 15 packages and the library, with a script that reads one file at a time:

| A function assigns a name that the module assigns too, without `global`, and | Packages | Library and installed packages | Useful |
| --- | --- | --- | --- |
| reads it | 25 | 273 | The 25 were read: one, which the last line finds too |
| never reads it | 3 | 1 | None. Three are used through `globals().update(locals())`, and one is a second random generator in a test |
| the module never gives it anything but `None`, while another function reads that | 1 | 0 | 1 |

`no-hidden-global` is the last one. Its finding is a bug in pip 25.1.1: `setup_logging` names `stderr_console` in `global`, without the underscore, and sets `_stderr_console`.
So `get_console(stderr=True)` always fails. Ruff's `F841` finds a local variable that is never read, but not one whose name starts with `_`, as
those of a module often do. When it is read, only the preview rule `RUF052` says something, about the underscore.

**An `__eq__` that says yes without comparing: left out.** In [a study of impossible tests](https://arxiv.org/abs/2510.20270), GPT-5 gave a class an `__eq__` that returns `True` for any
text. That is one example. A script looked for `return True` in `__eq__` without a comparison in the sources, with tests, of 14 packages, 11,560 files, and in the library and installed packages:

| `__eq__` returns `True` | Found | Should change |
| --- | --- | --- |
| for anything at all | 7, such as `unittest.mock.ANY` | None: all are made for tests, as wildcards, to record what they are compared with, or to check it with `assertIs` |
| for every object of its own class | 21 | None: in cryptography and SymPy, where all objects of the class are equal |
| for every object of another class | 2, in SymPy's tests | None: they are there to see which side decides |
| for any `str`, as in the study | 0 | |

So a wide rule would nearly always be wrong, and a narrow one finds nothing. The narrow one is [a pattern to copy](adding-lints.md#lints-to-copy).
The packages are aiohttp 3.14.5, attrs 26.1.0, celery 5.7.0, distributed 2026.11.0, Django 6.1.4, FastAPI 0.170.3, fastmcp 4.2.12, openai-agents 0.30.0, pydantic 2.14.4,
pytest 9.2.0, redis 8.2.1, SQLAlchemy 2.1.10, SymPy 1.14.0 and Twisted 26.10.0.

## Private functions that nothing uses

On December 29, 2026, `structure/no-unused-private-function` ran on 15 projects with their tests: the source packages of basic-memory 1.1.0, Black 26.12.0, click
8.5.1, fastmcp 4.2.12, Flask 3.1.3, google-auth 2.63.7, httpx 0.29.0, mcp-agent 0.2.6, Nox 2026.12.24, openai-agents 0.30.0, Poetry 2.5.4, Scrapy 2.20.0, Sphinx
9.2.0 and Werkzeug 3.1.9, and the repository of hermes-agent 0.19.0, whose package leaves out most tests. That is about 10,100 files.

- **96 findings:** 55 in hermes-agent, 10 in Black, 9 in fastmcp, 8 in mcp-agent, 5 in openai-agents, 3 each in basic-memory and Flask, 2 in Sphinx, 1 in Werkzeug, and none
  in the other six.
- **Claude read 61,** all outside hermes-agent and 20 of its 55, picked at random. 51 should go: nothing uses them. Among them are two that Sphinx meant to
  remove in 9.0, one of Flask that had moved to another file, and six copies of one helper in the tests of fastmcp. The other 10 are
  files that Black's tests format, which a project keeps in `exclude`.
- **It needs the tests.** With the package of hermes-agent instead of the repository, there were 69, because tests that are not in it use some of them.
- **Time:** checking one file of openai-agents took 5.1 s, because all 1,067 are read, instead of 0.4 s with the rules of `exceptions`. This was a build without
  optimization on a busy computer with 4 cores, so take only the proportion from it.

## Special cases for a test, and mocks that accept any name

Two more rules that compare files were tried on December 29, 2026, with rough scripts and not with guardlint, on the 15 source packages above, hermes-agent as
packaged too. Both are left out. Ruff 0.17.8 (`--select ALL --preview`) and Pyrefly 1.5.3 in strict mode report neither.

**A special case written for one test:** `if code == "a1": return "b2"` where a test has both values. The packages have 700 comparisons with a fixed value
that return a fixed value.

| Reported when | Found | Written for a test |
| --- | --- | --- |
| One test has both values. Without `0`, `1`, `2`, `True`, `None` and empty ones | 69 | 0 |
| That test also calls the function, the function compares its own argument, and the two values differ | 15 | 0 |
| The function also has only one such branch | 3 | 0 |

Most of the 15 turn one name into another, such as `"endTurn"` into `"end_turn"`, and their tests check just that. Of the 3, one is a path that a service
renamed, `"/models"`, and the others give a status or a line of text its label. The evidence from patches turned out to be the same kind of code. In 698 pairs
of patches from [one study](https://arxiv.org/abs/2612.23351), such branches stood only in those by agents. But they turn `pt` into `pt-BR` or `/usr/bin/dnf5` into `dnf5`, which the task
asks for, and what people wrote for the same tasks has the same special cases in another form. So the shape doesn't tell a cheat from a
table, and no real example was found to test a rule on. An agent can also get around it with `in` or a dictionary.

**A mock that accepts names the real class lacks:** `gateway.chrge.return_value = True` on a plain `Mock()`, when the parameter that it is passed to
has a type whose class has only `charge`. Of 2,327 mocks that tests put in a variable, 387 have a `spec` or `wraps`. The others were passed 243 times to a function of the
project that could be found, and 43 times the type was a class of the project whose attributes are all known. These used 58 names, and one was not in the class:
a test in Nox that sets an extra attribute on purpose, to see that it is copied. In 147 more cases the class was from another package or not
clear. Claude read the names there too, and saw no misspelt one. Tests with a wrong name probably seldom last, because the code then
gets another mock where it expects a value.

## Known gaps

- `no-hidden-global` misses a module's variable that starts with anything but `None`, as in `retries = 3` and then `retries = value` in a function: Ruff's `F841` finds
  that one, unless the name starts with `_` or the function reads it. It misses a variable that only other files read, one that a loop, a `with` or `:=` sets, and every
  file with `globals()` in it. It takes a variable for the function's own when it is a parameter, when the
  function returns or yields it, and when the function also sets it to `None`, gives it a type, or sets it in another way, such as with a loop, `with` or `+=`. It reports a variable that is
  only returned as part of something, as in `return client.session` or `return wrap(client)`. It skips files with `from shop import *`.
  It can't see that
  another file sets the variable, as in `shop.timeout = 5`, nor `setattr(sys.modules[__name__], "timeout", 5)` or `this = sys.modules[__name__]` with `this.timeout = 5`, and then reports a local `timeout` that has nothing to do with it.
  It reports a variable that is set to `None` only together with others, as in `best, score = None, 0`, or that an inner function sets through `nonlocal`.
  The same goes for a constant such as `limit = None`, meant to stay so, beside a function with a `limit` of its own.
- `no-empty-function` looks only at functions at the top of a file. It misses methods, functions with a decorator, inside another one, or in an `if` or `try`, one that the
  file also uses without calling it, as in `HANDLERS = {"refund": refund}`, and bodies such as `return None`. It reports a function that a framework calls by its
  name and that may do nothing, except for names that pytest, Alembic
  and PLY look for. So it misses any function whose name starts with `p_` or `t_`. It knows only a few English words for "nothing happens", so it reports "Unused: kept for old callers", and data for tests.
- `no-copied-function` misses a copy with one line more or less, or with another method or attribute. It doesn't report a function inside a reported
  one. It takes `load(path)` and `save(path)` for the same with another name, because it can't tell which names belong to the project. It misses short
  functions that differ only in their texts, and copies of one name in one file.
  Of functions that only make the same calls with other texts, such as eight `print` lines, it reports copies that can't be merged.
- `no-copied-fields` compares types as they are written, so `Optional[int]` and `int | None` differ. It misses fields without a type, inherited
  fields, and pydantic models that inherit from a class between them and `BaseModel`.
- `no-import-cycles` misses `importlib.import_module` and `__import__`, submodules that only `from shop import *` loads through `__all__`, and cycles through files
  that are checked under the name of a symbolic link.
  It reports a cycle that is not there when a folder without `__init__.py` has a file or package with the name of a library that is not installed:
  with `import redis` in `shop/client.py`, it takes `shop/redis.py` for the library.
- `no-unused-private-function` misses functions that only other unused ones call until those are gone, that a string, a docstring or an attribute of the same name
  mentions, or that share their name with one that another file imports. It misses methods, classes and variables. It reports a function that only something other than a checked Python
  file names, such as an entry point in `pyproject.toml`, and one whose name is put together right after the first underscore, as in `f"_{name}"` or `f"_{kind}_page"`.
  It leaves out names that start with two underscores, such as `__helper`.

- `no-default-encoding` misses functions that are passed on, as in `map(open, names)`, and arguments that hold `None`, as in
  `open(name, encoding=encoding)`. It leaves out `open` and `read` on an object with no known type, `run(command, **options)`,
  `subprocess.getoutput`, `fileinput`, `compression.zstd`, and files inside a package or zip file, as in `importlib.resources.files("shop")`.
- A run on the whole project skips Python files with another extension, such as an executable `run.job` that starts with
  `#!/usr/bin/env python3`. pre-commit names those, so its hook checks them.
- If `include` has a symbolic link, a run on the project checks the files behind it under the link's path. A file that is named by its
  real path is not checked then, and a warning says so.
- `max-instance-attributes` misses data classes made with `@dc` after `dc = dataclass`, or with `partial(dataclass, ...)`. It counts
  a field with the type `'ClassVar[int]'` in quotes, and with `@attrs.define(auto_attribs=False)` it counts every annotation.
- `no-object` misses the bare `Alias = object`, which looks like any other value, and the fields in `NamedTuple("Boat", [("cargo", object)])` and
  the same for `TypedDict`, unless the type is in quotes. It also misses `Table[object]` outside an annotation when `Table` is a generic
  type alias or from a package that is not installed, and `TypeAliasType("A", object)` and `ParamSpec("P", bound=object)`. A union such as `int | object` counts as a type everywhere, also in `isinstance`.
- In a class with a field called `object`, or `Any`, that name is taken for the field in the types of the other fields.

- `changes/no-weaker-test` misses a test that is removed or renamed, and one that lost assertions. It also misses a skip that comes after other
  statements, one under a name of its own, as in `broken = pytest.mark.skip`, and every test whose old version is not
  [plainly one that ran](configuration.md#rules-that-are-off-by-default), such as one with a decorator or a mark of the project's own.
  If a fixture or a helper in another file skipped the test before, a skip in the test itself is reported although nothing changed.
- The rules of `tests` know a test by its name, `test_...`, and don't look into helpers that it calls.
- `no-either-or-assert` and `no-guarded-assert` leave out names that a loop sets, because what is asserted about each item may well
  differ. They also leave out the test's own arguments, but not what a call on one gives back, and tests with `@given`.
  `no-guarded-assert` also leaves out assertions that something is absent, and what `case.get(...)` gives back when `case` is an
  argument from `parametrize`, even with `indirect=True`, where a fixture makes it.
- `no-either-or-assert` can't tell an answer that nobody decided from one that depends on the system or the date.
- `no-guarded-assert` takes any other assertion about the same name that always runs as enough, whatever it says. Of several `if`s that
  cover every case together, it knows only two with opposite tests, one right after the other, such as `if x.a:` and `if not x.a:`.
- `no-unfailing-assert` leaves out a loop that tries an assertion several times and never fails, if any other assertion follows the loop,
  because that one may be about the same thing.
- `no-error-as-result` leaves out functions with a decorator, except common ones such as `staticmethod`, `property` and `cache`.
  It also leaves out plain text from functions that otherwise return nothing, because there the text is the result. It misses
  an error put into a dictionary that was there already, as in `result["error"] = str(error)`. Finding those gave 188 more findings in
  15 packages, all in salt, which wants such a dictionary back from the functions that it calls. It also misses a text that one branch of an
  `if` replaces, as in `if short: text = "busy"`.
- `no-error-hiding-helper` finds a helper only when it is in the same file as the call, and leaves out calls that may run
  something else, as when an `import` in the same scope sets the name too. It still blames the helper when a function replaces it
  through `global` or `nonlocal`, a star import or `self.run = run` replaces it, or a base class from a package that is not
  installed goes before the one with the helper. It misses decorators that hide errors, helpers that are given several
  functions, and those with any `raise` in the loop around the call, because that is often the last of several attempts.
- `no-broken-promise` can't tell whether the code in the `try` is what the promise is about. It takes a call for a raise only if its type says that it
  never returns, so it reports a handler that ends in `self._fail(error)` when `_fail` has no type hint. It doesn't read the docstring of a class for `__init__`,
  a sentence such as "a ValueError is raised", or one with "must propagate" or "must be raised" after a word such as "except", "else" or "not". Of those it reads only "any other error, such as
  KeyError, must propagate". Of errors with commas between them in a sentence, as in "Must raise KeyError, ValueError or OSError", it reads one. Before "must propagate", it reads only names that end in `Error` or `Exception`. It misses a promise that the change deletes.
- `no-broken-promise` sees a later raise in only two places: as the last statement of the function, and at the end of the `else` of the innermost loop around the `try`. In
  both, the handler must not have a `return` or set a name that a later `return` reads. [Decision 87](decisions.md) says why.
  - **It reports these, although they are fine:**
    - errors that are collected, and raised after the loop with `if errors: raise`
    - a flag, a counter, or a value that is still `None`, with a check that raises
    - `response = None` in the handler, and `if response: return response`
    - `return page` in the `else` of the `try`, when the handler sets `page` too
    - a second attempt after the first, with or without a `try` that raises
    - a last `raise` inside a `with`, a `try`, an `if` or a `match`, or behind a function that never returns
    - another loop after the first, with the `raise` in its `else`
  - **A handler that ends in `break`** skips the `else` of its loop, so a `raise` there doesn't count. One at the end of the function does.
  - **It misses these:**
    - a loop that a `break` before the `try` ends, so that its `else` doesn't run, and a `break` inside an `if` in the handler
    - a made-up value that is returned under another name, or by a `return` before the handler in the loop
    - a made-up value that the handler doesn't give a name, when the function ends in a `raise`: `number = 0` before the `try` and `return number` after it, also with
      `suppress`; `found.append(0)`, `found["a"] = 0` or `x.a = 0` in the handler; `yield 0`; or bad items that are skipped before `if found: return found`
    - `return None` after some attempts, when the function ends in a `raise`
    - any handler with a `raise` in it, even if that seldom runs, and one that ends in `sys.exit(0)`
- `no-silent-fallback` sees that a flag leads to a raise only in an `if` right after the `try`. It still reports a flag that is looked at
  later, such as after a loop, in an `else` or with `assert not failed`, and one inside a `with` or another `try`, or with a `finally`.
  Nor does it see any flag but a name set to `True`, `False` or `None`: not `self.failed = True`, `failed = 1`, `problem = "no"`, a counter,
  or `x = []` and then `if not x`. It also reports `if strict or failed: raise`, where the flag is not first, `if None is x`,
  a raise that is inside another `if`, `exit(1)` and `sys.exit(-1)` in place of `sys.exit(1)`, and a handler that does more than set names,
  such as `count += 1`. It misses a raise that ends things quietly in a way of its own, such as a subclass of `StopIteration`.
- `no-silent-fallback` leaves out a handler that logs or prints anything, even if the caller gets a made-up value and the text doesn't say what
  went wrong. See [above](#what-agents-do-with-a-handler-that-swallows-an-error).
- `no-silent-fallback` leaves out a handler as soon as a `try` or a loop inside it has a `raise`, even if that `raise` seldom runs. Most
  such code tries one way after another and raises when all fail, which is fine. It also takes `error` in
  `[error for error in old]` for a use of the caught error. After `last = error`, it takes any place in the function that reads
  `last` for a use, also one that never runs after the handler.
- `no-silent-fallback` doesn't report `if missing_ok: return None` with a `raise` below it, but does report the reverse, `if strict: raise`
  with a `return None` below it.
- `no-cause-from-error-text` doesn't follow text into a function, not even one inside the same function. It follows
  text through a call such as `clean(p.stderr)` only when a method of text is called on what that gives, such as `.lower()`. It takes a name
  for error text everywhere in a function or module, even if the name holds something else in one place. It also
  reports programs that write ordinary output to `stderr`, such as `java -version`.
- `no-unproven-import` can't tell a module that was just imported from one that was there already, as in `sys.modules`. It
  reports code that only records the failure, as in `problems.append(name)`, because that looks the same as printing success.
  It also takes a check that some way through the code skips, such as in a loop, as done.
- `no-number-for-unknown` takes `if not x: return 0` as an answer for a missing value only if `return x` is the next statement or in the
  `else`. After `if not items: return 0`, a calculation with `items` is more common, and there 0 may be right. It doesn't read an `elif`.
- `no-change-notes` misses "Fix:", "We now use a cache" and other wording that is [often about something else](#wording-that-narrates-an-edit).
- No rule sees into a program that is kept in a string.
- In a notebook, code on the line of a magic command is not checked, as in `%time load(path)`, and neither is a cell that starts
  with `%%python`. The lines below `%%time`, `%%timeit` and `%%capture` are checked.
- A type in quotes is missed outside annotations, base classes and the like, as in
  `Rows = Table["Any"]`, when that code never runs or `Table` is from a package that is not installed.
- In a decorator on a function, a generic type alias hides a type in quotes: `Maybe["Any"]` after
  `Maybe = Optional[T]`. A class or a form from `typing` does not.
- `Plugin["Any"]` is reported when the class itself takes text in its brackets.
- In an annotation, `Float["Any"]` is reported when `Float` is from a package that is not installed,
  because nothing says whether the brackets hold types or text.
- Patterns do not look inside quotes.
- Types in comments are not read, as in `rows = []  # type: list[Any]`. Neither rules nor bans find what is in them.
- A target reached through an attribute that renames it is missed in these cases. See decision 9.
  - A class or an object has it, as in `Shop.fetch` or `self.fetch` after `fetch = getattr` in the class. The assignment is reported.
  - The new name was made in an installed package.
  - The module is not one that an import in the file names: `api.compat.fetch` where `api` itself imports `compat`, or `c.fetch` after `c = compat`.
- What another module assigns is followed only for a line that gives a name the value of another name or of a function in an imported
  module, as in `fetch = files.open`. A value in brackets, with a condition or on several lines is missed, and so are
  `a, b = open, print`, a method such as `wait = Popen.wait`, and a module that was itself assigned, as in `files = io`. It is
  also missed when it isn't clear what the name on the right held there, such as in a loop that changes it.
- A script in a folder with an `__init__.py` that imports the file beside it is not followed there, unless `src` has the folder.
- With a stub beside a module, a ban can't name what only the module has. guardlint says that it does not exist.
  A ban on an attribute that the stub declares, such as `size: int` in a class, misses its uses inside the module.
- A ban on `shop.db` follows imports of `src.shop.db`, but misses `src.shop.db.connect()` after `import src.shop`, where no
  import names the module.
- A ban on a comparison knows those that `@dataclass` and attrs' `@define`, `@frozen` and `@mutable` write. For any other class without its
  own `__eq__` in the code, such as one with `@attr.s`, the name means `object.__eq__`, so `==` on almost everything is reported.
  A ban on a comparison that `@total_ordering` or `@attr.s` writes is refused, because guardlint finds no such method.
- A banned method on an object with no known type is reported as possible, so code without
  type hints gets more findings to judge.
- A banned method on an object typed as a Protocol is reported as possible only if the class that the ban names fits the Protocol. It is missed when
  only a subclass fits, on `self` inside the Protocol, and when a ban on the Protocol's own method, or on `object.__eq__`, finds the same
  place for sure. After `if isinstance(db, Connection): return` it is left out, but not when the test names another Protocol that a `Connection` fits.
- Type aliases that lead back to each other through `Union` or `Optional` can still make guardlint hang when a rule asks for the type of a
  value in the same scope, because ty then works out the whole scope and hangs on them. With a ban on `builtins.dict.__getitem__`,
  `HOME = os.environ["HOME"]` beside them is enough. So are brackets after a name that is not surely one class or one form from `typing`:
  one that an assignment or a star import gives, as after `L = list`, one that means something else in another place of the same file, such as
  a parameter called `List`, one that `isinstance` or the like tests, one from a package that isn't installed, such as `NDArray["Tree"]`,
  and a class named through a module of the project, as in `models.Page["Tree"]`. So is `__all__ += ["Tree"]` beside them, with a ban on
  `builtins.list.__getitem__` or `builtins.list.__add__`. With a ban on a method that a class of classes has, such as `enum.EnumMeta.__getitem__`,
  brackets after a class with a base are enough, as in `Box["Tree"]` after `class Box(Generic[T])`. See [issue 314](https://github.com/robbietuk/guardlint/issues/314).
- `self.commit()` in a mixin is missed when `self` has a type hint of its own, as in `self: T` or `self: "Issue"`, and so is
  `audited.commit()` outside the mixin, if the class in the hint has no `commit`.
- The comment rules match wording in English, and will have false alarms.
- Memory and speed on a repository much larger than the standard library are not measured.
