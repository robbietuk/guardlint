"""Opens an issue about a CI failure on main, and a pull request if Claude has a fix.

Reads what the first job of main-failure.yml left in a directory. Everything in it may be
missing, because the issue must also appear when that job failed. Claude wrote part of it, so
the fix is applied and pushed, but never run.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Any

LABEL = "main-failure"
# GitHub allows 65,536 characters in an issue.
LONGEST_PART = 25_000


def run(*command: str, folder: Path | None = None) -> str:
    return subprocess.run(
        command, check=True, cwd=folder, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout.strip()


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace") if path.exists() else ""


def read_json(path: Path) -> dict[str, Any]:
    try:
        return json.loads(read(path))
    except ValueError:
        return {}


def shorten(text: str) -> str:
    return text if len(text) <= LONGEST_PART else text[:LONGEST_PART] + "\n(cut off here)"


def harmless(text: str) -> str:
    """Keeps `@name` from notifying whoever has that name on GitHub, and images from loading."""
    return re.sub(r"@(?=\w)", "@\u200b", text).replace("![", "[").replace("<img", "&lt;img")


def fenced(text: str, language: str) -> str:
    longest = max((len(ticks) for ticks in re.findall(r"`+", text)), default=0)
    fence = "`" * max(3, longest + 1)
    return f"{fence}{language}\n{text}\n{fence}"


def failure(jobs: list[dict[str, Any]]) -> str:
    lines = [f"CI failed on main at {os.environ['HEAD_SHA']}: [the run]({os.environ['RUN_URL']})."]
    lines += [f"- [{job['name']}]({job['url']})" for job in jobs]
    return "\n".join(lines)


def investigation(answer: dict[str, Any], skipped: str) -> tuple[str, str, bool]:
    """The issue's title, what Claude found or why there is nothing, and whether it finished."""
    title = "CI fails on main"
    if skipped:
        return title, f"Claude did not investigate, because {skipped}.", False
    cost = f"about ${answer['total_cost_usd']:.2f}" if "total_cost_usd" in answer else "unknown"
    used = f"_Usage by Claude, at API prices: {cost}._"
    found = answer.get("structured_output")
    if not found or answer.get("is_error"):
        reason = answer.get("subtype", "no answer")
        return title, f"Claude's investigation ended without a result ({reason}).\n\n{used}", False
    kinds = {
        "repository": "The cause is in this repository.",
        "one-off": "This looks like a one-off: run the failed jobs again.",
        "outside": "The cause is outside this repository.",
    }
    diagnosis = shorten(found["diagnosis"])
    title = harmless(" ".join(found["title"].split()))[:100]
    text = f"**{kinds[found['kind']]}**\n\n{diagnosis}\n\n{used}"
    return f"CI fails on main: {title}", text, True


def propose(patch: Path, issue: str) -> str:
    """Opens a pull request with the fix. Returns what to add to the issue."""
    commit = os.environ["HEAD_SHA"]
    # Not Claude's words: in a commit on main, text such as "closes #1" would close that issue.
    title = f"Fix the CI failure in #{issue}"
    branch = f"main-failure/{os.environ['RUN_ID']}-{os.environ['RUN_ATTEMPT']}"
    folder = patch.parent / "fix"
    by_hand = f"Claude's fix:\n\n{fenced(shorten(read(patch)), 'diff')}"
    run("git", "worktree", "add", "-b", branch, str(folder), commit)
    run("git", "apply", "--index", str(patch.resolve()), folder=folder)
    changed = run("git", "diff", "--cached", "--name-only", folder=folder).splitlines()
    if any(name.startswith(".github/workflows/") for name in changed):
        return f"GitHub doesn't let a workflow change workflows. {by_hand}"
    bot = "github-actions[bot]"
    run("git", "config", "user.name", bot, folder=folder)
    run("git", "config", "user.email", f"41898282+{bot}@users.noreply.github.com", folder=folder)
    run("git", "commit", "--message", title, folder=folder)
    run("git", "push", "origin", branch, folder=folder)
    body = (
        f"Fixes #{issue}, which explains the failure and this change. Claude wrote both, "
        "and nobody has reviewed them.\n\n"
        "CI starts here once someone presses **Approve workflows to run**. It covers only Linux. "
        "If something else failed, also start CI by hand on this branch, which covers every system."
    )
    try:
        run(
            "gh",
            "pr",
            "create",
            "--base",
            "main",
            "--head",
            branch,
            "--title",
            title,
            "--body",
            body,
        )
    except subprocess.CalledProcessError:
        # A setting of the repository decides whether workflows may open pull requests.
        repository = f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}"
        address = f"{repository}/compare/{branch}?expand=1"
        return f"Claude's fix is on a branch: [open a pull request from it]({address})."
    return ""


def main(report: Path) -> None:
    jobs = failure(json.loads(os.environ["JOBS"] or "[]"))
    find = ("gh", "issue", "list", "--label", LABEL, "--json", "number", "--jq", ".[].number")
    if existing := run(*find).partition("\n")[0]:
        run("gh", "issue", "comment", existing, "--body", f"It failed again. {jobs}")
        return
    try:
        title, found, finished = investigation(
            read_json(report / "claude.json"), os.environ["SKIPPED"]
        )
    except (AttributeError, KeyError, TypeError, ValueError) as error:
        title = "CI fails on main"
        found = f"Claude's answer could not be read ({type(error).__name__})."
        finished = False
    description = "CI failed on main. While one is open, Claude does not investigate another"
    run(
        "gh", "label", "create", LABEL, "--force", "--color", "B60205", "--description", description
    )
    ending = "Close this once main passes: until then, new failures only get a comment here."
    body = harmless(f"{shorten(jobs)}\n\n{shorten(found)}\n\n{ending}")
    create = ("gh", "issue", "create", "--title", title, "--body", body, "--label", LABEL)
    address = run(*create, "--assignee", os.environ["GITHUB_REPOSITORY_OWNER"])
    issue = address.rsplit("/", 1)[-1]
    patch = report / "fix.patch"
    # Without a diagnosis, the changes may be half of a fix.
    if not finished or not read(patch):
        return
    try:
        note = propose(patch, issue)
    except subprocess.CalledProcessError as error:
        note = (
            f"Claude's fix could not be pushed ({error}).\n\n{fenced(shorten(read(patch)), 'diff')}"
        )
    if note:
        run("gh", "issue", "comment", issue, "--body", note)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
