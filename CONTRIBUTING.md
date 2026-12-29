# Contributing

```sh
cargo test                                              # everything
cargo clippy --workspace --all-targets -- -D warnings && cargo fmt  # what CI checks
cargo run --release -- check path/to/code                         # try it
```

`rustup` installs the right Rust from `rust-toolchain.toml`. guardlint also builds with Rust
1.98, the oldest that CI checks. The first build takes a few minutes, because it includes ty.

## Where things are

| Crate | Holds |
| --- | --- |
| `guardlint_core` | The engine and the `Plugin` and `Rule` traits. No rules |
| `guardlint_plugins` | The rules that ship with guardlint, one module for each plugin |
| `guardlint` | The command |

Only `guardlint_core/src/semantic.rs` and the files in `semantic/` beside it may use ty.

## Dependencies

guardlint is built on these libraries:

| Libraries | Used for |
| --- | --- |
| `ruff_python_parser`, `ruff_python_ast`, `ruff_notebook`, `ruff_db`, `ruff_source_file`, `ruff_text_size` | Reading Python code. These are [Ruff](https://github.com/astral-sh/ruff)'s own |
| `ty_python_semantic`, `ty_python_core`, `ty_module_resolver`, `ty_vendored` | Working out names and types. These are from [ty](https://github.com/astral-sh/ty), Ruff's type checker |
| `salsa` | Remembering results between questions. ty is built on it |
| `ignore`, `globset`, `regex` | Finding files, following `.gitignore`, and matching paths and text |
| `encoding_rs` | Reading files in the encoding they declare |
| `serde`, `serde_json`, `toml` | Reading settings, and writing JSON |
| `clap`, `anyhow`, `tempfile` | Command line, errors and temporary files |
| `mimalloc` | Handing out memory, faster than what each system comes with |

Ruff's and ty's libraries change without notice, so they and `salsa` are pinned to exact versions
in [`Cargo.toml`](Cargo.toml), and upgraded together. `Cargo.lock` fixes all the others.
[Decision 2](docs/decisions.md) explains why guardlint is built on them.

### Upgrading Ruff's and ty's libraries

On the third of each month, the *Upgrade Ruff and ty* workflow looks for newer versions, and does nothing if there are none. It
can also be started by hand on the Actions page. Nothing is merged by itself.

- **If guardlint builds with them,** it opens a pull request with the new versions, `Cargo.lock` and the licences, and starts CI
  on its branch, on every system. If tests fail, the pull request says which. Read its changes before merging: the new libraries ran
  in the job that made them. Its own CI run, only on Linux, waits until someone presses *Approve workflows to run*.
- **If it does not build,** it opens an issue labelled `library-upgrade` with the errors. Later failures update that issue, and
  merging a later pull request from the workflow closes it. Close it yourself after upgrading by hand.
- **One setting:** *Allow GitHub Actions to create and approve pull requests* must be on in Settings › Actions › General.
  Otherwise an issue links to the branch. It needs no secret.
- GitHub switches scheduled workflows off in a public repository after 60 days without activity. The Actions page then has a
  button to switch it on again.

By hand, on a branch:

```sh
python3 .github/upgrade_libraries.py
```

It changes the same files, then builds and tests. Ruff's and ty's crates come without a licence file, so it saves the one from their
commit of Ruff's repository in `.github/licenses/`, in place of the old one: commit that too. These versions belong together:

- All `ruff_*` and `ty_*` libraries have the same version, because each release needs the others at exactly its own.
- `salsa` has the version that `ruff_db` asks for. With another one, the program would contain two that don't fit together.

Then:

1. Fix what doesn't build. Only `guardlint_core/src/semantic.rs` and the files in `semantic/` use ty; Ruff's syntax tree is used everywhere. The changes are in
   [Ruff's repository](https://github.com/astral-sh/ruff), which ty's libraries come from too.
2. If the *Oldest supported Rust* check fails, the libraries need a newer Rust: raise `rust-version` in `Cargo.toml`, and the
   version near the top of this page.
3. If only the recorded messages differ, write them again as under [Adding a rule](#adding-a-rule), and read the diff.
4. Compare findings with main. Build both with `cargo build --release`, run each on the same few projects, with their packages
   installed, and read every line that differs:

   ```sh
   path/to/old/guardlint check --format json path/to/project > old.json
   path/to/new/guardlint check --format json path/to/project > new.json
   diff old.json new.json
   ```

5. Compare speed: run `python benchmark/run.py path/to/guardlint path/to/project` with each of the two programs.
6. Add a line to `CHANGELOG.md` if findings, speed or the Python syntax that it reads have changed.

## Tests

The tests that run the command are in `crates/guardlint/tests/check/`, one file for each part of
guardlint that a user would name. `main.rs` holds the helpers that several files use. Put a test
in the file that matches what would be broken if it failed. To run one group:

```sh
cargo test --test check bans::
```

Most behaviour is easier to show than to describe. For that, add an example to a Markdown file in
[`crates/guardlint/tests/cases/`](crates/guardlint/tests/cases/README.md): Python code with a mark on
each line that guardlint must report. No Rust is needed, and `cargo test --test check cases::` runs them.

Put what depends on the system, such as line endings, links and how paths are written, in `systems.rs`. Tests marked
`#[cfg(windows)]` or `macos` don't run on a pull request, so [start the full run by hand](#merging) for those.

## Adding a rule

First see whether [configuration](docs/configuration.md) can express it. If not, add it to a
module in `guardlint_plugins`. Every rule needs:

- a summary of what it bans, and help that says what to do instead;
- a bad snippet for each message it can give, and good ones for the look-alikes it must leave alone.

What the rules say about their bad snippets is recorded in `crates/guardlint/tests/messages.txt`. After a change to a
rule, a message or a snippet, write it again, and read in the diff whether each finding is right:

```sh
UPDATE_MESSAGES=1 cargo test --test check as_recorded
```

If what a rule finds in one file depends on others, let `compares_files` return `true`. It then reads the whole
project, whichever files are checked. An example can hold several files, each after a line such as `# file: shop/cart.py`.
Such a rule is shown in `crates/guardlint_core/tests/compares_files.rs`.

A plugin can have a section of its own in the settings. Name it in `sections`.

Report every match: whether it applies is decided afterwards. Record choices that someone
might question in [docs/decisions.md](docs/decisions.md).

## Merging

A pull request can be merged when the *All checks passed* check is green. It is the last job in
`ci.yml` and needs all the others, so add a new job to its `needs`. Renaming that one job
blocks every merge until the rule for `main` in the repository settings has the new name.

To stay quick, a pull request runs all the tests on Linux only, and builds one of the packages. Every push to
`main` and every release runs them on Linux, macOS and Windows, and builds every package. If your change could
behave differently there, as with paths, links, processes or packaging, run all of it before merging: Actions › *CI* ›
*Run workflow*, on your branch.

## Rust lints

They are in `Cargo.toml`, and a warning fails CI: Clippy's default and `pedantic` groups, no
`unsafe`, no `unwrap` outside tests, and no `pub` on something only its own crate uses. To
except one place, write `#[expect(clippy::name, reason = "...")]`.

## Third-party licences

The compiled program contains other projects' code, so the package carries their licences in
`THIRD-PARTY-LICENSES.txt`. After changing a dependency or the Rust version, run
`python3 .github/third_party_licenses.py` and commit the result. CI fails if it is out of date.

## Versions

The version is in `Cargo.toml`, and the Python package takes it from there. It has three parts,
as in 0.2.1:

- **Middle:** a change that can add findings or break how guardlint is used. That is a new rule
  that is on by default, a rule that finds more, or a changed setting, output or plugin interface.
- **Last:** anything else, such as fewer false alarms, a new option or more speed. Fewer false
  alarms can leave an exception unused, and that still fails until it is removed.
- **First:** stays 0 until the settings and the plugin interface are stable. From 1.0.0 on, a
  change that breaks one of those raises it.

Add a line to `CHANGELOG.md` under `## Unreleased` for each change that a user would notice.

### Release

1. In a pull request, set the version in `Cargo.toml`, run `cargo check` so that `Cargo.lock`
   follows, and rename `## Unreleased` to the version and date, as in `## 0.2.1 (2026-01-31)`.
   Read the README too: it is the page on PyPI, where only full links work, and it can't be
   changed there afterwards.
2. After merging, tag that commit on `main` and push the tag:
   `git tag v0.2.1 && git push origin v0.2.1`.
   Without a computer, publish a [new release](https://github.com/robbietuk/guardlint/releases/new)
   with that tag on `main`, which creates the tag on its newest commit. GitHub then shows the release
   before PyPI has it.
3. The *Release to PyPI* workflow runs everything CI does, builds the packages and then waits.
   Check that the commit is on `main`, then approve it on its page to upload them. It then
   installs guardlint from PyPI, puts the changelog in a release on GitHub, and attaches the program from each package to it.
4. Within about six hours, [guardlint-pre-commit](https://github.com/robbietuk/guardlint-pre-commit/tags) gets the
   same tag by itself. If not, [its README](https://github.com/robbietuk/guardlint-pre-commit#how-this-repository-is-updated)
   says what to look at. When a release adds or drops a system, change the list in its `update.py` too.

A version on PyPI can't be replaced. The workflow stops before it builds if the tag is not on
`main`, or if the `pypi` environment has no required reviewer, and before it uploads if the tag,
version and changelog disagree. If a job after the approval fails, run only the failed jobs again.
Leave *immutable releases* off in the repository settings, because the programs are attached to a release that is already published.

PyPI trusts the workflow through a publisher set up there. In the repository settings, the `pypi`
environment is limited to tags matching `v*` and has the owner as required reviewer, with
"Prevent self-review" off.

### Trial release

The *Trial release to TestPyPI* workflow, started by hand from `main` on the Actions page, uploads
to [TestPyPI](https://test.pypi.org/project/guardlint/) and installs guardlint from there on Linux,
macOS and Windows. It publishes the version in `Cargo.toml` with `.devN` added, such as
`0.1.0.dev3`, where N is the number of the run. That comes before 0.1.0, and nothing in
the repository changes. After a failed upload, start a new run instead of repeating the old one:
TestPyPI does not accept the same file twice. TestPyPI trusts this workflow through a publisher
set up there, and the `testpypi` environment in the repository settings limits it to `main`.

## When CI fails on main

The *Main is failing* workflow opens an issue labelled `main-failure`, assigned to the owner. If
the repository has a `CLAUDE_CODE_OAUTH_TOKEN` secret, Claude first investigates, and the issue
says what it found. If Claude has a fix, a pull request proposes it. Nothing is merged by itself.

- **The secret:** run `claude setup-token` with a Claude subscription, and save the token under that
  name in Settings › Secrets and variables › Actions. Runs count towards that plan's limits,
  and cost money only if usage credits are on and the limits are used up.
  Without the secret, the issue lists only the failed jobs.
- **Limits:** each investigation stops at about $2 of usage, at API prices, or after 40 minutes.
  There are at most two in 24 hours, and none while a `main-failure` issue is open. Then a new
  failure only adds a comment to that issue, so close it once main passes.
- **The pull request:** GitHub runs CI on it only after someone presses *Approve workflows to run*.
  That covers only Linux. If something else failed, also start CI by hand on its branch.
  For Claude to open it, *Allow GitHub Actions to create and approve pull requests* must be on in
  Settings › Actions › General. Otherwise the issue links to the branch with the fix. A fix to a
  workflow is always a diff in the issue, because GitHub doesn't let a workflow change one.
