"""Runs the hook with pre-commit in small projects, as a user would.

Tests the commit that is checked out, or the tag or commit in the variable HOOK_REV.
"""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SETTINGS = """\
[[ban]]
id = "no-direct-http"
names = ["requests.Session.get"]
message = "Call our wrapper."
"""
# Only a guardlint that knows the types in `requests` sees that this is a banned call.
CODE = """\
import requests


def load(session: requests.Session) -> requests.Response:
    return session.get("https://example.com")
"""


def run(*command: str, folder: Path) -> subprocess.CompletedProcess[str]:
    # An active environment could be found instead of the one under test.
    environment = {
        name: value
        for name, value in os.environ.items()
        if name not in {"VIRTUAL_ENV", "CONDA_PREFIX"}
    }
    return subprocess.run(
        command,
        cwd=folder,
        env=environment | {"PYTHONUTF8": "1"},
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        check=False,
    )


REV = os.environ.get("HOOK_REV") or run("git", "rev-parse", "HEAD", folder=HERE).stdout.strip()


class Hook(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.project = Path(folder.name)
        run("git", "init", folder=self.project)
        self.write(".gitignore", ".venv\n")

    def write(self, name: str, text: str) -> None:
        (self.project / name).write_text(text, encoding="utf-8")

    def check(self, *extra: str) -> tuple[int, str]:
        lines = [
            "repos:",
            f"- repo: '{HERE.as_posix()}'",
            f"  rev: {REV}",
            "  hooks:",
            "  - id: guardlint",
            *extra,
        ]
        self.write(".pre-commit-config.yaml", "\n".join(lines) + "\n")
        run("git", "add", ".", folder=self.project)
        result = run("pre-commit", "run", "--all-files", folder=self.project)
        return result.returncode, result.stdout

    def test_finds_problems(self) -> None:
        self.write("guardlint.toml", SETTINGS.replace("requests.Session.get", "builtins.eval"))
        self.write("app.py", "eval('1')\n")
        code, output = self.check()
        self.assertEqual(code, 1, output)
        self.assertIn("app.py:1:1: local/no-direct-http", output)

    def test_passes_without_problems(self) -> None:
        self.write("app.py", "print('hello')\n")
        code, output = self.check()
        self.assertEqual(code, 0, output)

    def test_runs_the_version_that_is_pinned(self) -> None:
        pyproject = run("git", "show", f"{REV}:pyproject.toml", folder=HERE).stdout
        pinned = re.search(r'"guardlint==(.+)"', pyproject)
        assert pinned is not None, pyproject
        self.write("app.py", "")
        code, output = self.check("    entry: guardlint --version")
        self.assertEqual(code, 0, output)
        self.assertIn(f"guardlint {pinned[1]}\n", output)

    def test_uses_the_packages_in_the_projects_venv(self) -> None:
        self.write("guardlint.toml", SETTINGS)
        self.write("app.py", CODE)
        run(sys.executable, "-m", "venv", ".venv", folder=self.project)
        programs = "Scripts" if os.name == "nt" else "bin"
        python = self.project / ".venv" / programs / "python"
        installed = run(str(python), "-m", "pip", "install", "requests", folder=self.project)
        self.assertEqual(installed.returncode, 0, installed.stdout)
        code, output = self.check()
        self.assertEqual(code, 1, output)
        self.assertIn("app.py:5:12: local/no-direct-http", output)

    def test_uses_additional_dependencies_without_a_venv(self) -> None:
        self.write("guardlint.toml", SETTINGS)
        self.write("app.py", CODE)
        code, output = self.check("    additional_dependencies: [requests]")
        self.assertEqual(code, 1, output)
        self.assertIn("app.py:5:12: local/no-direct-http", output)

    def test_warns_when_a_package_is_not_found(self) -> None:
        self.write("guardlint.toml", SETTINGS)
        self.write("app.py", CODE)
        code, output = self.check()
        self.assertEqual(code, 0, output)
        self.assertIn("`requests` is not installed", output)


if __name__ == "__main__":
    unittest.main()
