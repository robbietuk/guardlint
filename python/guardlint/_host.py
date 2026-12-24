"""The process that runs Python rules for the guardlint program.

Requests and answers are one JSON object per line. The program starts this with
``python -I``, sends ``load`` once and then ``run`` for each rule.
"""

from __future__ import annotations

import importlib.util
import json
import os
import sys
import traceback
from collections.abc import Iterable, Iterator, Sequence
from pathlib import Path
from typing import TypedDict

from guardlint import Argument, File, Rule, Use, Where, registered


class Span(TypedDict):
    line: int
    column: int
    end_line: int
    end_column: int


class ArgumentItem(TypedDict):
    text: str
    type: str | None
    keyword: str | None


class UseItem(TypedDict):
    path: str
    line: int
    column: int
    name: str
    text: str
    certain: bool
    is_call: bool
    arguments: list[ArgumentItem]


class FileItem(TypedDict):
    path: str
    source: str


class Request(TypedDict, total=False):
    load: list[str]
    run: str
    uses: list[UseItem]
    files: list[FileItem]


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


def run(rule: Rule, request: Request) -> Iterator[Found]:
    if rule.check_use is not None:
        for index, item in enumerate(request.get("uses", [])):
            for message in messages(rule.check_use(read_use(item))):
                yield Found(item=index, span=None, message=message)
    if rule.check_file is not None:
        for index, item in enumerate(request.get("files", [])):
            file = File(path=item["path"], source=item["source"])
            for where, message in rule.check_file(file) or ():
                yield Found(item=index, span=span_of(file, where), message=message)


def read_use(item: UseItem) -> Use:
    return Use(
        path=item["path"],
        line=item["line"],
        column=item["column"],
        name=item["name"],
        text=item["text"],
        certain=item["certain"],
        is_call=item["is_call"],
        arguments=[
            Argument(text=argument["text"], type=argument["type"], keyword=argument["keyword"])
            for argument in item["arguments"]
        ],
    )


def messages(result: Iterable[str] | str | None) -> Iterable[str]:
    if result is None:
        return ()
    return (result,) if isinstance(result, str) else result


def span_of(file: File, where: Where) -> Span:
    lines = file.source.splitlines()
    if isinstance(where, int):
        if not 1 <= where <= max(1, len(lines)):
            raise ValueError(f"{file.path} has no line {where}")
        return Span(line=where, column=1, end_line=where, end_column=1)
    end_line = where.end_lineno or where.lineno
    end_offset = where.end_col_offset if where.end_col_offset is not None else where.col_offset
    return Span(
        line=where.lineno,
        column=column(lines, where.lineno, where.col_offset),
        end_line=end_line,
        end_column=column(lines, end_line, end_offset),
    )


def column(lines: Sequence[str], line: int, offset: int) -> int:
    """Python counts bytes from 0. Editors count characters from 1."""
    return len(lines[line - 1].encode()[:offset].decode(errors="ignore")) + 1


def answer(request: Request) -> dict[str, object]:
    if "load" in request:
        return load(request["load"])
    rule = next(rule for rule in registered if rule.name == request["run"])
    return {"found": list(run(rule, request))}


def main() -> None:
    try:
        serve()
    # guardlint: ignore[exceptions/no-swallowed-errors] it was stopped, so nobody waits
    except (KeyboardInterrupt, BrokenPipeError):
        pass
    except BaseException:
        traceback.print_exc()
    finally:
        try:
            sys.stderr.flush()
        finally:
            # A thread that a plugin started would otherwise keep guardlint waiting.
            os._exit(0)


def serve() -> None:
    # A plugin may print, so keep the real output for answers and send prints to stderr.
    out = os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8", newline="\n")
    os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
    # The same goes for input: a plugin that asks for some must not wait for a request.
    requests = os.fdopen(os.dup(sys.stdin.fileno()), encoding="utf-8")
    nothing = os.open(os.devnull, os.O_RDONLY)
    os.dup2(nothing, sys.stdin.fileno())
    for line in requests:
        try:
            request: Request = json.loads(line)
            result = answer(request)
        except BaseException:  # so that `KeyboardInterrupt` is an answer too
            result = {"error": traceback.format_exc()}
        out.write(json.dumps(result) + "\n")
        out.flush()
    sys.stdout.flush()
