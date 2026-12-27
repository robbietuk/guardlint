# Research

What was learned before any product code was written, and later from trying guardlint. The documents are dated
snapshots, the first two from December 23, 2026: they are kept as written, so where they differ
from the code, [decisions.md](../decisions.md) is the one to trust.

| Document | Question it answers |
| --- | --- |
| [How linters take custom rules](how-linters-take-custom-rules.md) | What do 20 existing linters and type checkers do, and what is worth borrowing? |
| [How to build the linter](how-to-build-the-linter.md) | Which approach, what are the risks, and in what order? |
| [Rules from mistakes that agents made](agent-mistakes/README.md) | Which mistakes of coding agents could a rule have found? |
| [Rules from habits in recent code](agent-habits/README.md) | Which habits became common since there are coding agents? |

## Summary

- **No existing tool covers the need.** Ruff, ast-grep and Semgrep are fast but match
  spelling, so they miss aliases or flag look-alikes. Pylint follows names, but took
  3.2 s on 54,000 lines where the Rust test took 0.07 s.
- **It is feasible in Rust.** Ruff's parser and ty's type engine are published as
  libraries. A 75-line program resolved every name in 2.26 million lines in 2.1 s.
- **Python plugins are affordable** if the core sends them only the code they ask for:
  0.03 to 0.09 s on about a million lines.
- **The main cost is maintenance.** Those libraries have no stability promise: 24
  releases in six months.
- **The main strategic risk** is Astral shipping a type-aware linter with custom rules.

One thing changed after the report. It put plugins last; the project owner asked for a
core with plugins from the start, so the plugin interface is part of the first version.
