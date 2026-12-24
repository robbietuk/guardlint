"""Times guardlint and Pylint on the same files with the same four checks.

    python benchmark/run.py path/to/guardlint path/to/python/code

Needs ``pylint`` on PATH. Prints the best of several runs, starting from nothing each time.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path

# guardlint's rule, and the Pylint check that does the same job.
SAME = {
    "attributes/no-dynamic-access": "no-dynamic-access",
    "attributes/no-defined-outside-init": "attribute-defined-outside-init",
    "structure/max-file-lines": "too-many-lines",
    "structure/max-instance-attributes": "too-many-instance-attributes",
}


def best(command: list[str], runs: int, **options: object) -> tuple[float, str]:
    times: list[float] = []
    output = ""
    for _ in range(runs):
        start = time.perf_counter()
        # Both exit with a failure code when they find something.
        result = subprocess.run(command, capture_output=True, text=True, check=False, **options)
        times.append(time.perf_counter() - start)
        output = result.stdout
        if not output:
            sys.exit(f"{command[0]} printed nothing:\n{result.stderr}")
    return min(times), output


def main() -> None:
    program, target = (str(Path(argument).resolve()) for argument in sys.argv[1:3])
    files = sorted(Path(target).rglob("*.py"))
    lines = sum(len(file.read_bytes().splitlines()) for file in files)
    cores = os.cpu_count() or 1
    print(f"{len(files)} files, {lines:,} lines, {cores} cores\n")

    with tempfile.TemporaryDirectory() as folder:
        config = Path(folder, "guardlint.toml")
        config.write_text("")
        ours = [program, "check", "--config", str(config), "--format", "json"]
        ours_time, ours_out = best([*ours, "--select", ",".join(SAME), target], runs=5)
        everything, _ = best([*ours, target], runs=5)

    theirs = ["pylint", f"-j{cores}", "--output-format=json", "--rcfile=/dev/null", "--recursive=y"]
    theirs += [
        "--load-plugins=pylint_getattr",
        "--disable=all",
        f"--enable={','.join(SAME.values())}",
    ]
    environment = {**os.environ, "PYTHONPATH": str(Path(__file__).resolve().parent)}
    theirs_time, theirs_out = best([*theirs, target], runs=2, env=environment)

    ours_count = Counter(finding["rule"] for finding in json.loads(ours_out))
    theirs_count = Counter(finding["symbol"] for finding in json.loads(theirs_out))
    print("| Run | Seconds |\n| --- | --- |")
    print(f"| guardlint, the four checks | {ours_time:.2f} |")
    print(f"| guardlint, every built-in rule | {everything:.2f} |")
    print(f"| Pylint, the four checks | {theirs_time:.2f} |")
    print(f"\nguardlint is {theirs_time / ours_time:.0f} times faster on the same checks.\n")
    print("| Check | guardlint | Pylint |\n| --- | --- | --- |")
    for rule, check in SAME.items():
        print(f"| `{rule}` | {ours_count[rule]} | {theirs_count[check]} |")


if __name__ == "__main__":
    main()
