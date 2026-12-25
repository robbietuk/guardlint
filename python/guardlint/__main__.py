"""Runs the guardlint program that was installed with this package."""

import os
import subprocess
import sys
import sysconfig
from pathlib import Path


def find() -> str:
    name = "guardlint" + (sysconfig.get_config_var("EXE") or "")
    user_scheme = sysconfig.get_preferred_scheme("user")
    packages = Path(__file__).parent.parent
    folders = [
        sysconfig.get_path("scripts"),
        sysconfig.get_path("scripts", scheme=user_scheme),
        # `pip install --target` puts programs next to the packages. Without that, the folder can be
        # that of a project, with a program that only starts this again.
        *(str(info.parent / "bin") for info in packages.glob("guardlint-*.dist-info")),
        # `uv run --with` lays one environment over another, and this can be in the lower one.
        *(
            str(folder / place)
            for folder in Path(__file__).parents
            if (folder / "pyvenv.cfg").is_file()
            for place in ("bin", "Scripts")
        ),
    ]
    for folder in folders:
        path = Path(folder) / name
        if path.is_file():
            return str(path)
    raise FileNotFoundError(f"the guardlint program is not in {', '.join(folders)}")


def main() -> None:
    command = [find(), *sys.argv[1:]]
    if sys.platform == "win32":
        sys.exit(subprocess.run(command, check=False).returncode)
    os.execv(command[0], command)


if __name__ == "__main__":
    main()
