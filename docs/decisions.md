# Decision log

Each entry says what was decided, why, and how hard it is to change. Newest last.

## 1. The name is guardlint

**Why:** guardrails enforced by linting. On December 23, 2026 it was free on PyPI and
crates.io. Two tiny GitHub repositories have similar names, neither with any stars.
**To change:** easy until the first release, hard after.

## 2. Built on Ruff's and ty's libraries, at one pinned version

**Why:** ty's engine works out what a name refers to and what type a value has. Nothing
else fast enough offers that. The libraries have no stability promise, so the version is
pinned exactly, `Cargo.lock` is committed, and only the core crate talks to ty.
**To change:** hard. This is the foundation.

## 3. Plugins come first, not last

**Why:** the research report suggested config rules first and plugins later. The owner
asked for a core library with plugins from the start, and that wins.
**To change:** not planned.

## 4. PETProjectionDataVisualization supplies code, not a test bed

**Why:** the request was "a nice test bed, but let's not do it. You can bring a lot of
the code in from there." This was read as: do not wire guardlint into that repository, but
use its code for good and bad examples and for trying the rules out.
**To change:** easy.

## 5. Apache-2.0 licence

**Why:** the owner's other public Python project uses it, and it is compatible with the
MIT licence of Ruff and ty.
**To change:** easy while there is one contributor.

## 6. GitHub issues are the to-do list

**Why:** the owner asked for issues, pull requests and Actions to be the record. Work is
tracked there, not in a file. Automatic Claude review and triggers is an issue for later.
**To change:** easy.
