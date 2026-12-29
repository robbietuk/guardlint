# Guesses that look like facts

```toml
select = ["guesses/no-cause-from-error-text", "guesses/no-unproven-import", "guesses/no-number-for-unknown"]
```

## Database errors that are told apart by their words

Database drivers raise one class for many causes, so code looks at the text. Each test is a finding.

```python
import re

CODE = re.compile(r"E(\d+)")

def is_gone(error: Exception) -> bool:
    text = str(error).lower()
    return (
        "not connected" in text  #! guesses/no-cause-from-error-text "by the words of an error"
        or text.startswith("closed")  #! guesses/no-cause-from-error-text
        or CODE.search(str(error.args)) is not None  #! guesses/no-cause-from-error-text
    )

def is_gone_by_code(error: Exception) -> bool:
    return isinstance(error, ConnectionError) or error.code in (7, 9)
```

## Any of several phrases

A longer list of phrases is still a guess, also when it is a constant.

```python
PHRASES = ("too long", "too many tokens")

def is_too_long(error: ValueError) -> bool:
    return any(phrase in str(error) for phrase in PHRASES)  #! guesses/no-cause-from-error-text

def read(name):
    try:
        return load(name)
    except OSError as error:
        if all(word in repr(error) for word in ["disk", "full"]):  #! guesses/no-cause-from-error-text
            free_space()
        raise
```

## Trying again only for some messages

The words decide whether to go on, so a new wording in the next version ends the loop.

```python
def store(table, row):
    for attempt in range(3):
        try:
            return table.add(row)
        except RuntimeError as error:
            if "locked" not in str(error) or attempt == 2:  #! guesses/no-cause-from-error-text
                raise
```

## The first argument of an error

Code checks that there is a text before it looks for words in it.

```python
def check(shape):
    try:
        shape.draw()
    except RuntimeError as error:
        if error.args and "deleted" in error.args[0]:  #! guesses/no-cause-from-error-text
            return
        if (error.args[0] if error.args else "") == "hidden":  #! guesses/no-cause-from-error-text
            return
        if error.args and error.args[0] == 5:
            return
        raise
```

## Facts that an error carries

Codes, names and types are what the rule asks for. The name of a missing package is one of them.

```python
def explain(call):
    try:
        call()
    except ImportError as error:
        if error.name and error.name.startswith("numpy."):
            return "numpy"
    except LookupError as error:
        if error.response["Error"]["Code"] == "404":
            return "missing"
    except Exception as error:
        if type(error).__module__.startswith("driver"):
            return "driver"
        if getattr(error, "code", None) == "busy":
            return "busy"
    return "?"
```

## Text of an error that is only shown

Shortening, splitting and showing decide nothing.

```python
def show(call):
    try:
        call()
    except ValueError as error:
        text = str(error)
        if len(text) > 80:
            text = text[:80] + "..."
        if text.strip() == "":
            text = type(error).__name__
        for line in text.splitlines():
            print("|", line.replace("\t", " "))
        name = text.split("'")[-1]
        print(name)
```

## A program that says no on stderr

Wrappers around `git` and the like read the message of a program.

```python
import subprocess

def push(folder):
    result = subprocess.run(["git", "push"], cwd=folder, capture_output=True, text=True)
    if result.returncode != 0 and result.stderr:
        if "no upstream" in result.stderr:  #! guesses/no-cause-from-error-text
            return "set an upstream"
        print(result.stderr.strip())
    return result.stdout.startswith("Everything")

def pull():
    try:
        subprocess.run(["git", "pull"], check=True, capture_output=True)
    except subprocess.CalledProcessError as error:
        if error.returncode == 128:
            return "no repository"
        if b"conflict" in error.stderr:  #! guesses/no-cause-from-error-text
            return "conflict"
        raise
```

## Reading stderr while a program runs

```python
async def watch(process):
    first = await process.stderr.readline()
    if b"ready" not in first:  #! guesses/no-cause-from-error-text
        return
    while line := (await process.stderr.readline()).decode():
        if line.startswith("frame"):  #! guesses/no-cause-from-error-text
            print(line)

def watch_thread(process):
    for line in process.stderr:
        if line.endswith("done"):  #! guesses/no-cause-from-error-text
            break

def watch_output(process):
    for line in process.stdout:
        if line.endswith("done"):
            break
```

## Tests that look at what an error says

An assertion is a test. An `if` in a test decides something, so it is reported.

```python
def test_refuses_text(self):
    try:
        parse("x")
    except ValueError as error:
        assert "number" in str(error), str(error)
        assert not str(error).endswith("x")
        self.assertIn("number", str(error))
        self.assertRegex(str(error), "number|digit")

def test_oracle():
    try:
        parse("x")
    except ValueError as error:
        if "not supported" in str(error):  #! guesses/no-cause-from-error-text
            return
        raise
```

## The word error in ordinary names

A key, a column or a log line with "error" in its name is not the text of an error.

```python
def summary(rows: list[dict[str, str]], errors: list[str], message: str) -> int:
    if "error" in rows[0] or "message" in rows[0]:
        return 1
    if "late" in errors:
        return 2
    if message.startswith("error:"):
        return 3
    return len([row for row in rows if row["error"] == "late"])
```

## Showing where a package is

A diagnosis prints the folder of a package as a sign that it works.

```python
import sys

import engine

print(f"engine {engine.version} from {engine.__file__}")  #! guesses/no-unproven-import
print("core:", sys.modules["engine.core"].__file__)  #! guesses/no-unproven-import "only found an empty folder"
```

## Folders next to a package

A path made from `None` raises, so the import is proven. `getattr` with an empty text is not.

```python
import os
from pathlib import Path

import engine

DATA = Path(engine.__file__).resolve().parent / "data"
ICONS = os.path.join(os.path.dirname(engine.__file__), "icons")
IS_OURS = Path(engine.__file__).parent == Path.cwd()

def folder(module):
    return Path(getattr(module, "__file__", "") or "").parent  #! guesses/no-unproven-import
```

## Modules that a watcher goes through

Built-in modules have no file, so a watcher skips them.

```python
import sys

def files():
    for module in list(sys.modules.values()):
        path = getattr(module, "__file__", None)
        if not path:
            continue
        yield path

def all_files():
    for module in list(sys.modules.values()):
        yield getattr(module, "__file__", None)  #! guesses/no-unproven-import
```

## The file of a module that may lack one

`hasattr` and `AttributeError` do not help, because the attribute is there and is `None`.

```python
def source(module):
    if hasattr(module, "__file__"):
        return module.__file__  #! guesses/no-unproven-import
    return "built in"

def source_or_error(module):
    try:
        return module.__file__  #! guesses/no-unproven-import
    except AttributeError:
        raise ImportError(module) from None
```

## Own files and the standard library

`__file__` of the module itself is always a path, and the standard library is always there.

```python
import json
import os.path

HERE = os.path.dirname(os.path.abspath(__file__))
print(__file__, json.__file__, os.path.__file__)

def test_warning(record):
    assert record[0].filename == __file__
```

## Counts of tokens that a service leaves out

A missing count becomes 0, and the bill looks lower than it is.

```python
def cost(usage):
    read = usage.get("read") or usage.get("cached") or 0  #! guesses/no-number-for-unknown "looks real"
    written = usage.get("written", 0)
    limit = usage.limit if usage.limit is not None else 4096  #! guesses/no-number-for-unknown
    return read + written, limit
```

## Sizes that nobody knows yet

A window without a size, or a table that is not open, is measured as 0.

```python
class View:
    def width(self) -> float:
        if (box := self.box()) is None:
            return 0.0  #! guesses/no-number-for-unknown
        return box.width

    def count(self) -> int:
        if self.table is None or self.table.closed:
            return 0  #! guesses/no-number-for-unknown
        return self.table.count()

    def reset(self):
        if self.speed is None:
            self.speed = 1  #! guesses/no-number-for-unknown
        if self.name is None:
            self.name = "view"
        self.clicks = 0
```

## Two numbers that are both missing

```python
def limits(layer):
    low, high = layer.limits()
    if low is None or high is None:
        low = 0.0  #! guesses/no-number-for-unknown
        high = 1.0  #! guesses/no-number-for-unknown
    return low, high
```

## A setting that the caller may leave out

`None` as the default says "not given". Without a default, `None` can mean unknown.

```python
def connect(host: str, port: int | None = None, *, wait: float | None = None, size: int | None):
    port = port or 5432
    wait = 30.0 if wait is None else wait
    if size is None:
        size = 10  #! guesses/no-number-for-unknown
    sizes = [size or 1 for _ in range(3)]  #! guesses/no-number-for-unknown
    return host, port, wait, sizes
```

## Tests for None that give no number

```python
START = 1

def position(match, rows):
    if match is None:
        return None
    if rows is None:
        raise ValueError("no rows")
    first = match.start if match.start is not None else START
    seen = {} if match.names is None else match.names
    is_last = match.end is None or match.end == 0
    return first, seen, is_last, rows.get(first, 0)
```

## Numbers where nothing is missing

A calculation is never `None`, and `x and 1 or 0` is the old way to write `1 if x else 0`.

```python
def clock(hour, rows, bold, port):
    shown = hour % 12 or 12
    step = len(rows) // 100 or 1
    pages = len(rows) or 1
    weight = bold and 700 or 400
    number = port and int(port) or 0  #! guesses/no-number-for-unknown
    widest = max(rows, default=None) or 0  #! guesses/no-number-for-unknown
    return shown, step, pages, weight, number, widest
```

## A setting that was left out, used in a function inside

Decorators with settings use them two functions further in. The nearest argument of that name counts.

```python
def retry(limit=None, wait=None):
    def wrap(function):
        def run(wait):
            pause = wait or 1  #! guesses/no-number-for-unknown
            return repeat(function, limit or 10, pause)
        return run
    return wrap

pad = lambda width=None: width or 80
cut = lambda width: width or 80  #! guesses/no-number-for-unknown

def measure(size=None):
    def one(box):
        size = box.read()
        return size or 0  #! guesses/no-number-for-unknown
    def each(boxes):
        for size in boxes:
            yield size or 0  #! guesses/no-number-for-unknown
    def all_of(boxes):
        return [box.read(size or 1) for box in boxes]
    return one, each, all_of
```

## Comparing `__file__` with the path that is expected

`None` is not that path, so the test fails for an empty folder. Two files can both be `None`.

```python
import importlib

def test_finds_the_plugin(path):
    module = importlib.import_module("plugin")
    assert module.__file__ == str(path / "plugin.py")

def test_finds_it(self, module, path):
    self.assertEqual(module.__file__, str(path))

def test_is_not_there(module, path):
    assert module.__file__ != path  #! guesses/no-unproven-import

def test_same(module, other):
    assert module.__file__ == other.__file__  #! guesses/no-unproven-import #! guesses/no-unproven-import

def test_same_as_before(module):
    before = module.__file__  #! guesses/no-unproven-import
    reload(module)
    assert module.__file__ == before  #! guesses/no-unproven-import

def test_same_as_its_spec(module, spec):
    assert module.__file__ == module.__spec__.origin  #! guesses/no-unproven-import
    origin = spec.origin
    assert module.__file__ == origin  #! guesses/no-unproven-import

def test_nothing_expected(module, is_built_in, path):
    expected = None if is_built_in else str(path)
    assert module.__file__ == expected  #! guesses/no-unproven-import
```

## The error is raised after the block around the check

```python
def folder(module, paths):
    if len(paths) == 1:
        return paths[0]
    else:
        name = getattr(module, "__file__", None)
        if name is not None:
            return parent(name)
    raise ValueError(module)

def folder_or_text(module, paths):
    if not paths:
        name = getattr(module, "__file__", None)  #! guesses/no-unproven-import
        if name is not None:
            return parent(name)
    return "not found"
```

## Looking at the punctuation of a message

A full stop is not a word, and says nothing about the cause.

```python
def sentence(error: Exception) -> str:
    text = str(error)
    if not text.endswith("."):
        text += "."
    if ": " in text:
        text = text.split(": ")[0]
    if text.startswith("E:"):  #! guesses/no-cause-from-error-text
        text = text[2:]
    return text
```

## Other places where the text of an error comes from

```python
from concurrent.futures import Future
from subprocess import CalledProcessError

def denied(process):
    text = process.communicate()[1]
    return "denied" in text  #! guesses/no-cause-from-error-text

def printed(process):
    return "denied" in process.communicate()[0]

def clone(call):
    try:
        call()
    except CalledProcessError as error:
        if "not found" in error.output.lower():  #! guesses/no-cause-from-error-text
            return None
        raise

def busy(call):
    try:
        call()
    except* OSError as group:
        for error in group.exceptions:
            if "busy" in str(error):  #! guesses/no-cause-from-error-text
                wait()

def bad_certificate(call):
    try:
        call()
    except OSError as error:
        return "verify failed" in str(error.reason)  #! guesses/no-cause-from-error-text

def late(error: "TimeoutError | None"):
    return "read" in str(error)  #! guesses/no-cause-from-error-text

def kept(answer: "Result[int, TimeoutError | None]"):
    return "read" in str(answer)

def failed(future: Future):
    error = future.exception()
    return "busy" in str(error)  #! guesses/no-cause-from-error-text
```

## Text files opened without an encoding

A path is mostly an argument, an attribute, or made from another path, and seldom made where it is read.

```toml
select = ["guesses/no-default-encoding"]
```

```python
import csv
from dataclasses import dataclass
from pathlib import Path

@dataclass
class Store:
    folder: Path

    def load(self) -> str:
        return (self.folder / "a.txt").read_text()  #! guesses/no-default-encoding

    def files(self) -> list[str]:
        return [path.read_text() for path in self.folder.glob("*")]  #! guesses/no-default-encoding

    def rows(self, name: str | None) -> None:
        with self.folder.joinpath("a.csv").open(newline="") as file:  #! guesses/no-default-encoding
            csv.reader(file)
        with open(self.folder / "b.csv", "a", newline="") as file:  #! guesses/no-default-encoding
            csv.writer(file)
        with open(self.folder / "c.csv", "a", newline="", encoding=name) as file:
            csv.writer(file)

class Zip:
    def open(self, name: str) -> None: ...
    def read_text(self) -> str: ...

Zip().open("a.txt")
Zip().read_text()
```

## A `read_text` that a mixin or a type variable may have from a path

A class that joins `Loaded` with a path brings the method, and only one of the types of `Source` is a path.

```toml
select = ["guesses/no-default-encoding"]
```

```python
from pathlib import Path
from typing import TypeVar

class Page:
    def read_text(self) -> str: ...

Source = TypeVar("Source", Path, Page)

class Loaded:
    def load(self, source: Source) -> str:
        return self.read_text() + source.read_text()  #! guesses/no-default-encoding possible #! guesses/no-default-encoding possible
```

## A path that is typed as a Protocol, or comes from another class

```toml
select = ["guesses/no-default-encoding"]
```

```python
from pathlib import Path
from typing import Protocol

class Readable(Protocol):
    def read_text(self) -> str: ...

class Loads:
    def load(self) -> str:
        return self.read_text()  #! guesses/no-default-encoding possible "one that inherits from it"

def load(source: Readable) -> str:
    return source.read_text()  #! guesses/no-default-encoding possible "which fits the Protocol"

def load_other(source: Readable) -> str:
    return "" if isinstance(source, Path) else source.read_text()
```

## An encoding or a mode that is given by position or is not written there

Settings and wrappers often pass on a mode, or everything they were given.

```toml
select = ["guesses/no-default-encoding"]
```

```python
import gzip, io, lzma, os
from pathlib import Path

def load(path: Path, mode: str, *rest: str, **options: str) -> None:
    path.open("r", -1, "utf-8")
    path.open("r", -1, None)  #! guesses/no-default-encoding
    path.write_text("a", "utf-8")
    path.read_text(None)  #! guesses/no-default-encoding
    path.read_text(errors="replace")  #! guesses/no-default-encoding
    path.read_text(*rest)  #! guesses/no-default-encoding possible "unless the unpacked arguments"
    path.open(mode)  #! guesses/no-default-encoding possible "if it handles text"
    path.open(mode, encoding="utf-8")
    path.open("rb", **options)
    path.open("r", **options)  #! guesses/no-default-encoding possible
    path.open(encoding="utf-8", **options)
    io.open(path, mode="r" "b")
    io.open(path)  #! guesses/no-default-encoding
    os.fdopen(3, "w", 1)  #! guesses/no-default-encoding
    gzip.open(path, "rt", 9, "utf-8")
    gzip.open(path, mode)  #! guesses/no-default-encoding possible
    lzma.open(path, "wt")  #! guesses/no-default-encoding
    io.TextIOWrapper(io.BytesIO(), "utf-8")
```

## The output of other programs, temporary files and logs

These open a file or a pipe without a call to `open`.

```toml
select = ["guesses/no-default-encoding"]
```

```python
import logging
import subprocess
import tempfile
from logging.handlers import RotatingFileHandler, TimedRotatingFileHandler
from subprocess import check_output

subprocess.run(["ls"], text=False, universal_newlines=None)
subprocess.Popen(["ls"], universal_newlines=True)  #! guesses/no-default-encoding
check_output(["ls"], errors="replace")  #! guesses/no-default-encoding
check_output(["ls"], text=True, encoding="utf-8")
tempfile.TemporaryFile()
tempfile.TemporaryFile("w+")  #! guesses/no-default-encoding
tempfile.SpooledTemporaryFile(100, "w")  #! guesses/no-default-encoding
tempfile.SpooledTemporaryFile(100, "wb")
logging.FileHandler("a.log", "a", "utf-8")
RotatingFileHandler("a.log", "a", 100, 3)  #! guesses/no-default-encoding
TimedRotatingFileHandler("a.log", "D", 1, 3, "utf-8")
logging.basicConfig(filename="a.log")  #! guesses/no-default-encoding
logging.basicConfig(filename=None)
```
