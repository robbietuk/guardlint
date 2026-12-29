"""Moves the pinned versions of Ruff's and ty's libraries, and of salsa, to the newest ones.

    python3 .github/upgrade_libraries.py                   # changes the files, builds and tests
    python3 .github/upgrade_libraries.py --report folder   # also saves the result there
    python3 .github/upgrade_libraries.py --propose folder  # opens a pull request or issue

upgrade-libraries.yml runs the last two in separate jobs. The new libraries run code while they are
built and tested, so the job that does that can only read. The other one can write, but only
applies the changes and never runs that code. The code could have altered them, though, so changes
to any other file are refused, and a person has to read the rest before merging.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import urllib.request
from pathlib import Path
from typing import Any

from main_failure import fenced, harmless, run, shorten
from third_party_licenses import COPIES, saved_copy, shipped_crates

LABEL = "library-upgrade"
MANIFEST = Path("Cargo.toml")
# All that an upgrade changes by itself.
CHANGED = re.compile(
    r"Cargo\.(toml|lock)|THIRD-PARTY-LICENSES\.txt|\.github/licenses/[0-9a-f]{40}\.txt"
)
BRANCHES = "upgrade-libraries/"
PINNED = re.compile(r'^((?:ruff|ty)_\w+|salsa)( = (?:\{ version = )?"=)([\d.]+)"', re.MULTILINE)
VERSION = re.compile(r"\d+\.\d+\.\d+")
BY_HAND = "CONTRIBUTING.md, under *Upgrading Ruff's and ty's libraries*, says how to go on by hand."


class CannotUpgrade(Exception):
    """The versions that belong together could not be worked out."""


def order(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.split("."))


def releases(crate: str) -> dict[str, dict[str, Any]]:
    """What crates.io says about each version that can be used, without trial versions."""
    address = f"https://index.crates.io/{crate[:2]}/{crate[2:4]}/{crate}"
    with urllib.request.urlopen(address, timeout=60) as response:
        entries = [json.loads(line) for line in response.read().decode().splitlines()]
    return {
        entry["vers"]: entry
        for entry in entries
        if not entry["yanked"] and VERSION.fullmatch(entry["vers"])
    }


def newest(pins: dict[str, str]) -> dict[str, str]:
    """The versions to pin: one for all of Ruff's and ty's, and the salsa that they ask for."""
    published = {crate: releases(crate) for crate in pins if crate != "salsa"}
    version = max((found for crate in published.values() for found in crate), key=order)
    if missing := [crate for crate, found in published.items() if version not in found]:
        raise CannotUpgrade(
            f"Version {version} is out, but not of {', '.join(missing)}. Either it was still being "
            "published, or Ruff has renamed or dropped a library."
        )
    if order(version) <= max(order(pins[crate]) for crate in published):
        return pins
    needs = {need["name"]: need["req"] for need in published["ruff_db"][version]["deps"]}
    # The lowest version that it accepts is the one that Ruff and ty were made with.
    salsa = re.fullmatch(r"[\^=]?(\d+\.\d+\.\d+)", needs.get("salsa", ""))
    if salsa is None:
        raise CannotUpgrade(
            f"ruff_db {version} asks for salsa {needs.get('salsa')!r}, which is not one version."
        )
    return {crate: salsa[1] if crate == "salsa" else version for crate in pins}


def pinned(manifest: str) -> dict[str, str]:
    return {match[1]: match[3] for match in PINNED.finditer(manifest)}


def with_pins(manifest: str, pins: dict[str, str]) -> str:
    return PINNED.sub(lambda match: f'{match[1]}{match[2]}{pins[match[1]]}"', manifest)


def attempt(*command: str) -> tuple[bool, str]:
    """Runs a command and shows its output on the way. Returns whether it worked, and the output."""
    print(f"$ {' '.join(command)}", flush=True)
    lines: list[str] = []
    with subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        errors="replace",
        env={**os.environ, "CARGO_TERM_COLOR": "never"},
    ) as process:
        assert process.stdout is not None
        for line in process.stdout:
            print(line, end="", flush=True)
            lines.append(line)
    return process.returncode == 0, "".join(lines).strip()


def problem(what: str, output: str) -> str:
    return f"**{what}**\n\n{fenced(shorten(output), 'text')}"


def ruffs_license() -> Path:
    return saved_copy(next(crate for crate in shipped_crates() if crate["name"] == "ruff_db"))


def replace_license(old: Path) -> None:
    """Saves the licence of the new versions, because Ruff's and ty's crates come without one."""
    new = ruffs_license()
    if new == old:
        return
    address = f"https://raw.githubusercontent.com/astral-sh/ruff/{new.stem}/LICENSE"
    with urllib.request.urlopen(address, timeout=60) as response:
        new.write_bytes(response.read())
    old.unlink(missing_ok=True)


def save_patch(report: Path) -> None:
    # Git leaves new files out until they are added. That stages removed ones, hence HEAD.
    run("git", "add", "--intent-to-add", str(COPIES))
    run("git", "diff", "HEAD", f"--output={(report / 'upgrade.patch').resolve()}")


def upgrade(report: Path | None) -> dict[str, Any] | None:
    """Changes the files and tries them. Returns None if there is nothing newer."""
    manifest = MANIFEST.read_text(encoding="utf-8")
    old = pinned(manifest)
    try:
        new = newest(old)
    except CannotUpgrade as error:
        return {"version": None, "moved": "", "builds": False, "problems": [str(error)]}
    if new == old:
        return None
    old_license = ruffs_license()
    MANIFEST.write_text(with_pins(manifest, new), encoding="utf-8", newline="\n")
    result: dict[str, Any] = {
        "version": new["ruff_db"],
        "moved": f"`ruff_*` and `ty_*` from {old['ruff_db']} to {new['ruff_db']}, "
        f"and `salsa` from {old['salsa']} to {new['salsa']}.",
        "builds": False,
        "problems": [],
    }
    print(result["moved"], flush=True)
    # Moves only what the new versions need. The other dependencies stay as they are.
    worked, output = attempt("cargo", "update", "--workspace")
    if not worked:
        result["problems"].append(problem("Cargo finds no versions that fit together.", output))
        return result
    try:
        replace_license(old_license)
    except OSError as error:
        print(error, flush=True)  # The next command says which licence is missing.
    worked, output = attempt(sys.executable, ".github/third_party_licenses.py")
    if not worked:
        result["problems"].append(problem("The licences could not be updated.", output))
    if report:
        save_patch(report)
    test = ("cargo", "test", "--workspace", "--locked", "--quiet")
    worked, output = attempt(*test, "--no-run", "--message-format", "short")
    if not worked:
        result["problems"].append(problem("guardlint does not build with them.", output))
        return result
    result["builds"] = True
    worked, output = attempt(*test, "--no-fail-fast")
    if not worked:
        result["problems"].append(problem("Tests fail.", output))
    return result


def find_issues() -> list[dict[str, Any]]:
    find = ("gh", "issue", "list", "--label", LABEL, "--state", "open", "--json", "number,title")
    return json.loads(run(*find))


def open_issue(title: str, body: str) -> None:
    """Opens an issue, or updates the one that is open, so that there is never more than one."""
    if existing := find_issues():
        number = str(existing[0]["number"])
        # The same version again has nothing new to say.
        if existing[0]["title"] != title:
            run("gh", "issue", "edit", number, "--title", title)
            run("gh", "issue", "comment", number, "--body", body)
        return
    description = "The monthly upgrade of Ruff's and ty's libraries needs someone"
    run(
        "gh", "label", "create", LABEL, "--force", "--color", "FBCA04", "--description", description
    )
    create = ("gh", "issue", "create", "--title", title, "--body", body, "--label", LABEL)
    run(*create, "--assignee", os.environ["GITHUB_REPOSITORY_OWNER"])


def push(patch: Path, branch: str, title: str) -> None:
    run("git", "switch", "--create", branch)
    run("git", "apply", "--index", str(patch.resolve()))
    # A rename would show only the new name.
    changed = run("git", "diff", "--cached", "--name-only", "--no-renames").splitlines()
    if unexpected := [name for name in changed if not CHANGED.fullmatch(name)]:
        sys.exit(f"The patch changes more than an upgrade does: {unexpected}")
    bot = "github-actions[bot]"
    run("git", "config", "user.name", bot)
    run("git", "config", "user.email", f"41898282+{bot}@users.noreply.github.com")
    run("git", "commit", "--message", title)
    run("git", "push", "origin", branch)


def open_pull_request(patch: Path, version: str, title: str, text: str) -> None:
    branch = BRANCHES + version
    find = ("gh", "pr", "list", "--json", "number,headRefName", "--limit", "100", "--state")
    # A closed one was turned down.
    if json.loads(run(*find, "all", "--head", branch)):
        return
    # Someone may have gone on from an earlier run's branch, so that is left alone.
    if not run("git", "ls-remote", "--heads", "origin", branch):
        push(patch, branch, title)
    # The pull request's own CI waits for someone's approval, and covers only Linux.
    run("gh", "workflow", "run", "ci.yml", "--ref", branch)
    body = (
        f"{text}\n\n"
        "Before merging, compare findings and speed with main, as CONTRIBUTING.md describes under "
        "*Upgrading Ruff's and ty's libraries*. The tests don't show new findings in real code.\n\n"
        f"CI was started on `{branch}`, on every system. After another push to it, start it again "
        "on the Actions page, under CI, *Run workflow*. The pull request's own run covers only "
        "Linux, and starts once someone presses **Approve workflows to run**."
    )
    for earlier in json.loads(run(*find, "open")):
        if earlier["headRefName"].startswith(BRANCHES):
            body += f"\n\nThis replaces #{earlier['number']}, which can be closed."
    # Merging then closes the issue about an upgrade that failed.
    closes = "".join(f"\n\nCloses #{issue['number']}" for issue in find_issues())
    create = ("gh", "pr", "create", "--base", "main", "--head", branch, "--title", title)
    try:
        run(*create, "--body", body + closes, "--assignee", os.environ["GITHUB_REPOSITORY_OWNER"])
    except subprocess.CalledProcessError:
        # A setting of the repository decides whether workflows may open pull requests.
        repository = f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}"
        address = f"{repository}/compare/{branch}?expand=1"
        open_issue(title, f"[Open a pull request from the branch]({address}).\n\n{body}")


def propose(report: Path) -> None:
    result = json.loads((report / "result.json").read_text(encoding="utf-8"))
    version = result["version"]
    # The new libraries' code ran in the job that wrote this.
    if version is not None and not VERSION.fullmatch(version):
        sys.exit(f"Not a version: {version!r}")
    text = harmless("\n\n".join([result["moved"], *result["problems"]]).strip())
    text += f"\n\nFrom [this run]({os.environ['RUN_URL']})."
    if result["builds"]:
        title = f"Upgrade Ruff's and ty's libraries to {version}"
        open_pull_request(report / "upgrade.patch", version, title, text)
    else:
        title = f"Ruff's and ty's libraries can't be upgraded{f' to {version}' if version else ''}"
        open_issue(title, f"{text}\n\n{BY_HAND}")


def main(arguments: list[str]) -> int:
    match arguments:
        case ["--propose", folder]:
            propose(Path(folder))
            return 0
        case ["--report", folder]:
            report = Path(folder)
            report.mkdir(parents=True, exist_ok=True)
        case []:
            report = None
        case _:
            sys.exit(__doc__)
    result = upgrade(report)
    if result is None:
        print("The pinned versions are the newest.")
        return 0
    if report:
        (report / "result.json").write_text(json.dumps(result), encoding="utf-8")
        return 0  # The other job says what went wrong.
    # The output of the commands is above already.
    for text in result["problems"]:
        print(text.partition("\n")[0])
    return 1 if result["problems"] else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
