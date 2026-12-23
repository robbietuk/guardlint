# How well it works

Measured on December 23, 2026 on 4 cores, with version 0.1.0 before release.

## Speed

`python benchmark/run.py path/to/guardlint path/to/code` runs the same four checks in
guardlint and in Pylint 4.2.1, each starting from nothing. The `getattr` ban in Pylint is
[a small checker](../benchmark/pylint_getattr.py) that infers what is called.

| Code | Files | Lines | guardlint | guardlint, every rule | Pylint |
| --- | --- | --- | --- | --- | --- |
| Pylint's own source | 189 | 53,819 | 0.12 s | 0.13 s | 3.57 s |
| PETProjectionDataVisualization `src` | 32 | 3,528 | 0.05 s | 0.05 s | 1.37 s |
| Python 3.13's library and its installed packages | 6,508 | over 2.2 million | | 4.1 s | not run |

That is about 30 times faster on the same checks.

## Does it find everything?

- **Dynamic attribute access.** A separate script searched the standard library for every use
  of `getattr`, `setattr`, `hasattr` and `delattr` by spelling. guardlint reported 6,569 of
  6,583 lines. The four of the other 14 that were read are correct to skip: the name there is
  a parameter or a local variable. It also found 296 lines the search could not, such as
  `attrgetter`.
- **Attributes created outside `__init__`.** guardlint found 70 on Pylint's source and Pylint
  found 74. The two count differently: guardlint reports each attribute once per class, and
  accepts `setup_method` as a place to create them.
- **No crashes** on any of the 6,508 files.

## On a real project

PETProjectionDataVisualization passes Pyrefly in strict mode with no errors. guardlint
reported 44 findings in its 43 files under `src`, `scripts` and `packaging`: 20 dynamic
attribute accesses, 8 hidden errors, 6 casts, 5 unexplained ignores, and 5 others.

One was a false alarm from the rule about comments that narrate an edit, which matched
"new values may need wider tiles". That word was removed from the rule. The others match what
their rules ban. Whether each should change is for the project to decide.

## Known gaps

- Names inside string annotations, such as `x: "Any"`, are not checked.
- A target reached through an attribute that renames it is missed. See decision 9.
- A banned method on an object with no known type is reported as possible, so code without
  type hints gets more findings to judge.
- The comment rules match wording in English, and will have false alarms.
- Memory and speed on a repository much larger than the standard library are not measured.
