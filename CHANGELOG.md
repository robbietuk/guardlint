# Changelog

What the version numbers mean is in [CONTRIBUTING.md](CONTRIBUTING.md#versions).

## Unreleased

- **`modern/no-old-generics`**, off by default, reports `TypeVar`, `ParamSpec`, `TypeVarTuple` and
  `AnyStr` in projects for Python 3.12 or newer. See
  [the configuration guide](docs/configuration.md#rules-that-are-off-by-default).
- **`target-version`** says which Python the project supports, when `requires-python` does not.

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
