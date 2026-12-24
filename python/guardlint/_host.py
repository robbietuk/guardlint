"""The process that runs Python rules for the guardlint program.

Requests and answers are one JSON object per line. The program starts this with
``python -I``, sends ``load`` for each file and then ``run`` for each rule.
"""

from __future__ import annotations

import contextlib
import faulthandler
import importlib.util
import io
import itertools
import json
import os
import queue
import signal
import sys
import threading
import traceback
from collections.abc import Iterable, Iterator, Sequence
from pathlib import Path
from typing import TextIO, TypedDict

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
    limit: int
    load: str
    run: str
    uses: list[UseItem]
    files: list[FileItem]


class Found(TypedDict):
    item: int
    span: Span | None
    message: str


numbers = itertools.count()


def load(path: str) -> dict[str, object]:
    # Lets a plugin import a module that sits next to it.
    folder = str(Path(path).parent)
    if folder not in sys.path:
        sys.path.append(folder)
    spec = importlib.util.spec_from_file_location(f"guardlint_plugin_{next(numbers)}", path)
    if spec is None or spec.loader is None:
        raise ImportError(f"{path} is not a Python file")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    before = len(registered)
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
            for rule in registered[before:]
        ]
    }


def run(rule: Rule, request: Request) -> Iterator[Found]:
    if rule.check_use is not None:
        for index, item in enumerate(request.get("uses", [])):
            for message in messages(rule.check_use(read_use(item))):
                yield Found(item=index, span=None, message=message)
    if rule.check_file is not None:
        for index, item in enumerate(request.get("files", [])):
            # `ast` refuses the mark that some editors put at the start of a file.
            file = File(path=item["path"], source=item["source"].removeprefix("\ufeff"))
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
    # `str.splitlines` also splits at form feeds and a few others, which `ast` does not.
    lines = list(io.StringIO(file.source, newline=None))
    if isinstance(where, int):
        if not 1 <= where <= max(1, len(lines)):
            raise ValueError(f"{file.path} has no line {where}")
        return Span(line=where, column=1, end_line=where, end_column=1)
    end_line = where.end_lineno or where.lineno
    for line in (where.lineno, end_line):
        if not where.lineno <= line <= len(lines) or line < 1:
            raise ValueError(f"{file.path} has no line {line}")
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


def read(requests: TextIO, waiting: queue.SimpleQueue[str]) -> None:
    """Hands on requests, and ends the process as soon as guardlint is done or gone.

    A thread sees that even while a rule is stuck. It also ends any thread of a plugin.
    """
    try:
        for line in requests:
            waiting.put(line)
    finally:
        os._exit(0)


def main() -> None:
    # Ctrl-C reaches this process too. Python would only raise an error, which a rule can catch.
    if signal.getsignal(signal.SIGINT) is signal.default_int_handler:
        signal.signal(signal.SIGINT, signal.SIG_DFL)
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
    # Shows what a rule printed even if the rule is stopped.
    prints = sys.stdout
    if isinstance(prints, io.TextIOWrapper):
        prints.reconfigure(line_buffering=True)
    # The same goes for input: a plugin that asks for some must not wait for a request.
    requests = os.fdopen(os.dup(sys.stdin.fileno()), encoding="utf-8")
    nothing = os.open(os.devnull, os.O_RDWR)
    os.dup2(nothing, sys.stdin.fileno())
    waiting: queue.SimpleQueue[str] = queue.SimpleQueue()
    threading.Thread(target=read, args=(requests, waiting), daemon=True).start()
    while True:
        line = waiting.get()
        try:
            request: Request = json.loads(line)
            # guardlint stops this process at the limit. If guardlint is gone by then, this does,
            # even when a rule is stuck in C code, such as `re`, that lets no other thread run.
            faulthandler.dump_traceback_later(request["limit"] + 2, file=nothing, exit=True)
            result = json.dumps(answer(request))
        except BaseException:
            result = json.dumps({"error": traceback.format_exc()})
        faulthandler.cancel_dump_traceback_later()
        # The process ends without doing this.
        for stream in (prints, sys.stdout, sys.stderr):
            # guardlint: ignore[exceptions/no-swallowed-errors] a plugin may close or replace them
            with contextlib.suppress(AttributeError, ValueError):
                stream.flush()
        out.write(result + "\n")
        out.flush()
