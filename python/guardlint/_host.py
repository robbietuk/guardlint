"""The process that runs Python rules for the guardlint program.

Requests and answers are one JSON object per line. The program starts this with
``python -I`` and sends ``load`` for each file with rules. Then it sends ``run`` for each rule
about names. For rules about files it sends some of the files with ``open``, then ``run`` for each
rule, and goes on with the next files. So all rules share one syntax tree, and only a part of a
large project is in memory at a time.
"""

from __future__ import annotations

import contextlib
import faulthandler
import gc
import importlib
import importlib.abc
import importlib.machinery
import importlib.util
import io
import json
import os
import queue
import signal
import sys
import threading
import traceback
import types
from collections.abc import Generator, Iterable, Iterator, Sequence
from pathlib import Path
from typing import TextIO, TypedDict

from guardlint import Argument, File, Rule, UnreadableError, Use, Where, registered


class Span(TypedDict):
    line: int
    column: int
    end_line: int
    end_column: int


class ArgumentItem(TypedDict):
    text: str
    type: str | None
    keyword: str | None
    classes: list[str]


class UseItem(TypedDict):
    path: str
    line: int
    column: int
    end_line: int
    end_column: int
    name: str
    text: str
    certain: bool
    is_call: bool
    arguments: list[ArgumentItem]


class FileItem(TypedDict):
    path: str
    source: str


class FileRequest(TypedDict):
    file: int
    uses: list[UseItem]


class Request(TypedDict, total=False):
    limit: int
    load: str
    top: str
    open: list[FileItem]
    run: str
    uses: list[UseItem]
    files: list[FileRequest]


class Found(TypedDict):
    item: int
    span: Span | None
    certain: bool
    message: str
    not_checked: bool


packages: dict[str, str] = {}
"""The name of the package that stands for each folder with rules."""

replaced: list[types.ModuleType] = []
"""Modules that made room for others with the same name. What they registered is still there."""

found_before: set[str] = set()
"""The files that an import has led to."""

opened: list[File] = []
"""The files that rules are checking now."""


def load(path: str, top: str) -> dict[str, object]:
    file = Path(path)
    before = len(registered)
    # Another file with rules may have imported this one already.
    module = imported_from(file) or import_from(file, Path(top))
    checks = [check for rule in registered for check in (rule.check_use, rule.check_file) if check]
    # guardlint: ignore[attributes/no-dict-access] looks at everything, whatever its name
    values = list(vars(module).values())
    homes = {check.__module__ for check in checks}
    modules = [module, *(value for value in values if isinstance(value, types.ModuleType))]
    return {
        "has_rules": len(registered) > before
        or any(value.__name__ in homes for value in modules)
        or any(value is check for value in values for check in checks),
        "rules": [
            {
                "name": rule.name,
                "summary": rule.summary,
                "help": rule.help,
                "whole_files": rule.check_file is not None,
                "uses": list(rule.uses),
                "classes": list(rule.classes),
                "unknown": rule.unknown,
                "bad": list(rule.bad),
                "good": list(rule.good),
            }
            for rule in registered[before:]
        ],
    }


def imported_from(file: Path) -> types.ModuleType | None:
    for module in [*sys.modules.values(), *replaced]:
        # A package may put something else there.
        spec = module.__spec__ if isinstance(module, types.ModuleType) else None
        if spec is not None and spec.origin is not None and Path(spec.origin) == file:
            return module
    return None


class OncePerFile:
    """Finds what Python finds, but gives a file of the rules that is loaded already as it is.

    `import b`, `from . import b` and guardlint itself have different names for the same file. If
    each loaded it, its rules would be there more than once.
    """

    def find_spec(
        self,
        fullname: str,
        path: Sequence[str] | None,
        target: types.ModuleType | None = None,
    ) -> importlib.machinery.ModuleSpec | None:
        spec = importlib.machinery.PathFinder.find_spec(fullname, path, target)
        # With a target, the module is being loaded again on purpose.
        if spec is None or spec.origin is None or target is not None:
            return spec
        if spec.origin not in found_before:
            found_before.add(spec.origin)
            return spec
        file = Path(spec.origin)
        if any(Path(folder) in file.parents for folder in packages):
            module = imported_from(file)
            if module is not None:
                spec.loader = Loaded(module)
        return spec


class Loaded(importlib.abc.Loader):
    """Gives a module that is there already."""

    def __init__(self, module: types.ModuleType) -> None:
        self.module = module
        self.spec = module.__spec__

    # pyrefly: ignore[missing-override-decorator] Python has it only since 3.12
    def create_module(self, spec: importlib.machinery.ModuleSpec) -> types.ModuleType:
        return self.module

    # pyrefly: ignore[missing-override-decorator] Python has it only since 3.12
    def exec_module(self, module: types.ModuleType) -> None:
        # Python has just put the new one there.
        module.__spec__ = self.spec


def import_from(file: Path, top: Path) -> types.ModuleType:
    """Imports a file as a part of ``top``, the folder that the settings name."""
    package = package_of(str(top))
    folders = file.parent.relative_to(top).parts
    if folders:
        # In the search for `import helpers`, its own folder comes first and then `top`.
        own = package_of(str(file.parent))
        sys.path.remove(str(top))
        sys.path.insert(sys.path.index(str(file.parent)) + 1, str(top))
        if any("." in folder for folder in folders):
            package = own
        else:
            for folder in folders:
                package = f"{package}.{folder}"
                spec = importlib.import_module(package).__spec__
                if spec is None or spec.submodule_search_locations is None:
                    # A file beside the folder has its name, and Python takes that one.
                    package = own
                    break
            # Importing a package runs its `__init__.py`, which may import this file.
            if (module := imported_from(file)) is not None:
                return module
    name = f"{package}.{file.stem}"
    spec = importlib.util.spec_from_file_location(name, file)
    if spec is None or spec.loader is None:
        raise ImportError(f"{file} is not a Python file")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    found_before.add(str(file))
    spec.loader.exec_module(module)
    return module


def package_of(folder: str) -> str:
    """Makes a folder importable, as `from . import helpers` and as `import helpers`."""
    if folder not in packages:
        name = f"guardlint_rules_{len(packages)}"
        package = types.ModuleType(name)
        package.__path__ = [folder]
        sys.modules[name] = package
        packages[folder] = name
    # `import helpers` finds the one in this folder before that of another folder with rules, and
    # after everything the project has.
    sys.path[:] = [path for path in sys.path if path not in packages]
    sys.path += [folder, *(other for other in packages if other != folder)]
    for name in {file.stem for file in Path(folder).iterdir()}:
        if name in sys.modules and is_from_other_rules(sys.modules[name], folder):
            # The rules that use the other one have it already.
            for loaded in list(sys.modules):
                if loaded == name or loaded.startswith(f"{name}."):
                    replaced.append(sys.modules.pop(loaded))
    return packages[folder]


def is_from_other_rules(module: types.ModuleType, folder: str) -> bool:
    spec = module.__spec__
    if spec is None:
        return False
    # A package has places for its modules, and one without an `__init__.py` has only those.
    places = list(spec.submodule_search_locations or ()) or [spec.origin or ""]
    homes = {str(Path(place).parent) for place in places}
    return folder not in homes and not homes.isdisjoint(packages)


def run(rule: Rule, request: Request) -> Iterator[Found]:
    if rule.check_use is not None:
        for index, item in enumerate(request.get("uses", [])):
            with naming(f"{item['path']}:{item['line']}"):
                for message in messages(rule.check_use(read_use(item))):
                    yield found(index, None, message, certain=item["certain"])
    if rule.check_file is not None:
        for asked in request.get("files", []):
            index = asked["file"]
            whole = opened[index]
            uses = tuple(read_use(item) for item in asked["uses"])
            file = File(path=whole.path, source=whole.source, uses=uses)
            # guardlint: ignore[attributes/no-dynamic-access] frozen, but only for rules
            object.__setattr__(file, "_whole", whole)
            with naming(file.path):
                try:
                    for where, message in rule.check_file(file) or ():
                        certain = where.certain if isinstance(where, Use) else True
                        span = span_of(file, where)
                        yield found(index, span, message, certain=certain)
                except UnreadableError as error:
                    if error.file is not whole:
                        raise  # The rule read something else.
                if file._unread is not None:
                    yield unread(index, file, file._unread.reason)


def found(item: int, span: Span | None, message: str, *, certain: bool) -> Found:
    if not isinstance(message, str):
        raise TypeError(f"a rule has to give text as its message, not {message!r}")
    # Half of a letter that is written in two parts can't be sent.
    message = message.encode(errors="backslashreplace").decode()
    return Found(item=item, span=span, certain=certain, message=message, not_checked=False)


def unread(item: int, file: File, reason: Exception) -> Found:
    is_syntax = isinstance(reason, SyntaxError)
    line = (reason.lineno or 1) if is_syntax else 1
    text = reason.msg if is_syntax else str(reason) or type(reason).__name__
    version = f"{sys.version_info.major}.{sys.version_info.minor}"
    return Found(
        item=item,
        span=span_of(file, min(max(1, line), max(1, len(file.lines)))),
        certain=True,
        message=f"Python {version} can't read it: {text}",
        not_checked=True,
    )


class RuleError(Exception):
    """An error in a rule, with what it was checking."""


@contextlib.contextmanager
def naming(place: str) -> Generator[None]:
    try:
        yield
    except BaseException:
        raise RuleError(f"while checking {place}:\n{traceback.format_exc()}") from None


def read_use(item: UseItem) -> Use:
    return Use(
        path=item["path"],
        line=item["line"],
        column=item["column"],
        name=item["name"],
        text=item["text"],
        certain=item["certain"],
        is_call=item["is_call"],
        arguments=tuple(
            Argument(
                text=argument["text"],
                type=argument["type"],
                keyword=argument["keyword"],
                classes=tuple(argument["classes"]),
            )
            for argument in item["arguments"]
        ),
        end_line=item["end_line"],
        end_column=item["end_column"],
    )


def messages(result: Iterable[str] | str | None) -> Iterable[str]:
    if result is None:
        return ()
    return (result,) if isinstance(result, str) else result


def span_of(file: File, where: Where) -> Span:
    if isinstance(where, Use):
        return Span(
            line=where.line,
            column=where.column,
            end_line=where.end_line,
            end_column=where.end_column,
        )
    lines = file.lines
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
        return load(request["load"], request["top"])
    if "open" in request:
        # `File.tree` hides the trees from the garbage collector. A rule may have linked nodes to
        # their parents, and only the collector can free those.
        opened.clear()
        gc.unfreeze()
        gc.collect()
        # `ast` refuses the mark that some editors put at the start of a file.
        opened[:] = [
            File(path=item["path"], source=item["source"].removeprefix("\ufeff"))
            for item in request["open"]
        ]
        return {}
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
    if sys.platform == "win32":
        # The outputs of guardlint itself. A program that a rule left running must not hold them.
        for handle in sys.argv[2:]:
            # guardlint: ignore[exceptions/no-swallowed-errors] this process did not get that one
            with contextlib.suppress(OSError):
                os.set_handle_inheritable(int(handle), False)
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
    # Right before Python's own search in `sys.path`, so what comes earlier still does.
    sys.meta_path.insert(sys.meta_path.index(importlib.machinery.PathFinder), OncePerFile())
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
        except RuleError as error:
            result = json.dumps({"error": str(error)})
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
