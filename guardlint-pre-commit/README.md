# guardlint for pre-commit

A [pre-commit](https://pre-commit.com/) hook that installs and runs
[guardlint](https://github.com/robbietuk/guardlint), a linter for your project's own rules about
Python code. It also works with [prek](https://github.com/j178/prek).

Add this to `.pre-commit-config.yaml`:

```yaml
repos:
- repo: https://github.com/robbietuk/guardlint-pre-commit
  rev: v0.2.0
  hooks:
  - id: guardlint
```

Then turn it on, and check everything once:

```sh
pre-commit install
pre-commit run guardlint --all-files
```

The version of this repository is the version of guardlint. `pre-commit autoupdate` moves to the
newest one. The hook needs Python 3.10 or newer.

## Where it looks for your packages

A ban on something from a package, such as `requests.Session.get`, works fully only when guardlint can
see that package. The hook looks in the `.venv` folder next to your settings.

**If your environment is elsewhere**, as with conda, the hook can't see it, even when it is active,
because pre-commit runs the hook in an environment of its own. guardlint then finds less, and warns
when a rule names a package that it can't see. Do one of these:

- Name the packages that your rules are about, so that pre-commit installs them for the hook:

  ```yaml
  - id: guardlint
    additional_dependencies: [requests==2.32.5]
  ```

- If the environment is always in the same place, set
  [`python`](https://github.com/robbietuk/guardlint/blob/main/docs/configuration.md) in
  guardlint's settings to its path.
- Install guardlint in your environment, and use
  [the hook that runs it from there](https://github.com/robbietuk/guardlint#add-it-to-pre-commit).

Rules written in Python run with the Python of the same environment, so the same goes for the packages they
import.

## How this repository is updated

Nothing here is edited for a release. Every six hours the
[*Follow PyPI*](https://github.com/robbietuk/guardlint-pre-commit/actions/workflows/update.yml) workflow looks for new
versions of guardlint, tests the hook with them, and adds a commit and a tag for each.

GitHub turns the schedule off when a repository has had no activity for 60 days. After a release
of guardlint, check that its tag is here. If it isn't, enable the workflow on that page and press
*Run workflow*.

Please report problems in [guardlint's issues](https://github.com/robbietuk/guardlint/issues).
