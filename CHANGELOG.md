# Changelog

What the version numbers mean is in [CONTRIBUTING.md](CONTRIBUTING.md#versions).

## Unreleased

### When you upgrade

- **Security: with `--no-python-plugins`, git starts no programs that the project's git settings name,** such as filters and hooks, and
  fetches nothing. `guardlint hook` treats every repository like that, except the project that the agent was started in. Files that a filter
  changes, such as those in Git LFS, may then count as changed. Nothing is different for `guardlint check` without that
  option, or for the project that the agent was started in. In the other worktrees of that project, the hook keeps these programs off too.
- **Hidden files that git tracks are now checked**, such as `.github/scripts/release.py`. pre-commit already checked them, but a run on the
  whole project and `guardlint baseline` did not, so their old violations could not be recorded. After upgrading, record or fix
  those, or put the folder in `exclude`.
- **Rules in Python are now found in folders inside those that `paths` names.** Before, they never ran, and nothing said so. A file that
  `paths` names and that has no rules is an error now, and one in a folder gives a warning. This runs code that did not run
  before, such as tests in there. Start the name of what is not a rule with `_`.
- **`guardlint hook` works in a git worktree inside the project,** such as those that Claude Code makes. It uses the settings and the record of
  the worktree. Before, it used those of the folder that the agent was started in, and could miss everything. In a worktree of the
  agent's own repository, rules in Python run too, also when it is outside the project's folder. After a shell command, it also looks in
  the folder that `cwd` in its input names, since hooks run in the main checkout in a worktree session of Claude's desktop app.
- **`guardlint hook` leaves out files that git ignores, and hidden ones that git does not track,** as a run on the project does.
- **Bans find more.** These were missed without a word:
  - Methods and attributes of generic classes that can't have subclasses, such as `re.Match`, `re.Pattern`, `ContextVar` and `os.DirEntry`.
  - Class methods called on a class with its types in brackets, as in `dict[str, int].fromkeys(names)`.
  - Objects typed with an alias for a union, as in `type MaybeDb = Connection | None`.
  - Operators on a class itself, as in `Color["RED"]` for a ban on `enum.EnumMeta.__getitem__`.
  - Functions and classes that a module has under a name it assigned, such as `io.open` for a ban on `builtins.open`, and `error` after
    `from socket import error` for one on `builtins.OSError`.
  - Attributes of a module that have another name than the banned one: `socket.error` for a ban on `builtins.OSError`, and
    `compat.fetch(...)` where your `compat.py` says `fetch = getattr`. An exception on that line of `compat.py` does not cover
    these uses, just as it does not cover those after `from compat import fetch`. What installed packages rename is still missed.
  - What a mixin gets from another class, as in `self.commit()` or `super().commit()` in a class that has no `commit`. These are
    reported as possible. The new ones are few, even for common names.
  - Objects whose type depends on itself, as in `tables[name] = tables[name].commit()`. These are reported as possible, also by some
    rules in `modern`.
- **Bans on methods look through a Protocol.** With `sqlite3.Connection.commit` banned, `db.commit()` is reported as possible when `db` has a
  Protocol as its type and a `Connection` fits it. `unknown = "ignore"` leaves these out, as it does for objects with no known type. `modern/no-manual-event-loop` and
  `modern/no-default-executor` do the same for a Protocol that asyncio's event loop fits.
- **`exceptions/no-silent-fallback` finds `last = error` when nothing in the function reads `last`,** as in a loop over several servers that forgets to
  raise the last error.
- **`typing/no-unexplained-ignore` finds `@no_type_check` without a comment that says why.** Write the reason beside the decorator or above it.
- **Bans leave out what can't be meant.** Exceptions for these fail the check now, so delete them:
  - A call such as `plots.close()`, for a ban on a method, where `plots` is a module that is not installed.
  - `@area.setter` and the like on the function `area`, which is part of defining a banned property.
- **Rules in Python: a file that the project's Python can't read no longer passes** when a rule only looks around uses, with
  `file.node` or `file.parents`. It is reported as `guardlint/not-checked`, as it was for rules that read `file.tree`.
- **Rules in Python: `argument.classes` finds more.** A named tuple is a `builtins.tuple` and a `TypedDict` a `builtins.dict`. Functions,
  lambdas, methods, modules and classes are found as `types.FunctionType`, `types.MethodType`, `types.ModuleType` and
  `builtins.type`. Before, it stayed empty for these, so a rule that names one of those classes can report more.
- **A ban on a method of `tuple`, such as `builtins.tuple.__new__`,** also finds `super().__new__(...)` in a class that inherits from
  a named tuple.
- **`structure/max-instance-attributes` counts the fields of a `NamedTuple`,** so it can report classes that it missed. This rule is off
  by default.
- **Patterns find more.** `with open($$$_): $$$_` now also matches a `with` that has an `as` name, as the guide said, and a pattern for an `if`
  also matches an `elif` with the branches after it. Name the `as` in the pattern to match only those that have one.
- **Code that fits several patterns of one rule is one finding.** It could be two that were the same. If your record has both,
  run `guardlint baseline`, or `check --exact-baseline` fails.
- **If `include` has an absolute path that goes through a link to the project, run `guardlint baseline --allow-more` once.** The record named
  the files there by that path, and now they go by their path in the project, so the recorded violations count as new until then.
- **A `[[text]]` rule reports where the text starts,** not the empty line above it, for a regex such as `^\s*print`. Violations of
  such a rule that are in your record may then count as new. If so, record them again.
- **A `*` or `/` among the parameters of a pattern counts.** `def $F($$$_, *, $X=True, **$$$_): $$$_` now finds only flags that must be given by
  name, and `$$$_` right after a `*` or before a `/` takes only such parameters. Before, both signs were ignored. An exception for code that no longer matches has to go.
- **An exception no longer hides a second finding that it says nothing about.** At the end of a comment, as in
  `# TODO: a  # guardlint: ignore[...] why`, it also covered the to-do in the comment or code below. For a block that a pattern finds, it also covered the
  block around it when both end on the same line. Give the second one a reason of its own, or fix it.
- **Fewer things pass as a reason** for an exception and for `typing/no-unexplained-ignore`: more instructions to other tools, such as
  `# NOSONAR`, `# type: int` and `isort:skip` behind a `# noqa`, and lines of a licence notice above a `# mypy:` setting. Write the reason.
- **The rules in `comments` find wording that goes on in the next line of a docstring**, also when that line is indented.
- **`exceptions/no-error-hiding-helper` finds more calls:** `Runner().safe(load)`, and calls that give a function to an argument with a
  lambda as its default, as in `quiet(load)` after `def quiet(step=lambda: None)`.
- **`guesses/no-cause-from-error-text` knows more places where the text of an error comes from:** `process.communicate()[1]`, `error.output`,
  `str(error.reason)`, `future.exception()`, the errors in a group that `except*` caught, and a type in quotes, as in `error: "OSError"`.
- **`modern/no-manual-file-digest` finds two more loops:** one that reads once before it starts, and one that ends with `return`.
- **`modern/no-manual-deprecation` also finds a message that is a constant of a class,** such as `Messages.OLD`.
- **A pattern with letters right after a blank is an error now**, as in `$NAME_view()`, and so is a dot after one in the
  path of an import, as in `from $X.internal import $Y`. The blank stood for any name, so code that was fine was reported.
  This also refuses blanks with small letters in their name, such as `$Func`: write `$FUNC`. `$X.internal()` still works.
- **`typing/no-cast` and `attributes/no-defined-outside-init` are removed.** Both were off by default, because Ruff's `TID251` and
  Pyrefly's `implicitly-defined-attribute` find these too. Settings and `--select` that name one of them are an error now, and so is
  an exception in a comment. The message says what to use instead, and
  [the configuration page](docs/configuration.md#rules-that-are-off-by-default) has the settings to copy. If they are in the record, a
  warning says so until you run `guardlint baseline`.
- **`select = ["typing"]` and `"all"` now include the new `typing/no-object`,** so expect its findings, or put it in `ignore`.
- **`select = ["structure"]` and `"all"` now include the new `structure/no-import-cycles`,** so expect its findings, or put it in `ignore`. It
  reads the whole project, also when only some files are checked, so pre-commit and `guardlint hook` take longer with it.
- **`structure/no-import-cycles`, off by default, bans imports that lead back to the file they are in,** as when `cart.py` imports `order.py` and
  that imports `cart.py`. The message names the files of the cycle. Imports in functions and under `if TYPE_CHECKING:` do not count.
- **`typing/no-object`, off by default, bans `object` as a type,** as in `x: object`, `dict[str, object]` and `cast(object, x)`, also in quotes or
  under another name. It leaves out sentinels such as `object()`, base classes, and what `__eq__` and `__ne__` compare with. The advice of
  `typing/no-any` no longer suggests `object`.
- **`select = ["structure"]` and `"all"` now include the new `structure/no-unused-private-function`,** so expect its findings, or put it in
  `ignore`. It reads the whole project too.
- **`structure/no-unused-private-function`, off by default, bans functions of a module whose name starts with `_` and that nothing uses,** such as a
  helper that stayed after its work moved. A mention in a string, or in the tests, counts as a use. See
  [the configuration guide](docs/configuration.md#private-functions-that-nothing-uses).
- **`guardlint hook` prints how to fix the findings first, and at most 20 findings of each rule.** Before, a file with thousands of
  them buried the advice. It says how many are left out and how to see them all. `guardlint check` still lists every certain one.
- **`select = ["exceptions"]` and `"all"` now include the new `exceptions/no-broken-promise`,** so expect its findings, or put it in `ignore`.
- **`exceptions/no-broken-promise`, off by default, bans catching an error that the docstring says the function raises,** unless it is raised again.
  Logging it is not enough. It is meant for changes, as in `guardlint check --since origin/main --select exceptions/no-broken-promise`. See
  [the configuration guide](docs/configuration.md#promises-in-docstrings).
- **`select = ["structure"]` and `"all"` now include the new `structure/no-empty-function`,** so expect its findings, or put it in `ignore`.
- **`structure/no-empty-function`, off by default, bans a function that has a docstring and nothing else,** also with `pass` or `...` below it. It leaves out
  methods, functions with a decorator, callbacks, doctests, and docstrings that say that nothing happens.
- **`structure/no-hidden-global`, on by default, bans setting a local variable when the module's variable of that name stays `None`** and another
  function reads it, as in `_client = connect()` without `global _client`.
- **`comments/no-unfinished` is on by default,** so expect new findings for `TODO`, `FIXME`, `XXX`, `HACK` and phrases such as "for now". To
  leave it off, put it in `ignore`. It now looks only for wording that nearly always means unfinished work, not for words such as
  "temporary", "placeholder", "workaround" or "stubbed", nor for "hack", "xxx" and most uses of "todo" in lower case.
  If you had it on, remove the exceptions for those words, which are reported as unused. Phrases with them in `allow` can stay.
  Findings for them that are in the record make `--exact-baseline` fail until you run `guardlint baseline`.

### New

- **A ban can name its replacement, as in `use = "our_app.http.fetch"`.** The advice then shows how to import it and what it takes, read from
  the code. A name that does not exist is an error.
- **A ban can be about names that a library removed, with `removed = true`,** such as `numpy.product`. Before, guardlint stopped
  because the name does not exist. It still does without the setting.
- **`guardlint rules --without-findings` lists the project's own rules that match nothing in it,** not even where an exception, `allow-in` or the
  record covers it. It never fails, because such a rule may be the reason that nothing is there.
- **[The guide](docs/adding-lints.md#lints-to-copy-if-they-suit-the-project) has four more rules to copy:** for certificate checks that are switched off, a request for
  each item of a loop, comments that name a test as the reason for the code, and new comments that switch off another checker.
- **`guardlint hook` shows the line of code under each finding,** so that the agent need not open the file for it.
- **`guardlint hook --since HEAD` tells the agent only what is new since the last commit,** and how many older findings it left out. Without the
  option, it still reports everything in the files that the agent changed. `guardlint setup claude` doesn't add the option.
- **`guardlint hook` tells the agent when the findings that it reported in a file are gone.** Before, it was silent then, as if it had not run.
- **`guardlint hook` gives an agent the whole advice of a rule once in half an hour,** and in between only its first sentence. A subagent gets the
  whole advice too. A finding that comes back after it was gone is marked, and the agent is asked to try another way.
- **`guardlint hook` asks an agent that wants to stop about the findings that it was told about and that are still there,** once. An older
  setup needs `guardlint setup claude` again for this, which adds the hook at `Stop` and `SubagentStop`. Until then, `--check` shows it as "not set up", and still passes.
- **At the end of a turn, `guardlint hook` names new scripts that the agent left in the top folder of the project,** such as `repro.py`, if no other file
  mentions them and the project keeps no scripts there. It says so once for each file, and it is no finding.
- **`changes/no-weaker-test`, off by default, reports a test that ran before and that a change now skips or marks `xfail`.** It compares the
  code with an older version, so it works only in `guardlint check --since`, and a plain check says so. `select = ["all"]` includes it.

### Fixed

- **Files that are named through a link to the project count as part of it with `--config`,** as on macOS in `/tmp` and `/var`, which are links.
  With `include`, they were skipped with a warning, and without it, `exclude`, `[[layer]]`, `only-in`, `allow-in` and the record didn't apply to
  them. They are now shown by their path in the project, which is the folder of the settings. A file outside that folder, as with
  `include = ["../src"]`, is still skipped when it is named through a link.
- **`src` can name a folder of the project by an absolute path that goes through a link,** such as `/var` on macOS. It was taken for a
  folder outside the project.
- **`modern/no-backports` says to add the package `tzdata`** when it replaces `pytz` or `backports.zoneinfo` by `zoneinfo`,
  which finds no time zones on Windows without it.
- **`guardlint baseline` no longer destroys the record** when the disk is full or it is stopped halfway: the old record stays
  until the new one is complete. For that, it must be able to create a file in the record's folder.
- **A ban on `typing.Callable` no longer reports `collections.abc.Callable`**, or the other way around. The same goes for the other
  names that `typing` shares with `collections.abc`, `re` and `contextlib`. To ban both, list both.
- **Rules in Python: `bad` or `good` given as one string is one example.** `guardlint test` used to try each letter by itself.
- **`modern/no-manual-cached-property`** no longer reports a property whose value a function defined inside `__init__` resets, such as a
  callback. With `cached_property`, that reset would do nothing and the old value would stay.
- **A path with braces or brackets matches itself** in `exclude`, `only-in` and `allow-in`, such as the folder `{{cookiecutter.slug}}` of
  a template. It was only read as a pattern, so it did not match the folder.
- **`exceptions/no-error-hiding-helper` blames only calls that run the helper itself.** It took an imported function, a parameter or
  a method of another class for the helper when the names were the same. It also finds calls that it missed for that reason.
- **The help of `modern/no-manual-file-digest` no longer leads to another hash.** For a hash with settings, such as
  `hashlib.blake2b(digest_size=8)`, it now says to pass `lambda: digest`. The name alone drops the settings without an error.
- **`modern/no-future-annotations` warns when a file has imports under `if TYPE_CHECKING:`.** Without the `__future__` import,
  code that reads annotations with those names, such as `inspect.signature`, fails. The help says what to do about it.
- **Bans find uses that they missed without a word:**
  - Relative imports in a package that is itself called `src`.
  - A function of a submodule that the file does not import itself, as in `import unittest` and then `unittest.mock.patch(...)`.
  - Uses inside a module that has a stub, such as `tool.py` beside `tool.pyi`.
  - Imports of a banned module under another name, such as `src.shop.db` for `shop.db`, or `db` in a script beside it. If you banned both
    names for that reason, each import now gives two findings, so delete one ban.
  - A method on an object with the type `object`, after `hasattr`. This is reported as possible.
- **A ban on a name that a package imports only when needed**, with `__getattr__`, gives a warning and matches by import name.
  Before, guardlint stopped and said that the name does not exist.
- **Rules in Python check notebooks with commands such as `%time` or `!pip`**, instead of giving `guardlint/not-checked`. In
  `file.tree`, each command is `...`, and `size?` is `size`.
- **Rules in Python: `classes` takes a second name of a class**, such as `IOError`, or `Old` after `Old = New`, and a class made by
  `namedtuple(...)` and assigned to one name. These stopped the run with "is not a class".
- **The bound of a type parameter in a pattern no longer matches a default,** or the other way around: `class $C[$T: int]` and `class A[T = int]`.
- **A `[[text]]` rule that finds only white space shows it,** as in "the white space `\t` is banned". The message was empty before.
- **`# guardlint: ignore [rule] why`, with a space, is accepted.** It was refused with the message that it names no rule.
- **`modern/no-manual-deprecation` leaves out tests and helpers such as `_warn_about_color()`,** which only warn about something else.
  It said that they are deprecated themselves.
- **`modern/no-type-checking-imports` leaves out imports from `_typeshed`.** That module does not exist when the code runs, so a lazy
  import of it would fail.
- **The help of `modern/no-import-fallback` says to keep what is in `else` or `finally`,** and `modern/no-os-walk` no longer says that
  `Path.walk` gives a path for each file.
- **A notebook for another language, such as R or Julia, is left out.** It was read as Python, and an agent that edited it was told to
  correct the syntax. `guardlint check` says so when it leaves one out.
- **A notebook that can't be read gets advice about notebooks**, not about UTF-8.
- **After a file is renamed, a `check` of the whole project no longer advises a command that then refuses.** `guardlint baseline` can't take out recorded violations
  while there are new ones, so the note now says to fix those first, and what a person can do when code only moved.
- `exceptions/no-silent-fallback` no longer hangs on an `except` with deeply nested `if` or `match` blocks that only raise.
- `guesses/no-number-for-unknown` also finds `x if x else 0`, `0 if not x else x`, and the same with `if`, as in `if not x: x = 0`. They do
  what `x or 0` does, which it found already.
- **`modern/no-manual-deprecation` sees that a function or its class has `@deprecated` already.** It said that only running the code shows
  that it is deprecated. Now it says to remove the call, and `category=None` from the decorator if it has that, so that it still warns.
- **A notebook with code that is nested too deeply** is reported, as any other file is. Before, it stopped the whole run with a
  stack overflow.
- **The help of `modern/no-type-checking-imports` no longer says that a `lazy` import costs nothing.** `@dataclass` and `NamedTuple`
  read the annotations at once, which loads the module. A data class whose annotations are text can also still fail in an import cycle.
- **`guesses/no-unproven-import` leaves out code that already fails when `__file__` is `None`:** a method, an index or `+`, as in
  `module.__file__.rsplit("/", 1)`. It already left out `Path(module.__file__)`.
- **`modern/no-os-chdir` no longer says that nothing changes the folder back**, which was wrong where the code does so by hand. It
  reports the same lines, and says that `os.chdir` does not change it back by itself.
- **`structure/max-instance-attributes` counts a property and the attribute behind it once,** and leaves out what functions inside a
  method set on their own `self`.
- **`attributes/no-dict-access` no longer reports `vars()` without an argument,** which has the variables of the function.
- **A file that can't be checked because its path is not valid Unicode gets advice that helps:** rename it, or exclude it with a pattern
  such as `caf*.py`. The advice was about the content of the file.
- **`modern/no-object-sentinel` says to rename a variable that is called `sentinel`.** Its advice led to `sentinel = sentinel("sentinel")`,
  which raises `UnboundLocalError` in a function.
- **`attributes/no-dynamic-access` finds more ways around it:** `"name" in vars(x)`, `name in x.__dict__`, `x.__setattr__("name", 1)`,
  `x.__delattr__("name")`, and the same through `object`, as in `object.__getattribute__(x, "name")`. Not reported are
  `object.__setattr__(self, "name", 1)` and `super().__setattr__("name", 1)`, which frozen classes need. On 26 packages it adds 2%
  to what the rule finds. `attributes/no-dict-access` no longer reports these places when both rules are on, so rename their
  exceptions.
- **A ban on a function of a package that is not installed follows re-exports.** After `from requests import get` in the
  project's `compat.py`, `compat.get()` in another file was missed when `requests` was not installed.
- **`exceptions/no-silent-fallback` no longer says that nothing records the error** when the handler uses `sys.exception()` or an
  `ExceptionInfo`, or returns the call that records it, as in `return log.warning(...)`, `return sys.exit(1)` or
  `return self.fail("why")`.
- **`guesses/no-number-for-unknown`** no longer reports a number after a calculation or a condition, such as `hour % 12 or 12`, `len(rows) or 1`
  and `bold and 1 or 0`, because nothing is missing there. An argument with `None` as its default may also be used in a function or a
  lambda inside.
- **`guesses/no-unproven-import`** accepts `assert module.__file__ == path`, unless `path` may be `None` too, and a `raise` after the block
  around the check.
- **`guesses/no-cause-from-error-text`** no longer takes punctuation for words, as in `message.endswith(".")`.
- **A file whose encoding can hide code is reported.** One that declares `utf-7`, `unicode_escape` or another encoding of Python that is
  known to allow it passed with 0 problems, even with code in what looks like a comment. Now it is a `guardlint/syntax-error`, also
  when it hides nothing. To fix it, save the file as UTF-8 and remove the declaration. More of Python's names for Chinese, Japanese
  and Korean encodings are known too, such as `big5_tw`, so those files are decoded, or reported if guardlint can't do that.
- **`guardlint hook` says so when `include` names something that does not exist**, such as `src/**`, which must be a folder and not a
  pattern. It said nothing about the files outside `include`, so it looked clean while it checked nothing. `guardlint check` failed already.
- **A program that a rule in Python started no longer holds up an agent's hook or CI** after guardlint is done, such as at `time-limit`. It kept
  guardlint's error output open, and whatever read that through a pipe waited for it. The program itself
  isn't stopped, but one that prints after guardlint is done can end there: send its output elsewhere.
- **A `pyproject.toml` that is a broken link gives a note.** Its settings were dropped without a word, and the run used those of a
  folder further up, or the defaults. It still does, and the exit code is the same.
- **A ban on a comparison that `@dataclass` writes is about that class.** With `app.Money.__eq__` banned, `==` on other data classes, enums
  and nearly everything else was reported too, as certain. A ban on `app.Money.__lt__` with `order=True` was refused as "does not exist".
- **`exceptions/no-silent-fallback` leaves out a handler that only counts the attempts and raises after the last,** as in `tries += 1` and
  then `if tries > 9: raise`. The `if` has to look at the count.
- **Errors and warnings spell out control characters,** such as those in the name of a file, as findings did already. So does `--format github`.
- **A ban on an operator is no longer slow on a very long chain of it,** such as thousands of texts joined with `+`.
- **`guardlint hook` always tells about the agent's own project first.** With settings inside it that are not used, another project
  could come first, and the paths of the agent's own then looked like a part of that one.
- **The warning for a ban on `__eq__` alone is true now.** It said that `==` is not found, although it is. What it misses is `!=`, and the
  warning says when to ban `__ne__` too.
- **A pattern with `$$$` in a dictionary no longer takes a value for a key.** `{**$$$_, "debug": $X, **$$$_}` matched
  `{"mode": "debug", 1: 2}`. A blank that is used twice also tells `{a: b}` from `{**a, **b}` now, and `$K: $V` no longer
  stands for two entries with `**`: for any dictionary that isn't empty, write `{$$$_: $_}`.
- **A file with rules in Python can import another one by its plain name,** as in `import other_rules`. Before, that often stopped the
  run with "two rules are called ...", although there was only one.
- **`guardlint hook --config FILE`** uses the same settings as a `guardlint check --config FILE` in CI. The path is relative to the folder
  that the agent was started in. Files of other projects keep their own settings. See
  [Telling an agent after each edit](docs/configuration.md#telling-an-agent-after-each-edit).

- **`guardlint hook` finds new hidden files that an `include` entry with `..` in the middle names,** such as `src/../.ci`, as `guardlint check`
  does.
- **A mistake in the options of `guardlint hook` is shown to you and not to the agent:** it exits with 1 instead of 2.
- **A ban no longer reports what replaced the banned name.** After `from json import JSONEncoder` and
  `class JSONEncoder(JSONEncoder): ...`, only the base class is `json.JSONEncoder`. The same goes for a function, an import
  of your own function or class, or a literal such as `None` under that name. Where the import may still be what runs, as with a
  fallback in `except ImportError`, a decorator or a call, it is reported as before.
  An exception (`guardlint: ignore`) on a line that is no longer reported now counts as unused: delete it.
- **Each release on GitHub has the program to download**, for Linux, macOS and Windows, with checksums and a signed record of
  where it was built. So guardlint can be installed without pip, also by tools such as mise.
- **An action for GitHub:** `uses: robbietuk/guardlint@v0.5.0` in a workflow checks the project and shows the findings in the
  pull request. With `since: auto` it reports only what the change adds, without fetching the older commits yourself.
  [How to use it](docs/configuration.md#github-actions).
- **A ban on a module also finds `import_module(".etree", "xml")` and `__import__("xml", fromlist=["etree"])`.**
- **Some exceptions for `exceptions/no-silent-fallback` and `typing/no-unexplained-ignore` fail the check now, so delete them:**
  - On an `except` whose handler has `return self.fail("why")`, `return sys.exit(1)` or `sys.exception()`, which is no longer reported.
  - On a `# pyright:` setting for the whole file, such as `# pyright: basic`, that has a reason on the line above.
- **`.wsgi` and `.tac` files are now checked, and `.cgi` files whose first line runs Python.** So are scripts that start with
  `env -Spython3`, a program in quotes, or `platform-python`. pre-commit names most of these, but a run on the whole project skipped them.
- **`typing/no-unexplained-ignore` reads more settings of Pyright and Pylint as settings and not as a reason,** as in
  `# pyright: basic, reportMissingImports=false` and `# pylint: disable=no-member disable=no-name-in-module`. Such comments are now reported.
- **`exceptions/no-silent-fallback` also finds a handler that only mentions the error,** as in `_: object = error`, `_ = error, 1` or
  `error.args`, and then goes on with a fallback. It already found `_ = error`.
- **`typing/no-unexplained-ignore` accepts a reason above a `# pyright:` setting for the whole file.** Pyright refuses one on the same line.
- **A script that starts with a shell, such as `#!/usr/bin/env -S bash python-setup`, no longer counts as Python.**
- **A file that may be Python but could not be read gives a warning.** That is one without an extension, or one that git tracks although it
  ignores it and whose name is not valid Unicode. Both were skipped without a word.
- **`guardlint check tests tests/a.py` no longer says that a file was not checked,** when the folder had it.
- **`guardlint exceptions` lists `include` too,** since it leaves out files as `exclude` does. With `--select`, it no longer says that the
  selected rules are not running.
- **A `pyproject.toml` that can't be read beside a `guardlint.toml` gives a note,** because its `requires-python` is not used. An empty `match`
  in a `[[pattern]]` gives a warning, because it never finds anything.
- **A ban on a misspelt name in the project's own package no longer advises adding a folder to `src` that it already has.**
- **A pattern such as `build/gen_*.py` is no longer said to match nothing** when git ignores `build`, because nobody looked in there.
- **`structure/max-file-lines` counts lines that end with only a carriage return.**
- **Two folders of rules in Python can each have a folder of helpers with the same name and without an `__init__.py`.** The second got the
  first one's helpers. A file of rules with a dot in its name, such as `my.rules.py`, can now use `from ._helpers import ...`.
- **A comment with thousands of opening brackets no longer takes minutes.**
- **The advice for an exception without a reason says that a reason needs four letters,** since `#12` alone is none.
- **`guardlint exceptions --since origin/main`** lists only the exceptions that are new since that commit, and `--format github` shows them
  as notices in the pull request. There is `--format json` too.
  [How to review them](docs/configuration.md#reviewing-new-exceptions).
- **The hook from guardlint-pre-commit also finds packages in the active conda or pixi environment,** so bans on their methods can report
  uses that it missed. That is only without `.venv` or `python` in the settings, and not for conda's `base`. What two people
  get can differ with what is active: see [pre-commit](docs/configuration.md#pre-commit).
- **The warning about a removed rule in the record no longer advises a command that then refuses.** When there are new violations, or files
  that can't be checked, it says to fix those first. So does the note about recorded violations that are gone when there are both.
- The rules in `tests` no longer hang on a generated test with deeply nested comparisons or thousands of `if`, `try` or other statements.
- **A guide for turning a review comment into a rule,** in [Adding a lint](docs/adding-lints.md#from-review-comment-to-rule), with three rules to
  copy: against `id()` for telling objects apart, against changing the logger that the whole program shares, and against waiting for another
  program without a time limit.
- **`comments/no-change-notes` finds more notes about an edit:** comments that start with "Fixed:", "New:", "Formerly" or "Originally, ...", and "this
  now returns", "this now uses" and the like anywhere. In lower case, "fixed:" and "new:" don't count. Findings
  rose by under 1% in well-known packages, and by about 3% in small ones for AI agents. [The
  evaluation](docs/evaluation.md#wording-that-narrates-an-edit) says which wordings were left out.
- **`select = ["guesses"]` and `"all"` now include the new `guesses/no-default-encoding`,** so expect its findings, or put it in `ignore`.
- **`guesses/no-default-encoding`, off by default, bans reading or writing text without an encoding,** as in `path.read_text()`, `open(name)`
  and `subprocess.run(command, text=True)`. That uses the encoding of the system, so it can fail on Windows only. The rule does not run in projects
  for Python 3.15 or newer, which uses UTF-8 everywhere.
- **A ban on a method or an operator also finds it on a value typed by a type variable with several types,** such as `AnyStr`,
  `TypeVar("Db", sqlite3.Connection, Cloud)` or `[T: sqlite3.Connection | None]`. It was missed, and not even reported as possible.
  If only some of the types have the method, it is reported as possible. That goes for a ban on a method of `object` too, which was
  certain before for a variable with constraints, also when some of the types replace it.
- **A ban on an operator no longer finds it on a class that has it for its objects,** when the class is one of several. After
  `kind = type(value)` with `value: int | str`, `kind == other` was reported for a ban on `str.__eq__`, but Python uses the method of `type`.
- **The help of `typing/no-unexplained-ignore` starts with checking that the comment is still needed, and deleting it if not.** It names
  Ruff's `RUF100`, and the [guide](docs/configuration.md#comments-that-switch-off-nothing) has the same for mypy and Pyright.
- **The help of `exceptions/no-silent-fallback` puts the caller first:** a fallback is right only when the function's documentation promises that
  value. Before, it could be read as asking for a log line, which ends the finding while the caller still gets a made-up value.
- **`exceptions/no-silent-fallback` leaves out two kinds of handlers that hide nothing:** one that ends in `assert False`, and one that sets
  a flag when the very next statement after the `try` fails because of it, as in `failed = True` and then `if failed: raise RuntimeError`.
  `exceptions/no-error-hiding-helper` leaves out a handler that always ends in `assert False`, too. Exceptions for these handlers can go.
- **Four more rules that are on by default find more** of what they are for:
  - `exceptions/no-error-as-result`: a shortened text, such as `str(error)[:200]`.
  - `tests/no-skip-on-error`: `except AssertionError: pytest.skip(...)` around an assertion, and `raise pytest.skip.Exception(...)`.
  - `tests/no-test-detection`: `"pytest" in sys.modules.keys()`.
  - `exceptions/no-error-hiding-helper`: a helper that returns from both sides of an `if` in its handler.
- **`guesses/no-cause-from-error-text` follows error text** through `clean((p.stderr or "").strip()).lower()`, `clean(text=p.stderr).lower()` and
  `match (p.returncode, p.stderr): case (1, text) if "denied" in text`.
- **`tests/no-guarded-assert` has fewer false alarms.** It knows more that a test is given: a value with a type or `:=`, `parametrize` on a class
  or with `argnames=`, `environ` and `getenv` imported from `os`, `getoption(...)` and `shutil.which(...)`. It leaves out two `if`s right after one another
  with opposite tests that both check something, and more ways to say that nothing is there, such as `0 == len(x)`, `text.count("a") == 0` and `frozenset()`.
- **`tests/no-either-or-assert`** leaves out Python's own encodings, as in `sys.getdefaultencoding() in ("utf-8", "ascii")`.
- **`exceptions/no-error-hiding-helper`** sees that a helper raises when the result it kept with `:=` is missing.
- **`structure/no-discarded-argument`** also finds `_: int = x` and `_unused = x`.
- **Code that is nested too deeply is reported after an error too**, such as an f-string with an unclosed brace. The same goes for a type
  in quotes and for cells of a notebook after one with an error. All of these stopped the whole run with a stack overflow. A few odd
  kinds of broken code still can.
- **`guardlint setup claude` puts the hook into `.claude/settings.json`** and leaves the rest of the file as it is. It also adds what an
  older hook lacks for shell commands. `--check` shows whether the hook is set up, whether its program is found, which settings it uses and when it last ran.
  [How to use it](docs/configuration.md#telling-an-agent-after-each-edit).
- **`[[layer]]` says which part of a project may import which,** as between the model, view model and view in MVVM. Name the folders of each part and
  the parts that it may import. A folder that does not exist is an error. See
  [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#layers-which-part-may-import-which).
- **`select = ["structure"]` and `"all"` now include two new rules,** so expect their findings, or put them in `ignore`. Both read
  the whole project, also when only some files are checked, so pre-commit and `guardlint hook` take longer with them. They are off by default:
  - **`structure/no-copied-function` bans functions that repeat the body of another one,** in any file, also with other names and texts.
  - **`structure/no-copied-fields` bans data classes with the same fields as another one,** and the same for `NamedTuple`, `TypedDict` and pydantic models.
- **A ban on `builtins.list.__getitem__` and the like no longer hangs on type aliases that refer to each other**, as in
  `Rows = List["Tree"]` and `Tree = Union[Rows, Table]`. It no longer asks for the types around the brackets when the name before them can only be
  one class or one form from `typing`. With other names, and with any rule that asks for the type of a value in the same scope,
  such aliases can still hang. These bans also no longer report the brackets of such names as possible in code that a type checker skips, as in
  the `else` of `if TYPE_CHECKING:`.

## 0.4.0 (2026-12-27)

### When you upgrade

- **Security: `guardlint hook` runs rules in Python only for the project that the agent was started in.** For files of another project
  it leaves them out. That includes a git worktree outside the project's folder, and every project if `CLAUDE_PROJECT_DIR` is not set.
  Claude Code sets it for you, but another agent or a script may not. `guardlint check` still runs them all. If you start your agent in a folder without settings, above the project that has them,
  start it in the project instead, or move the settings up. If your hook uses `uv run guardlint hook`, install
  guardlint on the `PATH` or name the project, as in [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#telling-an-agent-after-each-edit).
- **Nine rules are new and on by default:** `no-either-or-assert`, `no-guarded-assert`, `no-unfailing-assert`, `no-skip-on-error` and
  `no-test-detection` in `tests`, `no-error-as-result` and `no-error-hiding-helper` in `exceptions`, and `no-unproven-import` and
  `no-cause-from-error-text` in `guesses`. To take them one at a time, put the others in `ignore`, or record what they find today with
  `guardlint baseline --allow-more`.
- **Tests have rules of their own now.** To leave them as they are, add `tests` to `ignore`. That also turns off `no-test-detection`, which
  is about the code outside of tests. The other new rules also check tests.
- **If you select `structure` or `all`,** you also get the new rules that are off by default, such as `structure/no-discarded-argument`.
  Put the ones that you don't want in `ignore`.

### New

- **A plugin for tests, `tests`.** Coding agents often write tests that pass whatever the code does. All but the last are on by default:
  - `tests/no-either-or-assert` bans accepting either of two answers, as in `assert response.status_code in (200, 404)`.
  - `tests/no-guarded-assert` bans asserting something about a result only if it is there, as in `if users: assert users[0] == "Ann"`.
  - `tests/no-unfailing-assert` bans assertions that can't fail the test, such as `assert len(x) >= 0`, or any inside
    `try` with `except Exception: pass`.
  - `tests/no-skip-on-error` bans skipping a test because anything at all went wrong.
  - `tests/no-test-detection` bans code outside of tests that asks whether a test is running.
  - `tests/no-existence-test` bans tests that only assert that something is there, with `is not None`, `callable()` or `hasattr()`.
- **`exceptions/no-error-as-result`** bans returning the text of an error where a result is expected, as in
  `return f"Error: {error}"`. It is on by default.
- **`guesses/no-get-chain`** bans `.get("a", {}).get("b")`, and **`structure/no-discarded-argument`** bans `del x` and `_ = x` for
  an argument that is never used. Both are off by default.
- **Four new rules**, from mistakes that coding agents made in a trial. The first three are on by default:
  - `guesses/no-unproven-import` bans reading a module's `__file__` without treating `None` as a failed import.
    An empty folder imports without an error.
  - `guesses/no-cause-from-error-text` bans deciding what went wrong by looking for words in an error message.
  - `exceptions/no-error-hiding-helper` bans calling a helper in the same file that runs a function and hides every error in it.
  - `guesses/no-number-for-unknown` bans putting a made-up number where a value is missing. It is off by default.

## 0.3.0 (2026-12-26)

### When you upgrade

- **Give every ban, pattern and text rule a `message`.** An empty one is an error now, also in the settings of a rule, because
  it leaves whoever reads the finding without a way to fix it.
- **Add `Bash` and `PowerShell` to the matcher** of `guardlint hook` in `.claude/settings.json`, and the block for commands that fail, as in
  [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#telling-an-agent-after-each-edit).
  Without that, the hook hears only about edits, as before. The first command also reports old violations in files that you
  changed and have not committed.
- The built-in rules find the same as in 0.2.0, and recorded violations still match.

### New and better

- **`guardlint hook` also finds what an agent changed with a shell command**, such as `sed -i`. It asks git which files
  changed, and tells the agent once after each change. Outside a git repository, it hears only about edits.
- **What guardlint tells an agent** now also says which workarounds are no fix. For
  `attributes/no-dynamic-access`, these are dunder methods, a helper around the lookup, and `Any`.
  The text after the findings says so for every rule, and a file that can't be checked or an exception that is
  wrong comes with a way to fix it.
- **A pre-commit hook that installs guardlint itself**, from
  [guardlint-pre-commit](https://github.com/robbietuk/guardlint-pre-commit). The hook in this repository still works.
- **A source package** on PyPI lets pip build guardlint where no ready-built package fits, such as on
  Windows on ARM. That needs a C compiler and Rust 1.98 or newer.

## 0.2.0 (2026-12-25)

### When you upgrade

- **`exceptions/no-swallowed-errors` is off by default**, because Ruff's `S110` and `S112` find nearly all of the same
  with `check-typed-exception = true`. To keep it, add it to `extend-select`.
- **`attributes/no-dynamic-access`** also reports looking up one attribute through `vars(x)`, `x.__dict__` or
  `x.__getattribute__`, which was a way around it. `attributes/no-dict-access` no longer reports the first
  two, so rename their exceptions.
- **Other rules that can find more:** patterns about `try` match more forms, and code for another operating
  system has its types checked. A ban on a method such as `__enter__` or `__mod__` now also finds `with` and `%`.
  `select = ["all"]` now includes the 16 rules of `modern`.
- **Delete exceptions that no longer match anything.** They fail the check, and recording violations again does not
  clear them.
- **Record old violations again right after upgrading**, before any other change, with
  `guardlint baseline --allow-more`. Some records from 0.1.0 no longer match, mostly in functions whose
  first line is split over several. This also records what the changed rules newly find, so read
  what `guardlint check` reports first.
- **Rules in Python** no longer get uses of a module's function on objects with no known type, such as
  `thing.loads()` for `json.loads`. `use.arguments` is now a tuple, so compare it with `()`, not `[]`.
- **Path patterns that can never match**, such as `.`, `../app` or `/src/app`, are an error.
- **A link to a missing `guardlint.toml` or `guardlint-baseline.json`** is an error, not a project
  without one.
- **`exceptions/no-silent-fallback`** reports a handler that raises only sometimes, as after `if strict:`, and
  otherwise goes on with a fallback.
- **`typing/no-unexplained-ignore`** covers `# nosec` and more settings of mypy, and `# type: ignore[code]` with a
  reason that has no `#` before it. mypy does not read those. It reads everything after `# mypy:` as settings, so the
  reason for one goes on the line above.
- **Two exceptions in one comment** are an error, because the second never counted.
- **A path that is no file or folder**, such as a pipe, is an error, and a folder without Python files gives a warning when
  others were checked too.

### New and better

- **`guardlint check --since origin/main`** reports only what is new since that commit. See
  [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#checking-only-what-a-change-adds).
- **`inline-exceptions = false`** for a rule refuses exceptions in comments, so that only the settings can allow
  something. See [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#rules-that-take-no-exceptions).
- **`--no-python-plugins`** leaves out a project's rules in Python, for code that you do not trust. They
  are no longer loaded when `ignore` or `--select` leaves them out.
- **`comments/no-change-notes`** leaves out blocks such as `.. versionchanged::` in docstrings.
- **`modern/no-old-generics`**, off by default, reports `TypeVar`, `ParamSpec`, `TypeVarTuple` and
  `AnyStr` in projects for Python 3.12 or newer, or that do not say which. See
  [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#rules-that-are-off-by-default).
- **15 more rules in `modern`**, off by default, for what newer versions of Python have a better way to
  write: backports such as `pytz`, import fallbacks that never run, hand-made event loops, `{**a, **b}`
  and more. Each runs only on projects whose Python has the newer way, or that do not say which Python
  they support.
- **`target-version`** says which Python the project supports, when `requires-python` does not.
- **`guardlint hook`** tells Claude Code about each file it edits. See
  [the configuration guide](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md#telling-an-agent-after-each-edit).
- **An exception at the end of a line** still works after a formatter has split that line.
- **Fewer findings that are only possible.** A ban on a function of a module no longer reports
  that name on objects with no known type, and an awaited call is not reported when the banned one can't be
  awaited. For a ban in the settings, `unknown = "report"` brings them back. Several names of a ban in one place are one finding,
  and `check` prints the first 20 for each rule.
- **Rules in Python can compare classes.** Name them in `classes`, and `argument.classes` has those that
  an argument may be an instance of, also for a subclass or `Patient | None`. Comparing
  `argument.type` with a name missed those.
- **Rules in Python can look at the code around a use.** `@file_rule` takes `uses` too, and has
  `file.uses`, `file.node(use)` and `file.parents(use)`. See
  [the guide](https://github.com/robbietuk/guardlint/blob/main/docs/python-plugins.md#rules-about-the-code-around-a-use).
- **Bans on methods** follow `self` into a class inside a method, where it was taken for the inner class.
- **Bans on operators.** A ban on `builtins.str.__mod__` finds `text % value`, and the same goes for other operators,
  comparisons, brackets and `with`.
- **`only-in`** limits a rule to some folders, such as a ban on `infra` in `src/domain`.
- **Patterns about `try`** also match one with more handlers, an `as` name, `else` or `finally`.
- **Code for another operating system** has its types checked, so results are the same on every system.
- **Rules in Python** run in the Python that `python` names, also when it is not a virtual environment, and
  in an active conda environment. A file which that Python can't read is reported as
  `guardlint/not-checked`, and no longer hides all other findings.
- **Control characters** in the checked code are spelled out in text output, so that nothing can hide a line of it.
- **`--format github`** also makes annotations of errors that are not findings.
- **JSON output** says in `certain` whether a finding may be something else.
- **Checking is faster**: about half the time on large projects with the default rules, and a fifth to a
  third less with every rule on and many bans.
- **Recorded violations** stay recorded when only the layout of their code changes.

## 0.1.0 (2026-12-24)

The first version.

- The `check`, `baseline`, `exceptions`, `rules` and `test` commands.
- 13 built-in rules. Six are off by default: three because Ruff or Pyrefly has them, and three
  because their findings seldom led to a change.
- A record of old violations that new ones can't slip into, and `check --exact-baseline` for CI.
- `allow` for errors that may have a fallback and for wording in comments, and `count = "code"` for
  the length of files.
- Bans also cover types in quotes, such as `x: "Any"`.
- Files are read in the encoding they declare.
- Packages for Linux and macOS on both x86-64 and ARM, Alpine on both, and Windows on x86-64.
- Bans, patterns and text rules in configuration, and rules written in Python.
- A time limit for rules written in Python, `time-limit`, of 60 seconds unless it is set.
- Rules written in Python parse each file once for all of them, and can share code with
  `from ._helpers import …`.
