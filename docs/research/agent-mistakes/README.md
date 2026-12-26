# Rules from mistakes that agents made

Notes from December 26, 2026. Coding agents wrote 16 solutions for four tasks in one project, and reviewers
listed the problems in them. This is what became of the question whether a rule could have found them.

Of 17 serious problems, counting each solution that had one:

| Could a rule have helped? | Problems |
| --- | --- |
| Yes, `guesses/no-unproven-import` points at the line | 4 |
| Only a ban that asks a question, `no-exec` in [Lints to copy](../../adding-lints.md#lints-to-copy) | 3 |
| Only a ban that fits that one project | 2 |
| Another tool does it, `mixed-line-ending` in pre-commit | 1 |
| No, the code looks fine and behaves wrongly | 7 |

The other rules come from habits that led to smaller problems or to none yet: `guesses/no-cause-from-error-text`,
`guesses/no-number-for-unknown`, `exceptions/no-error-hiding-helper` and `no-second-copy`, which is also there to copy.
[Evaluation](../../evaluation.md#rules-from-mistakes-that-agents-made) has their findings.

The packages used to look for false alarms are black 25.1.0, flask 3.1.1, httpx 0.28.1, pip 25.1.1 without what it bundles, pydantic 2.11.7
and rich 14.0.0. Ruff 0.17.8 (`--select ALL --preview`) and Pyrefly 1.5.3 (strict) report none of these mistakes in small
examples, with two exceptions in Ruff. `BLE001` reports the `except Exception` in a helper that hides errors, but not the calls to it. `S606` reports
`os.execve`, but as a security matter.

## Tried and left out

- **Testing `str | None` by truth.** It mixes up empty and missing, which was behind one problem in all four
  solutions of a task. But the rule found the right line in only one of them, and had 105 findings in the packages.
- **Turning a missing value into "(unknown)".** Nearly always right in a report.
- **Reading `os.environ` outside the settings.** Already number 20 in issue #13, and a `[[ban]]` can do it today.
