# Rules from mistakes that agents made

Prototypes from December 26, 2026. They are not part of guardlint. They come from reading 16 solutions that
coding agents wrote for four tasks in one project, and the list of problems that reviewers found in them.

Try them in a project by copying both files, or run their examples here with `guardlint test --config guardlint.toml`.

| Rule | In the new code, without tests | In six packages (138,000 lines) |
| --- | --- | --- |
| `no-unproven-import` | 6 findings, in all 4 solutions of one task | 12 |
| `no-guessing-from-error-text` | 7, in 7 of the 8 solutions of two tasks | 6 |
| `no-error-hiding-helper` | 5, in 5 solutions | 0 |
| `no-number-for-unknown` | 4, in all 4 solutions of one task | 58 |
| `no-second-copy` | 2 comments, in 2 of the 4 solutions of one task | 1 |
| `no-exec` | 4, in all 4 solutions of one task | 0 |

The packages are black 25.1.0, flask 3.1.1, httpx 0.28.1, pip 25.1.1 without what it bundles, pydantic 2.11.7 and
rich 14.0.0. Ruff 0.17.8 (`--select ALL --preview`) and Pyrefly 1.5.3 (strict) report none of these mistakes in small
examples. Ruff's `S606` does report `os.execve`, but as a security matter.

Whether an agent that reads these messages writes better code is not tested.

## Tried and left out

- **Testing `str | None` by truth.** It mixes up empty and missing, which was behind one problem in all four
  solutions of a task. But the rule found the right line in only one of them, and had 105 findings in the packages.
- **Turning a missing value into "(unknown)".** Nearly always right in a report.
- **Reading `os.environ` outside the settings.** Already number 20 in issue #13, and a `[[ban]]` can do it today.
