"""Packs the program in each wheel as an archive, for people and tools without pip.

Usage: pack_programs.py FOLDER_WITH_WHEELS NEW_FOLDER

An archive holds the program and its licences. Its name has the system in it, spelled as Rust does,
because tools such as mise and ubi pick the right download by that. The same wheels always give the
same archives, so running a release job again does not change a checksum.
"""

from __future__ import annotations

import gzip
import hashlib
import io
import re
import sys
import tarfile
import zipfile
from pathlib import Path

# The end of a wheel's name, and the system it is for.
SYSTEMS = {
    r"manylinux_\d+_\d+_(x86_64|aarch64)": "unknown-linux-gnu",
    r"musllinux_\d+_\d+_(x86_64|aarch64)": "unknown-linux-musl",
    r"macosx_\d+_\d+_(x86_64|arm64)": "apple-darwin",
    r"win_(amd64)": "pc-windows-msvc",
}
PROCESSORS = {"amd64": "x86_64", "arm64": "aarch64"}
LICENSES = ["LICENSE", "THIRD-PARTY-LICENSES.txt"]
CHECKSUMS = "SHA256SUMS"
# The oldest date that a zip file can have.
DATE = 315_532_800


def target(wheel: str) -> str:
    for pattern, system in SYSTEMS.items():
        if match := re.search(rf"[-.]{pattern}\.whl$", wheel):
            return f"{PROCESSORS.get(match[1], match[1])}-{system}"
    raise SystemExit(f"{wheel} is for a system that SYSTEMS in {__file__} does not list")


def contents(wheel: Path, program: str) -> dict[str, bytes]:
    """What goes in the archive. The wheel has the program and the licences in folders."""
    wanted = {
        f".data/scripts/{program}": program,
        **{f".dist-info/licenses/{name}": name for name in LICENSES},
    }
    with zipfile.ZipFile(wheel) as package:
        found = {
            name: package.read(path)
            for path in package.namelist()
            for end, name in wanted.items()
            if path.endswith(end)
        }
    if missing := sorted(set(wanted.values()) - set(found)):
        raise SystemExit(f"{wheel.name} has no {', '.join(missing)}")
    return found


def zipped(files: dict[str, bytes]) -> bytes:
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w") as archive:
        for name, data in files.items():
            archive.writestr(zipfile.ZipInfo(name), data, zipfile.ZIP_DEFLATED)
    return output.getvalue()


def tarred(files: dict[str, bytes], program: str) -> bytes:
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w") as archive:
        for name, data in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mtime = DATE
            entry.mode = 0o755 if name == program else 0o644
            archive.addfile(entry, io.BytesIO(data))
    return gzip.compress(output.getvalue(), mtime=DATE)


def pack(wheels: Path, output: Path) -> None:
    archives: dict[str, bytes] = {}
    for wheel in sorted(wheels.glob("*.whl")):
        system = target(wheel.name)
        windows = "windows" in system
        program = "guardlint.exe" if windows else "guardlint"
        files = contents(wheel, program)
        archive = f"guardlint-{system}.{'zip' if windows else 'tar.gz'}"
        if archive in archives:
            raise SystemExit(f"{wheels} has two wheels for {system}")
        archives[archive] = zipped(files) if windows else tarred(files, program)
    if not archives:
        raise SystemExit(f"{wheels} has no wheels")
    # A folder that exists could hold something else, and all that is in it gets published.
    output.mkdir()
    for name, data in archives.items():
        (output / name).write_bytes(data)
    sums = [f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in archives.items()]
    (output / CHECKSUMS).write_bytes("".join(sums).encode())


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    pack(Path(sys.argv[1]), Path(sys.argv[2]))
