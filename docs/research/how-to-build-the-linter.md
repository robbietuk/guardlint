# How to build the linter

December 23, 2026

## Recommendation

Build a Rust command-line tool on Ruff’s parser and ty’s type engine, with rules in config first and Python plugins second. The tests for this report found no technical blocker.

- **Core with plugins: yes, but plugins come second.** Bans, code patterns and regex cover most of the rules discussed so far, and an agent can write them in a few lines. Plugins are for the rest.
- **Write plugins in Python, run in a separate process.** Your team and your agents already write Python. Calling them from Rust added about 0.03 to 0.09 seconds on a million lines.
- **Match what a name refers to, not how it is spelled.** This is the reason to build anything: Ruff, ast-grep and Semgrep can’t do it reliably, and Pylint can but is slow.
- **Run beside Ruff, not instead of it.** Ruff keeps formatting and its 900-plus standard rules. This tool holds only the rules that are yours.
- **Keep the rule format independent of the engine.** If Astral ships a type-aware linter with custom rules, you keep the rules and swap what runs them.

The main cost is maintenance: Ruff’s and ty’s libraries carry no stability promise, so each upgrade is a deliberate piece of work.

## What to build and what to leave alone

Only four kinds of rule are worth building. Good tools already cover the others.

| Kind of rule | Example | Who should do it |
| --- | --- | --- |
| Banned names, including aliases | `getattr`, `setattr`, `requests.get` | This tool |
| Banned methods on a type | `commit()` on a database session, but not on your own class | This tool |
| Banned code shapes | `except Exception: pass` | This tool |
| Banned text or layout | Comments that say “for backwards compatibility” | This tool |
| Standard style and formatting | Import order, unused variables | Ruff |
| Type errors | Wrong argument type | Your type checker |
| Which module may import which | UI code may not import the database layer | [import-linter](https://import-linter.readthedocs.io/en/stable/contract_types/) for now |
| Spelling | `recieve` | [typos](https://docs.rs/crate/typos/latest) |

### Ways to build it

The third option is the only one that covers your examples at a speed that suits pre-commit.

| Option | For | Against |
| --- | --- | --- |
| Combine Ruff, ast-grep and import-linter | Nothing to build | Misses aliases and flags look-alikes; three rule formats |
| Write Pylint checkers | Caught every `getattr` case; pure Python | 3.2 s on 54,000 lines, against 0.07 s for the Rust test; missed the typed `commit()` ban |
| **Rust, on Ruff’s and ty’s libraries** | Caught every case; about 2 s for a million lines | Libraries change without notice |
| Rust, on ast-grep | Good pattern language, ready made | No names or types, so it would need a second parser |
| Fork Ruff | All of Ruff’s machinery | You carry a very large, fast-moving codebase |

Pylint is the fallback. If you only ever want a handful of rules on small repos, writing Pylint checkers is less work than building this.

## How it works

Every rule shares one read of each file, and the slower steps run only when a rule needs them.

```text
Python files (changed files in pre-commit, all files in CI)
Rules in your repo (each with a message, examples and paths)
        |
        v
Core, one Rust program
  - reads each file once with Ruff's parser, shared by every rule
  - works out names and types with ty's engine, only where a rule asks
        |
        +--> text rules: regex, limited to code, comments or strings
        +--> pattern rules: a snippet of Python with blanks in it
        +--> ban rules: a function, class or method, by what it is
        +--> Python plugins: separate process, sent only matching code
        |
        v
Report: drops recorded exceptions, then prints for the agent, GitHub or SARIF
```

Five design choices matter most:

1. **Look up the ban, not just the code.** At start-up the tool works out what `requests.get` really is, then compares each use with that. In the test this caught an alias, a renamed import, and a method called through a subclass.
2. **A ban that points at nothing is an error.** Otherwise a typo in a rule silently turns it off.
3. **Rules say what they want.** A plugin asks for, say, calls to `getattr`, and the core sends it only those. RuboCop does this, and it is what keeps Python plugins cheap.
4. **One thin layer touches Ruff’s and ty’s code.** Rules and plugins see our own small set of types, so an upgrade changes one place.
5. **An unknown type is reported honestly.** If a parameter has no type, the tool can’t tell whose `commit()` it is. Each rule chooses whether to stay quiet or flag it.

## Writing a rule

A rule is a few lines of TOML with a message that tells the agent what to do instead. The syntax below is a proposal.

```toml
[[ban]]
id = "no-dynamic-attributes"
names = ["builtins.getattr", "builtins.setattr", "builtins.hasattr", "operator.attrgetter"]
message = """Dynamic attribute access hides mistakes from the type checker.
Use the attribute directly. If the type is unknown, add a Protocol or isinstance check."""
allow_in = ["src/plugins/loader.py"]
bad = ["getattr(user, 'name')", "from builtins import getattr as g; g(user, 'name')"]
good = ["user.name"]

[[pattern]]
id = "no-swallowed-exceptions"
match = """
try:
    $BODY
except Exception:
    pass
"""
message = "Do not catch and ignore. Handle the specific error, or let it propagate."

[[text]]
id = "no-compat-comments"
regex = "(?i)backwards? compat"
in = "comments"
message = "Delete the old path instead of keeping it alongside the new one."
```

- **Examples are tests.** The `bad` and `good` lines are checked by a test command, so a rule that catches nothing fails before it is merged.
- **Ban the escape routes too.** An agent told not to use `getattr` may reach for `attrgetter`, `vars(user)` or `user.__dict__`. The tool should ship a starter set that covers these together.
- **Bans can have exceptions by place.** Lauren Tan’s team bans `useEffect` in product code but allows it inside chosen framework code; `allow_in` does the same.

### When config is not enough

A plugin is a Python function that says which code it wants to see. This one stops patient records reaching the logs, which needs the type of each argument:

```python
@rule(calls=["logging.Logger.info", "logging.Logger.error"])
def no_patient_in_logs(call: Call):
    for arg in call.args:
        if arg.type.is_subclass_of("app.models.Patient"):
            yield arg.report("Log patient.id, never the patient record.")
```

This follows PHPStan’s [rule interface](https://phpstan.org/developing-extensions/rules): one part names the code it wants, the other checks it with type information to hand. mypy’s plugins are a weaker model, because they mostly [change types](https://mypy.readthedocs.io/en/stable/extending_mypy.html) rather than add rules.

## What plugins should be written in

Python in a separate process is the best fit, because its speed cost is small and it is the easiest to write and install.

I ran the same small rule four ways over CPython’s standard library: 978,339 lines, of which 1,368 calls are to `getattr`. Reading and searching the files took about 0.16 s before any plugin ran.

| Plugin runs as | Added time, only `getattr` calls sent | Added time, all 385,168 calls sent | Catch |
| --- | --- | --- | --- |
| Rust, compiled in | under 1 ms | about 1 ms | Every rule change means rebuilding the tool |
| **Python, separate process** | 33 to 85 ms | about 390 ms, or 140 to 220 ms with four processes | Slowest if a plugin asks for everything |
| Python, inside the Rust program | 1 ms, plus about 40 ms once to start | 64 to 101 ms | Tied to one Python version; a plugin crash takes the tool down |
| WebAssembly | 37 to 49 ms | about 85 ms | Authors need a compiler toolchain, usually Rust |

- **Filtering matters more than the language.** Sending only matching code makes the separate process about as fast as WebAssembly.
- **Compiled Rust plugins loaded at run time are ruled out.** Go’s golangci-lint [recommends against](https://golangci-lint.run/docs/plugins/go-plugins/) its own version of these, because versions must match exactly.
- **WebAssembly can come later.** It is worth adding only if you want to run plugins you don’t trust, since it can be sandboxed.
- **What was not measured:** the rule was trivial and was sent only names, arguments and line numbers. A plugin that asks for types will cost more.

## Pre-commit, CI and coding agents

The same command runs in all three places, and it is fast enough for each. These times are for six bans and two patterns on 4 cores, each run starting from nothing:

| Files checked | Time |
| --- | --- |
| 10 | about 0.1 s |
| 50 | about 0.2 s |
| 1,851 (all of CPython’s library) | about 2 s |

- **Install:** publish it as a Python package holding the Rust program, using [maturin](https://github.com/pyo3/maturin). Then `uv` or `pip` installs it and nobody needs Rust.
- **Pre-commit:** check only the changed files, with one process at a time (`require_serial`), because the tool already uses every core. [pre-commit](https://pre-commit.com/) hides unstaged changes while it runs, so the tool sees what will be committed.
- **CI:** check the whole repo. A change in one file can alter a type in another, and a changed-files check would miss that.
- **Coding agents:** run it in the stop hook, so it checks every turn. In Claude Code, a stop hook that [exits with code 2](https://code.claude.com/docs/en/hooks) keeps the agent working. The output should be short and give the file, line, rule and fix.

### The tool must find your project’s packages

This is the easiest thing to get wrong. pre-commit installs each Python hook separately from your project, so the tool won’t see your packages unless it looks for them. In the test, the bans on `requests`, SQLAlchemy, Pydantic and NumPy all stopped working without the project’s environment. Built-in and standard library bans still worked.

The tool should find the project’s `.venv` itself. If a package isn’t installed, it should fall back to matching the import by name, and say that it did.

### Adopting it without cleaning up first

- **Record what exists.** A committed file counts today’s violations per file and rule, as [ESLint](https://eslint.org/blog/2025/04/introducing-bulk-suppressions/) does. New ones fail, and counts can only go down.
- **Exceptions need a reason.** An inline exception must name the rule and say why. One that no longer matches anything is an error.
- **Agents shouldn’t loosen the rules.** Put the rule files and the recorded counts under code-owner review, so an agent can’t pass by editing them.

## Build plan

Each stage is useful alone, and the first three end with a test that decides whether to go on.

1. **Collect rules.** List 10 to 20 rules you want, from past review comments, with a bad and a good example of each. *Go on if* at least a third can’t be done by Ruff, ast-grep or import-linter. If fewer, use those tools and stop here.
2. **Bans.** The command-line tool, the TOML file, name and type bans, path exceptions, inline exceptions, and rule tests. *Go on if* it finds every planted case in one real repo and you agree with its other findings.
3. **Pre-commit and CI.** The Python package, finding the project’s environment, the recorded violations file, and GitHub output. *Go on if* it stays under a second on a normal commit and nobody switches it off.
4. **Patterns and text rules.** Python snippets with blanks, regex limited to comments or strings, and simple fixes marked safe or unsafe.
5. **Plugins.** The Python interface, run in a separate process. *Build this only if* some of the collected rules still don’t fit. By then those rules will show what the interface needs.
6. **Agent support.** A skill that turns a repeated review comment into a rule with examples and opens a pull request for you to approve.

Other languages come after that. The rule format and reporting carry over, but each language needs its own parser and type engine, so “generalized” should first mean general rules, not many languages.

## Risks

| Risk | What I found | What to do |
| --- | --- | --- |
| Ruff’s and ty’s libraries change | 24 releases since June 24, 2026, with [no stability guarantee](https://docs.astral.sh/ruff/versioning/). My test program needed one line changed to compile against a version 5 releases older, and two lines for one 10 releases older | Pin exact versions, commit the lock file, upgrade monthly in its own pull request |
| Loosely pinned dependencies break the build | The two older versions would not build until I pinned a library they depend on, salsa | The same lock file |
| Astral ships its own type-aware linter | [ty 1.0](https://astral.sh/blog/ty-1.0) on December 1 named type-aware linting as something its engine could support, with no date and no mention of custom rules | Keep the rule format separate from the engine |
| Code without type hints | `commit()` on an untyped parameter was missed | Let a rule flag unknown types; add a type checker’s strict mode |
| Memory | About 720 MB on the million-line run, and about 50 MB on 10 files | Fine for CI; watch it on very large repos |
| Too many false alarms | Not tested on your code | Stage 2’s test on a real repo |

Ruff’s and ty’s libraries are under the MIT licence, so a private or commercial tool can use them.

## Decisions for you

- [ ] **Approve the approach:** Rust on Ruff’s and ty’s libraries, config rules first, Python plugins second.
- [ ] **Choose the first repo.** A typed Python repo with a history of review comments is best, because it supplies both the rules and the test.
- [ ] **Choose private or open source.** I suggest private until stage 3, since the rule format will change.
- [ ] **Choose a name.** The package name has to be free on PyPI.

## Tests and sources

The tests were throwaway programs, run on December 23, 2026 with Rust 1.100.1, version 0.0.25 of Ruff’s and ty’s libraries, and 4 cores. The programs are not part of this repository.

- **Third-party bans:** one file with nine planted cases across `requests`, SQLAlchemy, Pydantic, NumPy, the standard library and one code pattern. All nine were caught, and the harmless look-alikes were not flagged. A tenth case, on an untyped parameter, was missed as expected.
- **Limits:** the test files are small and written for the purpose. They show that the approach works, not how accurate it is on real code. Text rules, fixes and recorded violations were not built.
- **From the earlier research:** the comparison with Ruff, ast-grep, Semgrep and Pylint, and the summary of each tool, are in [How linters take custom rules](how-linters-take-custom-rules.md).
- **From the talk:** the `useEffect` example is from Lauren Tan’s [All Code Is Slop (Except Mine)](https://ai.engineer/talks/O_zcc6Xl12g-all-code-is-slop-except-mine).
