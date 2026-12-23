# How linters take custom rules: a survey

December 23, 2026

A Rust linter for custom Python rules is feasible, and no existing tool covers the whole need. In a test on banning `getattr`, a 75-line Rust program built on Ruff’s and ty’s published code caught every case with no false alarms. Ruff, ast-grep and Semgrep each missed some or flagged correct code.

This is the research for the analysis and report to build on. It covers what each tool does, not the final design.

## What the survey points to

1. **Most custom rules are bans, and a ban needs config, not code.** Clippy, C#’s BannedApiAnalyzers, Ruff’s `banned-api` and PHPStan’s disallowed-calls all use a list of names, each with a message.
2. **Good bans match what a name refers to, not its spelling.** Clippy, BannedApiAnalyzers and PHPStan do this, so an alias doesn’t escape and an unrelated method with the same name isn’t flagged.
3. **Rule authors want three levels:** a regex, a code pattern, and real code for the rest. Biome started with patterns only and has since added JavaScript plugins as a preview.
4. **Compiled plugins are painful.** golangci-lint recommends against its own `.so` plugins, because versions must match exactly. The alternatives are building plugins into a custom binary, or running them in a scripting language.
5. **Newer type checkers have dropped mypy-style plugins.** ty and Pyrefly build support for popular libraries in instead.
6. **Rollout features decide adoption.** ESLint, ArchUnit and PHPStan can all record existing violations so only new ones fail.

## Side by side

| Tool | Language | Custom rules are | Knows types | Existing violations |
| --- | --- | --- | --- | --- |
| Ruff | Python | Settings only, no plugins | No | Inline comments |
| Pylint | Python | Python classes | Partly, by inference | Inline comments |
| Flake8 | Python | Python packages | No | Inline comments |
| Fixit | Python | Python classes in the repo | Not tested | Inline comments |
| mypy | Python | Python plugins that change types | Yes | Inline comments |
| import-linter | Python | Config contracts, or Python | No, imports only | Listed exceptions |
| ast-grep | Many | YAML patterns | No | Inline comments |
| Semgrep | Many | YAML patterns | Partly | Inline comments |
| ESLint | JS/TS | JavaScript, or selectors in config | With typescript-eslint | Suppressions file with counts |
| Oxlint | JS/TS | JavaScript, core in Rust | Not for custom rules | Not checked |
| Biome | JS/TS | GritQL patterns or JavaScript | Names, not types | Inline comments |
| Clippy | Rust | Ban lists in config | Yes | Inline attributes |
| golangci-lint | Go | Go modules built into the binary | Yes | Not checked |
| BannedApiAnalyzers | C# | One line per ban | Yes | Not checked |
| Error Prone | Java | Java classes | Yes | Not checked |
| ArchUnit | Java | Unit tests | Yes, from compiled classes | Violation store |
| clang-tidy | C/C++ | Queries in config (experimental) | Yes | Not checked |
| RuboCop | Ruby | Ruby classes with node patterns | No | Not checked |
| PHPStan | PHP | PHP classes, or ban config | Yes | Baseline file |
| SwiftLint | Swift | Regex in config | No | Not checked |

## What Lauren Tan’s talk adds

The talk is [All Code Is Slop (Except Mine)](https://ai.engineer/talks/O_zcc6Xl12g-all-code-is-slop-except-mine) ([video](https://www.youtube.com/watch?v=O_zcc6Xl12g)). The parts that matter for a linter:

- **Every correction becomes a check.** The team went from 7 lint rules in July to 167 by November 1, so writing a rule has to be cheap.
- **The error message is the instruction.** It should point the agent at the root cause.
- **Bans can have exceptions by place.** `useEffect` is banned in product code and allowed inside selected framework APIs, so a rule needs path scoping.
- **Rules cover structure too.** Imports between the two halves of the Electron app are blocked in both directions.

Evidence that prose rules are weaker is early but consistent. In [one study](https://arxiv.org/html/2611.04367v1), Sonnet 5 followed the same policy between 17% and 72% of the time depending only on its wording. A [six-week case study](https://arxiv.org/html/2610.32578) of one repository found that agents fixed pre-commit failures immediately, while prose rules did not reliably change behaviour.

Small tools aimed at this already exist. [anti-slop-py](https://github.com/TinyFrontier/anti-slop-py) has 15 Python rules against weakening types, but no type awareness and no plugin interface: you edit your own copy.

## Test: banning `getattr` in Python

I wrote one file with four uses of the built-in `getattr` and two look-alikes, plus a ban on `commit()` for database connections only. Each tool got the most direct rule it supports.

| Case | Ruff 0.17.8 | ast-grep 0.51.4 | Semgrep 1.190.0 | Pylint 4.2.1 + custom checker | Rust test |
| --- | --- | --- | --- | --- | --- |
| `getattr(o, name)` | Missed | Caught | Caught | Caught | Caught |
| `builtins.getattr(o, name)` | Caught | Missed | Caught | Caught | Caught |
| `from builtins import getattr as g`, then `g(...)` | Caught at the import | Missed | Caught | Caught | Caught |
| `look = getattr`, then `look(...)` | Missed | Missed | Missed | Caught at the call | Caught |
| A local function named `getattr` (fine) | Correct | False alarm | False alarm | Correct | Correct |
| A method named `getattr` (fine) | Correct | Correct | Correct | Correct | Correct |
| `conn.commit()` on a `sqlite3` connection | Missed | Caught | Missed | Missed | Caught |
| `repo.commit()` on our own class (fine) | Correct | False alarm | Correct | Correct | Correct |

- Ruff’s `banned-api` setting covers imported names, not a bare built-in. Its B009 and B010 rules only cover `getattr` and `setattr` with a fixed attribute name.
- A broader ast-grep rule that matches the bare word `getattr` finds the missed cases, but also flags the look-alikes. Its [FAQ](https://ast-grep.github.io/advanced/faq.html) confirms it has no scope or type information.
- This is one small file, so it shows what kinds of case each tool handles, not overall accuracy.

## Rust: does it work?

Yes. Ruff’s parser and ty’s type engine are now [published as Rust libraries](https://github.com/astral-sh/ruff/pull/26271), so a new tool can use them without copying code. The test program uses both, and works out what every name refers to.

| Run on | Files | Lines | Parse and match by spelling | Resolve every name |
| --- | --- | --- | --- | --- |
| Pylint’s source | 189 | 54,000 | 0.01 s | 0.07 s |
| Python’s standard library | 5,367 | 2.26 million | 0.23 s | 2.1 s |

On the standard library, ast-grep took 2.6 s with three rules, Semgrep 12.2 s with three rules, and a full ty check 5.1 s. The tools did different work, so read these as rough scale only. All ran on 4 cores.

The costs:

- **The libraries are unstable by policy.** [Ruff’s versioning page](https://docs.astral.sh/ruff/versioning/index.md) gives them no stability guarantees, and a new version comes with every Ruff release. We would pin one version and keep all use of it behind a thin layer of our own.
- **They need a very recent compiler:** Rust 1.98 or later.
- **Building is slow at first:** about 2.5 minutes from scratch, for a 44 MB program.
- **The test skipped real work:** third-party packages, config, suppressions, fixes and output formats.

## Python tools

### mypy

- **How plugins work:** [a plugin](https://mypy.readthedocs.io/en/stable/extending_mypy.html) is a Python file or installed module listed in mypy’s config. It has an entry function that returns a `Plugin` class.
- **What they can do:** mypy offers about a dozen hooks, such as “this function was called” or “this class has this decorator”. For each one it asks the plugins in order and uses the first that answers.
- **What they are for:** changing the types mypy works out, for libraries that types alone can’t describe. They can report errors, but they are not a general rule system.
- **Limits:** the docs call the plugin system experimental, with no promise of backwards compatibility. Plugins must not keep global state, because results are cached.
- **Worth borrowing:** a small set of named hooks, so the core only calls a plugin for what it asked about.

### ty and Pyrefly

- **Plugins:** neither runs mypy plugins. [Pyrefly](https://pyrefly.org/en/docs/migrate/mypy/plugins/) builds in Pydantic, Django and attrs support, and [ty](https://docs.astral.sh/ty/coming-from-mypy-or-pyright/index) builds in support for a few popular libraries.
- **Status:** [ty 1.0](https://astral.sh/blog/ty-1.0) came out on December 1, 2026. Astral says it can now start exploring type-aware linting, but gives no date.
- **What it means for us:** a type-aware linter from Astral is the most likely thing to overtake this project.

### Ruff

- **Custom rules:** none. The [FAQ](https://docs.astral.sh/ruff/faq/) says plugins are within scope but not supported yet.
- **How it is built:** over 900 rules are compiled in, one function each. A single pass over the parsed file works out names and scopes, then calls the rules that are switched on for each kind of code. Separate passes handle raw lines, tokens, imports and file names.
- **Nearest thing to a ban list:** `banned-api`, a table of names with a message each.
- **Worth borrowing:** one shared pass for all rules, rules grouped by what they need, safe and unsafe fixes, and its output formats, including GitHub and SARIF.

### Pylint

- **Custom rules:** [a checker](https://pylint.readthedocs.io/en/stable/development_guide/how_tos/custom_checkers.html) is a Python class that works on raw text, tokens or parsed code. It is loaded with `--load-plugins`.
- **Strength:** it infers what a name refers to, so it caught every `getattr` case in the test.
- **Weakness:** speed. My one-rule checker took 3.2 s on Pylint’s own source with 4 processes, against 0.07 s for the Rust test.

### Flake8

- **Custom rules:** Python packages that [register a code prefix](https://flake8.pycqa.org/en/7.3.0/plugin-development/registering-plugins.html), such as `ABC`.
- **Worth borrowing:** prefixes keep rule names from clashing. The docs warn that a duplicate can silently disable a plugin, so ours should fail loudly instead.

### Fixit

- **Custom rules:** [Meta’s linter](https://fixit.readthedocs.io/en/stable/index.html) is built around rules that live in the repo, next to the code they check.
- **Tests:** each rule class carries its own `VALID` and `INVALID` examples.
- **Exceptions:** `lint-ignore` marks a deliberate exception and `lint-fixme` marks something to fix later.
- **Worth borrowing:** both of those. [Rattle](https://pypi.org/project/rattle-lint/2.5.2/), a fork, also ships a skill that teaches agents to write rules.

### import-linter

- **Custom rules:** [contracts in config](https://import-linter.readthedocs.io/en/stable/contract_types/), such as layers, forbidden imports, and independence between modules. You can write new contract types in Python.
- **Worth borrowing:** a listed exception that no longer matches anything is an error, so old exceptions get cleaned up. Each contract can also carry its own guidance text.

## Tools that cover many languages

### ast-grep

- **Custom rules:** [YAML files](https://ast-grep.github.io/guide/project/lint-rule.html) with a pattern that looks like the code, a message, a longer note, a fix and path filters. It is written in Rust and has a rule test command.
- **Limit:** no scope, type or data-flow information.
- **Build on it?** Its engine is available as a Rust library, and its pattern style is the easiest to read. But it uses a different parser from Ruff and ty, so name and type checks would need a second parse and matching between the two.

### Semgrep

- **Custom rules:** YAML patterns, much like ast-grep. It also follows import aliases and [constant values](https://docs.semgrep.dev/writing-rules/data-flow/constant-propagation).
- **Types:** its [type condition](https://docs.semgrep.dev/writing-rules/experiments/metavariable-type) lists Python as supported, but the free version did not match a type returned by a function in the test.
- **Speed:** the slowest of the pattern tools here, at 2 s on Pylint’s source.

## JavaScript and TypeScript

### ESLint and typescript-eslint

- **Custom rules:** JavaScript plugins, or [`no-restricted-syntax`](https://eslint.org/docs/rules/no-restricted-syntax), which bans any code shape from config with a message.
- **Types:** [typescript-eslint](https://typescript-eslint.io/developers/custom-rules) lets a rule ask the TypeScript compiler for a type. The cost is that [linting takes about as long as a build](https://typescript-eslint.io/troubleshooting/typed-linting/performance).
- **Worth borrowing:** [bulk suppressions](https://eslint.org/blog/2025/04/introducing-bulk-suppressions/). A committed file records how many violations each file has per rule, more than that fails, and stale entries are reported.

### Oxlint

- **Closest match to “a Rust core with plugins”:** built-in rules are Rust, and [plugins are JavaScript](https://oxc.rs/blog/2026-03-11-oxlint-js-plugins-alpha) using ESLint’s own plugin interface.
- **Results:** on the Node.js repo it took 21 s against ESLint’s 103 s, with 98 of its 202 rules in JavaScript.
- **How:** a low-level transfer method cuts the cost of handing parsed code from Rust to JavaScript to almost nothing, by its authors’ account.
- **Limits:** still alpha as of March 2026, and custom rules can’t use types.

### Biome

- **Custom rules:** a Rust linter with [two plugin types](https://biomejs.dev/linter/plugins/). GritQL patterns are short, but can’t see names or file paths. JavaScript plugins can, but are a developer preview.
- **Known problems:** Biome can’t cap a plugin’s memory, and one slow plugin slows everything.
- **Worth borrowing:** path limits per plugin, and fixes treated as unsafe unless marked safe.

## Compiled languages

### Clippy and Dylint (Rust)

- **Clippy:** [`disallowed-methods`](https://rust.googlesource.com/rust-clippy/+/refs/heads/beta/clippy_lints/src/disallowed_methods.rs) is a list in config, each entry with a path, a reason and an optional replacement. It matches the actual function, and by default an entry with a wrong path is an error.
- **Dylint:** runs custom lints from compiled libraries. Each library is tied to a compiler version, so Dylint [builds a separate driver](https://blog.trailofbits.com/2021/11/09/write-rust-lints-without-forking-clippy/) for each one.
- **Worth borrowing:** Clippy’s entry format, almost as it stands.

### golangci-lint (Go)

- **Old way:** [`.so` plugins](https://golangci-lint.run/docs/plugins/go-plugins/), which need the same environment and exactly matching library versions.
- **Recommended way:** [module plugins](https://golangci-lint.run/docs/plugins/module-plugins/). You list plugins in a file and run a command that builds your own copy of the tool.
- **Lesson:** Rust has the same problem with compiled plugins, so this is the strongest evidence against that route.

### BannedApiAnalyzers (C#)

- **Custom rules:** [one line per ban](https://github.com/reduckted/roslyn-analyzers/blob/main/src/Microsoft.CodeAnalysis.BannedApiAnalyzers/BannedApiAnalyzers.Help.md) in a text file, with the exact symbol, a semicolon and the message.
- **Worth borrowing:** it can ban a single overload, a constructor or a field, all in the same format.

### Error Prone and ArchUnit (Java)

- **Error Prone:** runs inside the Java compiler. [Plugins](https://errorprone.info/docs/plugins) are Java classes found automatically on the compiler’s path.
- **ArchUnit:** [architecture rules written as unit tests](https://www.archunit.org/userguide/html/000_Index.html), such as “controllers may not be accessed by any layer”, with a `because(...)` reason.
- **Worth borrowing:** ArchUnit’s freeze. The first run records existing violations, later runs report only new ones, and fixed ones drop out automatically.

### clang-tidy (C and C++)

- **Custom rules:** [queries in the config file](https://clang.llvm.org/extra/clang-tidy/QueryBasedCustomChecks.html), each with a message, so you no longer need to build a plugin.
- **Limits:** experimental, no fixes, and the query language can change with the compiler.

### SwiftLint (Swift)

- **Custom rules:** regex in config, with [a filter](https://realm.github.io/SwiftLint/Structs/RegexConfiguration.html) to skip matches inside comments, strings and so on.
- **Worth borrowing:** that filter. It removes the main weakness of regex rules at little cost.

## Ruby and PHP

### RuboCop (Ruby)

- **Custom rules:** [Ruby classes](https://docs.rubocop.org/rubocop/1.85/development.html) with a short pattern language for code shapes, plus fixes and test helpers.
- **Worth borrowing:** a rule declares which method names it cares about, so the core skips it everywhere else. That matters most if plugins run in a slower language.

### PHPStan (PHP)

- **Custom rules:** [a class with two methods](https://phpstan.org/developing-extensions/rules): which kind of code it wants, and what to do with it. It is handed a scope that can give the type of any expression.
- **Ban lists:** [disallowed-calls](https://github.com/spaze/phpstan-disallowed-calls/blob/main/docs/custom-rules.md) is an add-on that bans calls from config, with a message, a tip and paths where the call is allowed.
- **Worth borrowing:** this is the best model for a plugin interface here. It is small, it knows types, and it has a test class for rules.

## Pre-commit runners

- **pre-commit:** a tool [ships one small file](https://hellowac.github.io/pre-commit-doc-zh-cn/new-hooks) describing its hook. Changed files are passed as arguments, and may be split across parallel processes, so a hook that needs the whole project must turn that off.
- **prek:** a [Rust replacement](https://github.com/j178/prek) that reads the same config. CPython, Airflow, FastAPI and Ruff use it. A hook written for pre-commit works in both.
- **lint-staged:** the JavaScript equivalent. It [hides unstaged changes](https://unpkg.com/lint-staged@17.5.0/README.md) while checks run, so they see exactly what will be committed.
- **What it means for us:** publish the Rust program as a Python package, as Ruff does, so one hook file works for both runners. Rules that follow types or imports across files need the whole project loaded, even when only a few files changed.

## Spelling checkers

- **typos:** [a Rust tool](https://docs.rs/crate/typos/latest) with a list of known misspellings, not a dictionary of valid words. That keeps false alarms low enough to run on every pull request.
- **cspell:** [the opposite approach](https://npmjs.com/package/cspell). It splits names like `camelCase` into words and flags any word not in its dictionaries, so it finds more but needs a project word list.
- **What it means for us:** run typos beside our tool. There is no reason to rebuild it.

## Questions for the analysis

1. **What should plugins be written in?** Python is the natural choice for Python teams, and Oxlint shows a Rust core with scripted plugins can still be fast. WebAssembly is safer to run but harder to write for. I haven’t measured either.
2. **Are plugins needed in the first version?** Most rules seen here fit config: ban lists, patterns, regex and import boundaries.
3. **Build on ast-grep or on Ruff’s libraries?** The test favours Ruff’s and ty’s, because they can resolve names and types. The price is keeping up with unstable releases.
4. **How do we handle a type-aware linter from Astral if it arrives?** Keeping rules in our own config format would let us change what runs underneath.

## How this was checked

Linked pages were read on December 23, 2026, some as copies up to three months old. I could not open the docs on Dylint’s internals or Ruff’s contributing guide, so Ruff’s structure comes from reading its published source. The tool versions in the test are the current releases. The test program is not part of this repository.
