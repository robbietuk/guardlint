"""Commits and tags every guardlint version on PyPI that this repository does not have yet.

Prints the new tags, one on each line. Pushes nothing.
"""

import json
import re
import subprocess
import urllib.request
from pathlib import Path

INDEX = "https://pypi.org/simple/guardlint/"
PIN = re.compile(r'(?<="guardlint==)\d+\.\d+\.\d+(?=")')
REV = re.compile(r"(?<=rev: v)\d+\.\d+\.\d+")
# Trial versions, such as 0.3.0.dev1, don't match.
WHEEL = re.compile(r"guardlint-(\d+\.\d+\.\d+)-.+\.whl")

Version = tuple[int, ...]


def parse(version: str) -> Version:
    return tuple(int(part) for part in version.split("."))


def published(index: dict) -> list[str]:
    """The released versions that can be installed without compiling, oldest first."""
    versions = {
        match[1]
        for file in index["files"]
        if not file.get("yanked") and (match := WHEEL.fullmatch(file["filename"]))
    }
    return sorted(versions, key=parse)


def missing(versions: list[str], current: str, tags: set[str]) -> list[str]:
    """The versions to add. The current one is among them when it was never tagged."""
    return [
        version
        for version in versions
        if parse(version) >= parse(current) and f"v{version}" not in tags
    ]


def replace(path: Path, pattern: re.Pattern[str], version: str) -> None:
    text, count = pattern.subn(version, path.read_text(encoding="utf-8"))
    if count == 0:
        raise SystemExit(f"{path} does not name a version of guardlint")
    path.write_text(text, encoding="utf-8", newline="\n")


def git(*arguments: str) -> str:
    return subprocess.run(["git", *arguments], check=True, stdout=subprocess.PIPE, text=True).stdout


def main() -> None:
    request = urllib.request.Request(
        INDEX, headers={"Accept": "application/vnd.pypi.simple.v1+json"}
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        versions = published(json.load(response))

    pyproject = Path("pyproject.toml")
    current = PIN.search(pyproject.read_text(encoding="utf-8"))
    if current is None:
        raise SystemExit("pyproject.toml does not name a version of guardlint")

    for version in missing(versions, current[0], set(git("tag").split())):
        replace(pyproject, PIN, version)
        replace(Path("README.md"), REV, version)
        if git("status", "--porcelain", "--untracked-files=no"):
            git("commit", "--all", "--message", f"guardlint {version}")
        git("tag", f"v{version}")
        print(f"v{version}")


if __name__ == "__main__":
    main()
