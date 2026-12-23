# How well it works

Measured on December 23, 2026 on 4 cores, with version 0.1.0 before release.

## Speed

`python benchmark/run.py path/to/guardlint path/to/code` runs the same four checks in
guardlint and in Pylint 4.2.1, each starting from nothing. The `getattr` ban in Pylint is
[a small checker](../benchmark/pylint_getattr.py) that infers what is called.

| Code | Files | Lines | guardlint | guardlint, every rule | Pylint |
| --- | --- | --- | --- | --- | --- |
| Pylint's own source | 189 | 53,819 | 0.11 s | 0.11 s | 3.54 s |
| PETProjectionDataVisualization `src` | 32 | 3,528 | 0.04 s | 0.05 s | 1.05 s |
| Python 3.13's library and its installed packages | 6,508 | over 2.2 million | | 3.9 s | not run |

That is 24 to 34 times faster on the same checks.

## Does it find everything?

- **Dynamic attribute access.** A separate script searched the standard library for every use
  of `getattr`, `setattr`, `hasattr` and `delattr` by spelling. guardlint reported 6,569 of
  6,583 lines. The other 14 are correct to skip: the name there is a parameter or a local
  variable. It also found 296 lines the search could not, such as
  `attrgetter`.
- **Attributes created outside `__init__`.** guardlint found 70 on Pylint's source and Pylint
  found 74. The two count differently: guardlint reports each attribute once per class, and
  accepts `setup_method` as a place to create them.
- **No crashes** on any of the 6,508 files.

## On a real project

PETProjectionDataVisualization passes Pyrefly in strict mode with no errors. guardlint
reports 47 findings in the 43 files under `src`, `scripts` and `packaging`: 20 dynamic
attribute accesses, 8 hidden errors, 6 large classes, 6 casts, 5 unexplained ignores, one use
of `Any` and one of `vars`. All of them match what their rules ban. Whether each should
change is for the project to decide.

An earlier version had one false alarm: the rule about comments that narrate an edit matched
"new values may need wider tiles". That word was removed from the rule.

## Known gaps

- Names inside string annotations, such as `x: "Any"`, are not checked.
- A target reached through an attribute that renames it is missed. See decision 9.
- A banned method on an object with no known type is reported as possible, so code without
  type hints gets more findings to judge.
- The comment rules match wording in English, and will have false alarms.
- Memory and speed on a repository much larger than the standard library are not measured.
