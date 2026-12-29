"""Tests upgrade_libraries.py. Run with: python3 -m unittest discover .github"""

from __future__ import annotations

import io
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

import upgrade_libraries
from upgrade_libraries import CannotUpgrade, newest, order, pinned, propose, save_patch, with_pins

MANIFEST = """\
[workspace.package]
version = "0.4.0"

[workspace.dependencies]
ruff_db = { version = "=0.0.9", features = ["os"] }
ty_vendored = "=0.0.9"
salsa = "=0.28.7"
regex = "1"
"""
PINS = {"ruff_db": "0.0.9", "ty_vendored": "0.0.9", "salsa": "0.28.7"}


def release(salsa: str) -> dict[str, Any]:
    return {"deps": [{"name": "salsa", "req": salsa}, {"name": "regex", "req": "^1"}]}


class Versions(unittest.TestCase):
    def newest(self, **published: dict[str, dict[str, Any]]) -> dict[str, str]:
        with mock.patch.object(upgrade_libraries, "releases", published.__getitem__):
            return newest(PINS)

    def test_only_the_pinned_versions_change(self) -> None:
        self.assertEqual(pinned(MANIFEST), PINS)
        new = {"ruff_db": "0.0.10", "ty_vendored": "0.0.10", "salsa": "0.29.0"}
        expected = MANIFEST.replace("=0.0.9", "=0.0.10").replace("=0.28.7", "=0.29.0")
        self.assertEqual(with_pins(MANIFEST, new), expected)

    def test_the_real_manifest_is_understood(self) -> None:
        manifest = (Path(__file__).parent.parent / "Cargo.toml").read_text(encoding="utf-8")
        pins = pinned(manifest)
        lines = [line.split(" ")[0] for line in manifest.splitlines() if '"=' in line]
        self.assertEqual(list(pins), lines)
        self.assertEqual(len({pins[crate] for crate in pins if crate != "salsa"}), 1)

    def test_all_move_to_the_newest_and_salsa_to_what_it_asks_for(self) -> None:
        versions = {"0.0.9": release("^0.28.7"), "0.0.10": release("^0.29.0")}
        self.assertEqual(
            self.newest(ruff_db=versions, ty_vendored=versions),
            {"ruff_db": "0.0.10", "ty_vendored": "0.0.10", "salsa": "0.29.0"},
        )

    def test_nothing_moves_back(self) -> None:
        versions = {"0.0.8": release("^0.28.5")}
        self.assertEqual(self.newest(ruff_db=versions, ty_vendored=versions), PINS)

    def test_a_library_without_the_newest_version_stops_it(self) -> None:
        old = {"0.0.9": release("^0.28.7")}
        with self.assertRaisesRegex(CannotUpgrade, "0.0.10 is out, but not of ty_vendored"):
            self.newest(ruff_db={**old, "0.0.10": release("^0.29.0")}, ty_vendored=old)

    def test_an_unclear_salsa_stops_it(self) -> None:
        versions = {"0.0.10": release(">=0.29, <0.31")}
        with self.assertRaisesRegex(CannotUpgrade, "asks for salsa"):
            self.newest(ruff_db=versions, ty_vendored=versions)

    def test_the_licence_is_replaced_by_that_of_the_new_commit(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            old, new = Path(folder, "a" * 40 + ".txt"), Path(folder, "b" * 40 + ".txt")
            old.write_text("old")
            with (
                mock.patch.object(upgrade_libraries, "ruffs_license", return_value=new),
                mock.patch("urllib.request.urlopen", return_value=io.BytesIO(b"new")) as fetch,
            ):
                upgrade_libraries.replace_license(old)
                upgrade_libraries.replace_license(new)
            fetch.assert_called_once()
            self.assertIn(f"/astral-sh/ruff/{'b' * 40}/LICENSE", fetch.call_args.args[0])
            self.assertEqual([path.name for path in Path(folder).iterdir()], [new.name])
            self.assertEqual(new.read_text(), "new")

    def test_versions_are_compared_as_numbers(self) -> None:
        self.assertGreater(order("0.0.10"), order("0.0.9"))


class Propose(unittest.TestCase):
    """Uses a real repository and remote, and records what `gh` would have been asked."""

    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.report = Path(temporary.name, "report")
        self.report.mkdir()
        work = Path(temporary.name, "work")
        self.git("init", "--quiet", "--bare", str(Path(temporary.name, "remote")))
        self.git("init", "--quiet", "--initial-branch", "main", str(work))
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(work)
        self.git("remote", "add", "origin", str(Path(temporary.name, "remote")))
        self.licenses = Path(".github/licenses")
        self.licenses.mkdir(parents=True)
        self.old_license = self.licenses / f"{'a' * 40}.txt"
        for file in (Path("Cargo.toml"), Path("build.rs"), self.old_license):
            file.write_text("old\n")
        self.git("add", ".")
        self.git("-c", "user.name=a", "-c", "user.email=a", "commit", "--quiet", "-m", "Start")
        self.asked: list[tuple[str, ...]] = []
        self.answers = {"issue list": "[]", "pr list": "[]"}
        self.refused = ""
        settings = {
            "GITHUB_REPOSITORY": "owner/project",
            "GITHUB_REPOSITORY_OWNER": "owner",
            "GITHUB_SERVER_URL": "https://github.com",
            "RUN_URL": "https://github.com/run",
        }
        for patch in (
            mock.patch.dict(os.environ, settings),
            mock.patch.object(upgrade_libraries, "run", self.run_command),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def git(self, *arguments: str) -> str:
        return subprocess.run(
            ["git", *arguments], check=True, capture_output=True, encoding="utf-8"
        ).stdout.strip()

    def run_command(self, *command: str) -> str:
        if command[0] == "git":
            return self.git(*command[1:])
        self.asked.append(command)
        what = " ".join(command[1:3])
        if what == self.refused:
            raise subprocess.CalledProcessError(1, command)
        if what == "pr list" and "open" in command:
            return self.answers.get("pr list open", "[]")
        return self.answers.get(what, "")

    def propose(self, *, builds: bool, problems: list[str], file: str = "Cargo.toml") -> list[str]:
        """Returns the `gh` commands that changed something."""
        Path(file).write_text("new\n")
        save_patch(self.report)
        self.git("add", ".")
        self.git("reset", "--quiet", "--hard")
        result = {"version": "0.0.10", "moved": "Moved.", "builds": builds, "problems": problems}
        (self.report / "result.json").write_text(json.dumps(result))
        self.asked.clear()
        propose(self.report)
        return [" ".join(ask[1:3]) for ask in self.asked if ask[2] != "list"]

    def body(self) -> str:
        ask = next(ask for ask in self.asked if "--body" in ask)
        return ask[ask.index("--body") + 1]

    def test_a_pull_request_with_ci(self) -> None:
        done = self.propose(builds=True, problems=["Tests fail for @someone."])
        self.assertEqual(done, ["workflow run", "pr create"])
        self.assertIn("Tests fail", self.body())
        self.assertNotIn("@someone", self.body())
        pushed = self.git("show", "origin/upgrade-libraries/0.0.10:Cargo.toml")
        self.assertEqual(pushed, "new")

    def test_the_next_run_leaves_it_alone(self) -> None:
        self.propose(builds=True, problems=[])
        self.git("switch", "--quiet", "main")
        self.answers["pr list"] = '[{"number": 1, "headRefName": "upgrade-libraries/0.0.10"}]'
        self.assertEqual(self.propose(builds=True, problems=[]), [])

    def test_a_closed_pull_request_without_its_branch_stays_closed(self) -> None:
        self.answers["pr list"] = '[{"number": 1, "headRefName": "upgrade-libraries/0.0.10"}]'
        self.assertEqual(self.propose(builds=True, problems=[]), [])
        self.assertEqual(self.git("ls-remote", "origin"), "")

    def test_ci_that_could_not_be_started_is_started_by_the_next_run(self) -> None:
        self.refused = "workflow run"
        with self.assertRaises(subprocess.CalledProcessError):
            self.propose(builds=True, problems=[])
        self.git("switch", "--quiet", "main")
        self.refused = ""
        self.assertEqual(self.propose(builds=True, problems=[]), ["workflow run", "pr create"])

    def test_it_names_what_it_replaces_and_closes(self) -> None:
        self.answers["issue list"] = '[{"number": 5, "title": "An older version"}]'
        self.answers["pr list open"] = json.dumps(
            [
                {"number": 7, "headRefName": "upgrade-libraries/0.0.9"},
                {"number": 8, "headRefName": "something-else"},
            ]
        )
        self.propose(builds=True, problems=[])
        self.assertIn("This replaces #7,", self.body())
        self.assertNotIn("#8", self.body())
        self.assertIn("\nCloses #5", self.body())

    def test_an_issue_links_to_the_branch_when_pull_requests_are_not_allowed(self) -> None:
        self.refused = "pr create"
        done = self.propose(builds=True, problems=[])
        self.assertEqual(done, ["workflow run", "pr create", "label create", "issue create"])
        issue = self.asked[-1]
        link = "https://github.com/owner/project/compare/upgrade-libraries/0.0.10?expand=1"
        self.assertIn(link, issue[issue.index("--body") + 1])

    def test_a_failed_build_gives_an_issue_and_no_branch(self) -> None:
        done = self.propose(builds=False, problems=["error[E0599]"])
        self.assertEqual(done, ["label create", "issue create"])
        self.assertIn("error[E0599]", self.body())
        self.assertEqual(self.git("ls-remote", "origin"), "")

    def test_there_is_one_issue_at_a_time(self) -> None:
        self.answers["issue list"] = '[{"number": 5, "title": "An older version"}]'
        done = self.propose(builds=False, problems=["error"])
        self.assertEqual(done, ["issue edit", "issue comment"])
        title = "Ruff's and ty's libraries can't be upgraded to 0.0.10"
        self.answers["issue list"] = json.dumps([{"number": 5, "title": title}])
        self.assertEqual(self.propose(builds=False, problems=["error"]), [])

    def test_the_new_licence_is_pushed_and_the_old_one_removed(self) -> None:
        self.old_license.unlink()
        file = f".github/licenses/{'b' * 40}.txt"
        self.propose(builds=True, problems=[], file=file)
        branch = "origin/upgrade-libraries/0.0.10"
        pushed = self.git("ls-tree", "-r", "--name-only", branch, ".github/licenses")
        self.assertEqual(pushed, file)
        self.assertEqual(self.git("show", f"{branch}:{file}"), "new")

    def test_a_renamed_file_is_never_pushed(self) -> None:
        Path("build.rs").rename(self.licenses / f"{'b' * 40}.txt")
        with self.assertRaisesRegex(SystemExit, "build.rs"):
            self.propose(builds=True, problems=[])
        self.assertEqual(self.git("ls-remote", "origin"), "")

    def test_other_files_are_never_pushed(self) -> None:
        with self.assertRaisesRegex(SystemExit, "build.rs"):
            self.propose(builds=True, problems=[], file="build.rs")
        self.assertEqual(self.git("ls-remote", "origin"), "")


if __name__ == "__main__":
    unittest.main()
