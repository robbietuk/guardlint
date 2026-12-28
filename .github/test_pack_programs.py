"""Tests pack_programs.py. Run with: python3 -m unittest discover .github"""

from __future__ import annotations

import hashlib
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

from pack_programs import pack

# The names of the wheels of 0.4.0, and what is in the release for each.
WHEELS = {
    "macosx_10_12_x86_64": "guardlint-x86_64-apple-darwin.tar.gz",
    "macosx_11_0_arm64": "guardlint-aarch64-apple-darwin.tar.gz",
    "manylinux2014_aarch64.manylinux_2_17_aarch64": "guardlint-aarch64-unknown-linux-gnu.tar.gz",
    "manylinux2014_x86_64.manylinux_2_17_x86_64": "guardlint-x86_64-unknown-linux-gnu.tar.gz",
    "musllinux_1_2_aarch64": "guardlint-aarch64-unknown-linux-musl.tar.gz",
    "musllinux_1_2_x86_64": "guardlint-x86_64-unknown-linux-musl.tar.gz",
    "win_amd64": "guardlint-x86_64-pc-windows-msvc.zip",
}
LICENSES = {"LICENSE": b"licence", "THIRD-PARTY-LICENSES.txt": b"others"}


class PackPrograms(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.wheels = self.folder / "wheels"
        self.wheels.mkdir()

    def add_wheel(self, system: str, licenses: dict[str, bytes] = LICENSES) -> None:
        program = "guardlint.exe" if system.startswith("win") else "guardlint"
        with zipfile.ZipFile(self.wheels / f"guardlint-0.4.0-py3-none-{system}.whl", "w") as wheel:
            wheel.writestr("guardlint/__init__.py", "")
            wheel.writestr(f"guardlint-0.4.0.data/scripts/{program}", system)
            for name, text in licenses.items():
                wheel.writestr(f"guardlint-0.4.0.dist-info/licenses/{name}", text)

    def test_every_system(self) -> None:
        for system in WHEELS:
            self.add_wheel(system)
        (self.wheels / "guardlint-0.4.0.tar.gz").write_bytes(b"the source package")
        output = self.folder / "programs"
        pack(self.wheels, output)

        names = {path.name for path in output.iterdir()}
        self.assertEqual(names, {*WHEELS.values(), "SHA256SUMS"})
        for system, name in WHEELS.items():
            if name.endswith(".zip"):
                with zipfile.ZipFile(output / name) as archive:
                    files = {path: archive.read(path) for path in archive.namelist()}
                self.assertEqual(files, {"guardlint.exe": system.encode(), **LICENSES})
                continue
            with tarfile.open(output / name) as archive:
                archive.extractall(self.folder / system, filter="data")
            files = {path.name: path.read_bytes() for path in (self.folder / system).iterdir()}
            self.assertEqual(files, {"guardlint": system.encode(), **LICENSES})
            self.assertTrue((self.folder / system / "guardlint").stat().st_mode & 0o100)
        sums = dict(
            reversed(line.split("  "))
            for line in (output / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
        )
        expected = {
            name: hashlib.sha256((output / name).read_bytes()).hexdigest()
            for name in WHEELS.values()
        }
        self.assertEqual(sums, expected)

    def test_packing_again_changes_nothing(self) -> None:
        self.add_wheel("win_amd64")
        self.add_wheel("macosx_11_0_arm64")
        for folder in ("first", "second"):
            pack(self.wheels, self.folder / folder)
        first, second = (
            {path.name: path.read_bytes() for path in (self.folder / folder).iterdir()}
            for folder in ("first", "second")
        )
        self.assertEqual(first, second)

    def test_what_it_refuses(self) -> None:
        def refuses(message: str) -> None:
            with self.assertRaisesRegex(SystemExit, message):
                pack(self.wheels, self.folder / "programs")
            self.assertFalse((self.folder / "programs").exists())
            for wheel in self.wheels.iterdir():
                wheel.unlink()

        refuses("has no wheels")
        self.add_wheel("win_arm64")
        refuses("a system that SYSTEMS")
        self.add_wheel("win_amd64", {"LICENSE": b"licence"})
        refuses("has no THIRD-PARTY-LICENSES.txt")
        self.add_wheel("musllinux_1_2_x86_64")
        self.add_wheel("musllinux_1_3_x86_64")
        refuses("two wheels for x86_64-unknown-linux-musl")


if __name__ == "__main__":
    unittest.main()
