# Rules from habits in recent code

Notes from December 27, 2026. Which habits are common in code from the time of coding agents, and rare before it?

## How it was done

A rough script counted about 30 habits in two groups of packages, taken from their source packages on PyPI:

- **2026,** newest versions, nearly all from 2026 and most of them tools for or about AI: agentlint, anti-slop-py, basic-memory, claude-monitor, crewai-tools, fastmcp, ferrolint, hermes-agent,
  mcp-agent, serena-agent, specify-cli, superclaude and thailint. About 6,700 Python files, 2,800 of them for tests.
- **2021:** aiohttp 3.7.4, attrs 21.2.0, black 21.9b0, click 8.0.1, flask 2.0.1, httpx 0.18.2, poetry-core 1.0.4, pydantic 1.8.2,
  pytest 6.2.5, requests 2.26.0, rich 10.9.0, scrapy 2.5.1, tox 3.24.4, virtualenv 20.8.0 and werkzeug 2.0.1. About 1,650 files, 800 for tests.

Nobody knows which files an agent wrote. The groups also differ in what they do and who works on them. So the numbers were only used to choose
what to look at, and the findings were then read. With about four times as many files, a habit has to be much more than four times as frequent to say anything.

A study of 33,596 pull requests by agents, [All Smoke, No Alarm](https://arxiv.org/html/2606.18168v1), points the same way:
80.2% of the 86,156 changes to test files had weak checks or none.

## What became a rule

[Evaluation](../../evaluation.md#rules-from-habits-in-recent-code) has the counts, and [decision 60](../../decisions.md) the reasons.
Ruff 0.17.8 (`--select ALL --preview`) and Pyrefly 1.5.3 report none of the habits themselves in the rules' own examples. Near misses are `BLE001`, `S110`, `SIM105` and `E722`, which are about
catching everything or ignoring it, and `ARG001`, which `del` quiets.

## Tried and left out

The counts are from the rough script: 2026, then 2021.

| Habit | Counts | Why not |
| --- | --- | --- |
| `subprocess.run(..., check=False)` with the result dropped | 37, 1 | In three packages only, and mostly cleaning up, where a failure is fine |
| `zip(..., strict=False)` | 14, 0 | Too few to judge. Some are right, such as `zip(x, x[1:], strict=False)`, which pairs up neighbours |
| `print("✅ ...")` | 141, 0 | A matter of taste. A `[[text]]` rule can ban it |
| `time.sleep` in tests | 244, 107 | As common before |
| `time.sleep` and `asyncio.sleep` elsewhere | 470, 18 | Mostly loops that ask again after a while. A `[[ban]]` can do it |
| Changing `sys.path` | 93, 17 | About as common before. A `[[ban]]` can do it |
| Comparing the name of a type, as in `type(x).__name__ == "A"` | 31, 13 | About a third are types made at run time, and another quarter only check a message |
| Tests without any assertion | 395, 820 | More common before, and right when nothing should raise |
| Tests that read the source code | 50, 12 | Nearly all of them test programs that write files |
| `is None` for an argument that can't be `None` | 53, 25 | About as common before |
| Functions that only call another function | 137, 24 | About as common before, and often a public name on purpose |
| A flag that switches between two functions | 20, 4 | About as common before |
| `read_text()` without an encoding | 4,344, 181 | Has its own issue, [#79](https://github.com/robbietuk/guardlint/issues/79). Python 3.15 reads UTF-8 by default |
