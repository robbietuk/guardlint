"""The process that runs Python rules for the guardlint program.

Requests and answers are one JSON object per line. The program starts this with
``python -I``, sends ``load`` once and then ``run`` for each rule.
"""

from __future__ import annotations

import ast
import importlib.util
import json
import os
import sys
import traceback
from collections.abc import Iterable, Iterator
from pathlib import Path
from typing import TypedDict

from guardlint import Argument, File, Rule, Use, registered


class Span(TypedDict):
    line: int
    column: int
    end_line: int
    end_column: int


class Found(TypedDict):
    item: int
    span: Span | None
    message: str


def load(paths: Iterable[str]) -> dict[str, object]:
    for index, path in enumerate(paths):
        # Lets a plugin import a module that sits next to it.
        folder = str(Path(path).parent)
        if folder not in sys.path:
            sys.path.append(folder)
        spec = importlib.util.spec_from_file_location(f"guardlint_plugin_{index}", path)
        if spec is None or spec.loader is None:
            raise ImportError(f"{path} is not a Python file")
        module = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = module
        spec.loader.exec_module(module)
    return {
        "rules": [
            {
                "name": rule.name,
                "summary": rule.summary,
                "help": rule.help,
                "uses": list(rule.uses),
                "unknown": rule.unknown,
                "bad": list(rule.bad),
                "good": list(rule.good),
            }
            for rule in registered
        ]
    }


def run(rule: Rule, items: Iterable[dict[str, object]]) -> Iterator[Found]:
    for index, item in enumerate(items):
        if rule.check_use is not None:
            for message in messages(rule.check_use(read_use(item))):
                yield Found(item=index, span=None, message=message)
        if rule.check_file is not None:
            file = File(path=str(item["path"]), source=str(item["source"]))
            for where, message in rule.check_file(file) or ():
                yield Found(item=index, span=span_of(file, where), message=message)


def read_use(item: dict[str, object]) -> Use:
    arguments = item.pop("arguments")
    return Use(arguments=[Argument(**argument) for argument in arguments], **item)


def messages(result: Iterable[str] | str | None) -> Iterable[str]:
    if result is None:
        return ()
    return (result,) if isinstance(result, str) else result


def span_of(file: File, where: int | ast.AST) -> Span:
    if isinstance(where, int):
        return Span(line=where, column=1, end_line=where, end_column=1)
    lines = file.source.splitlines()
    end_line = where.end_lineno or where.lineno
    end_offset = where.end_col_offset if where.end_col_offset is not None else where.col_offset
    return Span(
        line=where.lineno,
        column=column(lines, where.lineno, where.col_offset),
        end_line=end_line,
        end_column=column(lines, end_line, end_offset),
    )


def column(lines: list[str], line: int, offset: int) -> int:
    """Python counts bytes from 0. Editors count characters from 1."""
    return len(lines[line - 1].encode()[:offset].decode(errors="ignore")) + 1


def answer(request: dict[str, object]) -> dict[str, object]:
    if "load" in request:
        return load(request["load"])
    name = request["run"]
    rule = next(rule for rule in registered if rule.name == name)
    return {"found": list(run(rule, request["items"]))}


def main() -> None:
    # A plugin may print, so keep the real output for answers and send prints to stderr.
    out = os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8", newline="\n")
    os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
    requests = os.fdopen(os.dup(sys.stdin.fileno()), encoding="utf-8")
    for line in requests:
        try:
            result = answer(json.loads(line))
        except (Exception, SystemExit):
            result = {"error": traceback.format_exc()}
        out.write(json.dumps(result) + "\n")
        out.flush()
