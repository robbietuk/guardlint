# Modern

```toml
select = ["modern"]
target-version = "py314"
```

## A type variable that only some code can see

Type variables are also declared under `if TYPE_CHECKING:`, inside functions and with a bound in quotes.

```toml
select = ["modern/no-old-generics"]
target-version = "py312"
```

```python
import typing
from typing import TYPE_CHECKING, NewType, TypeVar

if TYPE_CHECKING:
    S = TypeVar("S", bound="Ship", contravariant=True)  #! modern/no-old-generics "`S`"

def loader() -> object:
    K = typing.TypeVar(  #! modern/no-old-generics "`K`"
        "K",
        int,
        str,
    )
    return K

BerthId = NewType("BerthId", int)

class Fleet[T]:
    def first(self) -> T: ...
```

## A project's own AnyStr

A project may declare `AnyStr` itself. Then only the declaration is reported, not each use.

```toml
select = ["modern/no-old-generics"]
target-version = "py312"
```

```python
from typing import Generic, TypeVar

AnyStr = TypeVar("AnyStr", str, bytes)  #! modern/no-old-generics "`AnyStr` is declared"

class Pipe(Generic[AnyStr]):
    def read(self) -> AnyStr: ...
```

```python other.py
from typing import AnyStr

def read(path: "AnyStr") -> "list[AnyStr]": ...  #! modern/no-old-generics #! modern/no-old-generics
```

## A backport in the except of its original

The usual way to support two versions. In a project that needs only the newer one, both halves are reported.

```python
try:
    import tomllib  #! modern/no-import-fallback "without a fallback"
except ModuleNotFoundError:
    import tomli as tomllib  #! modern/no-backports "use tomllib"

import typing

if typing.TYPE_CHECKING:
    from exceptiongroup import ExceptionGroup  #! modern/no-backports
```

## Names that only look like a backport

A project can have a copy of a package in a folder of its own, and other packages have similar names.

```python app/zones.py
import tomli_w
import pytz_deprecation_shim
import typing_extensions
from cached_property import threaded_cached_property
from .vendor import pytz
from .vendor.tomli import loads
from app.vendor import toml
```

## One line that imports a backport among others

```python
import os, pytz, json  #! modern/no-backports "`pytz`"
import importlib_metadata as metadata, pytz.exceptions  #! modern/no-backports "importlib.metadata" #! modern/no-backports "`pytz`"
from pkg_resources import (  #! modern/no-backports
    parse_version,
    resource_filename,
)
```

## A faster package with the standard one behind it

Here the first import may fail, so the fallback is needed. The other way round it never runs.

```python
try:
    import quickjson as json
except ImportError:
    import json

try:
    import json as plain  #! modern/no-import-fallback "`json`"
except ImportError:
    import quickjson as plain
```

## Modules that a Python may be built without

Whether these are there depends on the system, not on the version.

```python
try:
    import fcntl
except ImportError:
    fcntl = None
try:
    import sqlite3
except ImportError:
    sqlite3 = None
try:
    import bz2, lzma
except ImportError:
    bz2 = lzma = None
try:
    import winreg
except ImportError:
    winreg = None
```

## An import in a try that does more, or catches more

A try that also checks something else still has a purpose.

```python
import sys

try:
    import tomllib
    CONFIG = tomllib.loads("a = 1")
except ImportError:
    CONFIG = {}

try:
    if sys.platform == "linux":
        import json
except ImportError:
    json = None

def cached() -> object:
    try:
        from functools import cached_property  #! modern/no-import-fallback "`functools.cached_property`"
    except ImportError as error:
        raise RuntimeError("Python is too old") from error
    return cached_property
```

## An event loop that a class keeps

Older services make a loop when they start and run things on it later.

```toml
select = ["modern/no-manual-event-loop"]
target-version = "py311"
```

```python
import asyncio
from asyncio import events

class Service:
    def __init__(self, loop: asyncio.AbstractEventLoop | None = None) -> None:
        self.loop = loop or asyncio.get_event_loop()  #! modern/no-manual-event-loop

    def fetch(self, name: str) -> None:
        self.loop.run_until_complete(self.load(name))  #! modern/no-manual-event-loop

    async def load(self, name: str) -> None: ...

spare = events.new_event_loop()  #! modern/no-manual-event-loop
asyncio.SelectorEventLoop().run_until_complete(Service().load("a"))  #! modern/no-manual-event-loop
```

## An event loop that is not asyncio's

Message queues and faster loops have functions with the same names.

```toml
select = ["modern/no-manual-event-loop"]
target-version = "py311"
```

```python
import asyncio
import fastloop
from queues.hub import get_event_loop

hub = get_event_loop()
loop = fastloop.new_event_loop()
loop.run_until_complete(work())  #! modern/no-manual-event-loop possible
with asyncio.Runner(loop_factory=fastloop.new_event_loop) as runner:
    runner.run(work())
```

## Waiting for cancelled tasks

After `cancel()`, tasks are collected with `return_exceptions=True`. A `TaskGroup` can't do that.

```toml
select = ["modern/no-gather"]
target-version = "py311"
```

```python
import asyncio

async def stop(tasks: list[asyncio.Task[None]], keep: bool) -> None:
    for task in tasks:
        task.cancel()
    await asyncio.gather(*tasks, return_exceptions=True)
    await asyncio.gather(*tasks, return_exceptions=keep)

async def start(names: list[str]) -> None:
    one, two = await asyncio.gather(load("a"), load("b"))  #! modern/no-gather
    await asyncio.wait_for(asyncio.gather(*(load(n) for n in names)), timeout=5)  #! modern/no-gather
```

## A gather that has nothing to do with asyncio

```toml
select = ["modern/no-gather"]
target-version = "py311"
```

```python
import cluster

class Crew:
    def gather(self, *names: str) -> None: ...

Crew().gather("Ada", "Bo")
cluster.gather(["Ada"])
```

## Work handed to a pool that may be None

Only a plain `None` is the default pool for certain. A name that may hold a pool is left alone.

```toml
select = ["modern/no-default-executor"]
target-version = "py311"
```

```python
import asyncio
from concurrent.futures import Executor
from functools import partial

class Weigher:
    pool: Executor | None = None

    async def weigh(self, boat: str) -> None:
        loop = asyncio.get_running_loop()
        await loop.run_in_executor(self.pool, len, boat)
        await loop.run_in_executor(  #! modern/no-default-executor
            None,
            partial(sorted, boat, reverse=True),
        )
```

## Walking a folder for its first level only

```toml
select = ["modern/no-os-walk"]
target-version = "py312"
```

```python
import ast
import os
from os import walk as list_tree

_, folders, files = next(os.walk("docks"))  #! modern/no-os-walk
found = sorted(list_tree("docks", topdown=False))  #! modern/no-os-walk
nodes = list(ast.walk(ast.parse("1")))
for step in os.fwalk("docks"):
    pass
```

## A folder that is changed by a test tool

Test tools change the folder back themselves. Handing `os.chdir` to something else is a use of it as well.

```toml
select = ["modern/no-os-chdir"]
target-version = "py311"
```

```python
import atexit
import os

def test_load(monkeypatch, tmp_path) -> None:
    monkeypatch.chdir(tmp_path)

class Shell:
    def chdir(self, folder: str) -> None:
        os.chdir(folder)  #! modern/no-os-chdir

Shell().chdir("docks")
atexit.register(os.chdir, os.getcwd())  #! modern/no-os-chdir
```

## Deprecated properties, setters and constructors

```python
import warnings

class Boat:
    def __new__(cls) -> "Boat":
        warnings.warn("Use Ship.", DeprecationWarning, stacklevel=2)  #! modern/no-manual-deprecation "this class"
        return super().__new__(cls)

    @property
    def size(self) -> int:
        """The size. Use length."""
        warnings.warn("Use length.", DeprecationWarning, stacklevel=2)  #! modern/no-manual-deprecation "`size`"
        return 1

    @size.setter
    def size(self, size: int) -> None:
        warnings.warn("Use {}.".format("length"), DeprecationWarning, stacklevel=2)  #! modern/no-manual-deprecation
```

## A warning about one argument or one model

Only some calls are deprecated here, or each call has its own text. A decorator can't say that.

```python
import warnings

class Engine:
    def __init__(self, model: str, colour: str | None = None) -> None:
        if colour is not None:
            warnings.warn("colour does nothing", DeprecationWarning, stacklevel=2)
        self.model = model

    def _start_old(self) -> None:
        """Start an engine of the older kind."""
        warnings.warn(f"{self.model} is an old engine", DeprecationWarning, stacklevel=3)
        self.model = "old"

    def stop(self) -> None:
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", DeprecationWarning)
```

## Markers made with object()

They mark a missing argument, in a module, a class or a test. An `object()` that is not given a plain name is something else.

```toml
select = ["modern/no-object-sentinel"]
target-version = "py315"
```

```python
from typing import Any

_UNSET: Any = object()  #! modern/no-object-sentinel "`_UNSET`"

class Options:
    MISSING = object()  #! modern/no-object-sentinel

def test_same(app) -> None:
    connection = object()  #! modern/no-object-sentinel
    app.connection = object()
    app.parts["hull"] = object()
    assert app.use(object()) is not connection
```

## Hashing a file from a method

```toml
select = ["modern/no-manual-file-digest"]
target-version = "py311"
```

```python
import hashlib

class Checker:
    def __init__(self) -> None:
        self.digest = hashlib.blake2b()

    def add(self, file) -> None:
        for block in iter(lambda: file.read(4096), b""):  #! modern/no-manual-file-digest
            self.digest.update(block)

    def add_all(self, file) -> None:
        while 1:  #! modern/no-manual-file-digest
            block = file.read(65536)
            if block == b"":
                break
            self.digest.update(block)
```

## Loops that change what they hash, or hash no file

```toml
select = ["modern/no-manual-file-digest"]
target-version = "py311"
```

```python
import hashlib

def digest_text(file, lines: list[bytes], answer) -> None:
    digest = hashlib.sha256()
    while block := file.read(4096):
        digest.update(block.replace(b"\r\n", b"\n"))
    for line in lines:
        digest.update(line)
    for part in answer.iter_content(4096):
        digest.update(part)
    seen: set[int] = set()
    while block := file.read(4096):
        seen.update(block)

async def digest_stream(stream) -> None:
    digest = hashlib.sha256()
    while block := await stream.read(4096):
        digest.update(block)
```

## A value worked out in several steps and then kept

```toml
select = ["modern/no-manual-cached-property"]
```

```python
class Harbour:
    _depth: float | None = None

    def __init__(self, soundings: list[float]) -> None:
        self._soundings = soundings
        self._chart = None

    @property
    def chart(self) -> dict[int, float]:  #! modern/no-manual-cached-property "`_chart`"
        """The depth at each buoy."""
        if self._chart is None:
            numbered = enumerate(self._soundings)
            self._chart = dict(numbered)
        return self._chart

    @property
    def depth(self) -> float:  #! modern/no-manual-cached-property
        if self._depth is None:
            self._depth = min(self.chart.values())
        return self._depth
```

## A kept value that something throws away

When the data changes, the value has to be worked out again. That may happen in another method, or when a copy is made.

```toml
select = ["modern/no-manual-cached-property"]
```

```python
class Route:
    def __init__(self) -> None:
        self._stops: list[str] = []
        self._length = None
        self._text = None
        self._map = None

    def add(self, stop: str) -> None:
        self._stops.append(stop)
        self._length, self._other = None, None

    def __getstate__(self) -> dict[str, object]:
        state = self.__dict__.copy()
        del state["_text"]
        return state

    @property
    def length(self) -> int:
        if self._length is None:
            self._length = len(self._stops)
        return self._length

    @property
    def text(self) -> str:
        if self._text is None:
            self._text = ", ".join(self._stops)
        return self._text

    @property
    def map(self) -> object:
        if Route._map is None:
            Route._map = object()
        return Route._map
```

## Merging settings with defaults

```toml
select = ["modern/no-dict-unpack-merge"]
```

```python
import os

DEFAULTS: dict[str, str] = {"port": "80"}

def settings(given: dict[str, str] | None, **more: str) -> dict[str, str]:
    env = {**os.environ, **more}  #! modern/no-dict-unpack-merge possible
    merged = {**DEFAULTS, **more}  #! modern/no-dict-unpack-merge
    merged = {**merged, **{name: "1" for name in "ab"}}  #! modern/no-dict-unpack-merge
    merged = {**merged, "host": "sea", **env}
    return {**merged, **(given or {})}  #! modern/no-dict-unpack-merge
```

## Imports for type checkers next to other code

Only imports at the top of a module can be lazy, and a branch with another condition does more than hide an import.

```toml
select = ["modern/no-type-checking-imports"]
target-version = "py315"
```

```python
import typing as t
from typing import TYPE_CHECKING

if t.TYPE_CHECKING:  #! modern/no-type-checking-imports
    from yard import (
        Crane,
    )
if TYPE_CHECKING:  #! modern/no-type-checking-imports
    from yard import Dock

    Place = Dock | None
if not TYPE_CHECKING:
    import yard
if TYPE_CHECKING or t.version > 3:
    import cranes

class Boat:
    if TYPE_CHECKING:
        def __getattr__(self, name: str) -> int: ...
```

## A function that narrows, in a callable and in quotes

```python
from collections.abc import Callable
from typing import TypeGuard

Check = Callable[[object], TypeGuard[str]]  #! modern/no-typeguard

def is_name(x: object) -> "TypeGuard[str]":  #! modern/no-typeguard
    return isinstance(x, str)
```

## A dictionary or a loop object that is worked out from itself

Nothing says what is in `seen` and `done`, so what they hold may be the thing to replace.

```toml
select = ["modern/no-dict-unpack-merge", "modern/no-manual-event-loop"]
target-version = "py311"
```

```python
def merge(name, more) -> None:
    seen = {}
    seen[name] = {**seen.get(name, {}), **more}  #! modern/no-dict-unpack-merge possible

def run(loop) -> None:
    done = {}
    done["a"] = done["a"].run_until_complete(loop)  #! modern/no-manual-event-loop possible
```

## A helper that warns about an argument, and a test that warns

Neither is deprecated itself. A method whose name only starts like a test, and that does its work after the warning, is. Several functions often share one text for an old argument, so the warning gets its own.

```toml
select = ["modern/no-manual-deprecation"]
target-version = "py313"
```

```python
import warnings

def _warn_about_colour() -> None:
    warnings.warn("The argument colour is deprecated.", DeprecationWarning, stacklevel=2)

def paint(colour: str | None = None) -> None:
    if colour is not None:
        _warn_about_colour()

def test_a_warning_is_an_error() -> None:
    warnings.warn("old", DeprecationWarning)

def old() -> None:
    warnings.warn("Use paint.", DeprecationWarning, stacklevel=2)  #! modern/no-manual-deprecation

class Client:
    def test_connection(self) -> bool:
        """Say whether the server answers."""
        warnings.warn("Use ping.", DeprecationWarning, stacklevel=2)  #! modern/no-manual-deprecation "`test_connection`"
        return self.ping()

    def ping(self) -> bool: ...
```

## Texts of warnings that are kept in a class

Some libraries keep all their messages in one place. The text is still the same for every call, but not when the class is given to the function around it.

```toml
select = ["modern/no-manual-deprecation"]
target-version = "py313"
```

```python
import warnings

class Messages:
    W01 = "Use sail()."

def row() -> None:
    warnings.warn(Messages.W01, DeprecationWarning, stacklevel=2)  #! modern/no-manual-deprecation

def outdated(Old: type) -> object:
    def make() -> object:
        warnings.warn(Old.NAME, DeprecationWarning, stacklevel=2)
        return Old()
    return make
```

## Hashing loops that read first, or return from inside

Two older ways to write the loop, from before `:=`. If the first piece is something else than the file, `file_digest` can not replace the loop.

```toml
select = ["modern/no-manual-file-digest"]
target-version = "py311"
```

```python
import hashlib

def read_first(file) -> str:
    digest = hashlib.sha256()
    block = file.read(65536)
    while block:  #! modern/no-manual-file-digest
        digest.update(block)
        block = file.read(65536)
    return digest.hexdigest()

def with_a_header(file, block: bytes) -> None:
    digest = hashlib.sha256()
    while block:
        digest.update(block)
        block = file.read(65536)

def return_inside(file) -> str:
    digest = hashlib.sha256()
    while True:  #! modern/no-manual-file-digest
        block = file.read(65536)
        if not block:
            return digest.hexdigest()
        digest.update(block)
```

## A folder as text, and file names that stay text

`Path.walk` gives a path for the folder only.

```toml
select = ["modern/no-os-walk"]
target-version = "py312"
```

```python
import os

for folder, folders, files in os.walk("docks"):  #! modern/no-os-walk "gives the folder as text"
    print([os.path.join(folder, file) for file in files])
```

## Types that only type checkers have

`_typeshed` does not exist when the code runs, so a lazy import of it would fail. Next to other imports, the block is still reported.

```toml
select = ["modern/no-type-checking-imports"]
target-version = "py315"
```

```python
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from _typeshed import StrPath

def load(path: "StrPath") -> None: ...
```

```python other.py
from typing import TYPE_CHECKING

if TYPE_CHECKING:  #! modern/no-type-checking-imports
    from _typeshed import StrPath
    from yard import Crane
```

## A fallback with an else

What is in `else` always runs, and must be kept.

```toml
select = ["modern/no-import-fallback"]
target-version = "py311"
```

```python
POOLS = {"plain": "app.plain"}

try:
    import concurrent.futures  #! modern/no-import-fallback
except ImportError:
    pass
else:
    POOLS["threads"] = "app.threads"
```

## Merging two typed dictionaries

This is left out on purpose: with `|`, the result of two different ones may be of another type.

```toml
select = ["modern/no-dict-unpack-merge"]
```

```python
from typing import TypedDict

class Limits(TypedDict, total=False):
    size: int

def join(given: Limits, more: Limits) -> Limits:
    return {**given, **more}
```
