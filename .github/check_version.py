"""Checks that the version, the changelog and the release tag agree.

On a pull request, the changelog may still hold unreleased changes. On a ``v*`` tag, the tag
must be the version in Cargo.toml, and the changelog must have a dated entry for it.
"""

from __future__ import annotations

import os
import re
import sys
from itertools import pairwise
from pathlib import Path

import tomllib

VERSION = r"\d+\.\d+\.\d+"


def problems(version: str, headings: list[str], tag: str | None) -> list[str]:
    found: list[str] = []
    if not re.fullmatch(VERSION, version):
        found.append(f"{version} in Cargo.toml is not a version such as 1.2.3")
    released: list[str] = []
    for index, heading in enumerate(headings):
        if heading == "Unreleased" and index == 0:
            continue
        match = re.fullmatch(rf"({VERSION}) \(\d{{4}}-\d\d-\d\d\)", heading)
        if match is None:
            found.append(f"changelog: `{heading}` should be like `1.2.3 (2026-01-31)`")
        else:
            released.append(match[1])
    if not headings:
        found.append("changelog: there are no entries")
    numbers = [tuple(map(int, number.split("."))) for number in released]
    if any(newer <= older for newer, older in pairwise(numbers)):
        found.append("changelog: versions must go from newest to oldest")
    if tag is None:
        return found
    if tag != f"v{version}":
        found.append(f"the tag is {tag}, and Cargo.toml says {version}")
    if headings[:1] == ["Unreleased"] or released[:1] != [version]:
        found.append(f"changelog: the first entry should be {version}")
    return found


def main() -> int:
    version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    headings = re.findall(r"^## (.+)$", Path("CHANGELOG.md").read_text(), re.MULTILINE)
    is_tag = os.environ.get("GITHUB_REF_TYPE") == "tag"
    found = problems(version, headings, os.environ["GITHUB_REF_NAME"] if is_tag else None)
    for problem in found:
        print(f"::error::{problem}")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
