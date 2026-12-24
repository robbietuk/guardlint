# Changelog

What the version numbers mean is in [CONTRIBUTING.md](CONTRIBUTING.md#versions).

## Unreleased

The first version, which will be 0.1.0.

- The `check`, `baseline`, `exceptions`, `rules` and `test` commands.
- 13 built-in rules. Three are off by default, because Ruff or Pyrefly has them.
- A record of old violations that new ones can't slip into, and `check --exact-baseline` for CI.
- Bans, patterns and text rules in configuration, and rules written in Python.
- A time limit for rules written in Python, `time-limit`, of 60 seconds unless it is set.
