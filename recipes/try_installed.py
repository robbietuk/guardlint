"""Uses an installed guardlint as a project would: a built-in rule, a banned library, a rule in Python."""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

SETTINGS = """\
[[ban]]
id = "no-pip-import"
names = ["pip.main"]
message = "Run pip as a program."
bad = ["import pip\\npip.main([])"]

[python-plugins]
paths = ["rules.py"]
"""
RULES = """\
import sys

from guardlint import Use, rule


@rule(uses=["os.getenv"], help="Use the settings.", bad=["import os\\nos.getenv('A')"], good=["x = 1"])
def no_getenv(use: Use):
    \"\"\"Bans reading the environment.\"\"\"
    yield f"found by Python {sys.version_info[0]}.{sys.version_info[1]}"
"""
CODE = "import os\n\nfrom pip import main as run\n\nrun([])\ngetattr(os, 'a')\nos.getenv('A')\n"


def main() -> None:
    folder = Path(tempfile.mkdtemp())
    (folder / "guardlint.toml").write_text(SETTINGS, encoding="utf-8")
    (folder / "rules.py").write_text(RULES, encoding="utf-8")
    (folder / "app.py").write_text(CODE, encoding="utf-8")
    subprocess.run(["guardlint", "test"], cwd=folder, check=True)
    for command in (["guardlint"], [sys.executable, "-m", "guardlint"]):
        result = subprocess.run(
            [*command, "check", "app.py"], cwd=folder, check=False, capture_output=True, encoding="utf-8"
        )
        print(result.stdout, result.stderr)
        assert result.returncode == 1
        version = f"{sys.version_info[0]}.{sys.version_info[1]}"
        for expected in ("no-dynamic-access", "Run pip as a program", f"found by Python {version}"):
            assert expected in result.stdout, expected


if __name__ == "__main__":
    main()
