# Bans on methods, attributes and operators

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."
```

## A connection in a list, a dictionary or a tuple keeps its type

Jobs often keep one connection for each shard. Loops, comprehensions, unpacking and helpers such as `zip` hand them on.

```python
import sqlite3
from collections import deque
from itertools import chain

def close_day(shards: list[sqlite3.Connection], by_name: dict[str, sqlite3.Connection], names: list[str]) -> None:
    for index, shard in enumerate(shards):
        shard.commit()  #! local/no-commit
    for name, shard in zip(names, reversed(shards)):
        name.upper()
        shard.commit()  #! local/no-commit
    for name, shard in by_name.items():
        shard.commit()  #! local/no-commit
    first, *others = shards
    others[0].commit()  #! local/no-commit
    deque(shards).popleft().commit()  #! local/no-commit
    by_name.get("main", first).commit()  #! local/no-commit
    done = [shard.commit() for shard in chain(shards, by_name.values())]  #! local/no-commit
    done.append(None)
```

## A narrowed value is known, and the other branch is left alone

Functions take a connection or something else, and find out which with `isinstance`, a `match` or an early return.

```python
import sqlite3

class Cloud:
    def commit(self) -> None: ...

def save(target: sqlite3.Connection | Cloud, given: object, maybe: sqlite3.Connection | None) -> None:
    if isinstance(target, Cloud):
        target.commit()
    else:
        target.commit()  #! local/no-commit
    if isinstance(given, (sqlite3.Connection, str)):
        given.commit()  #! local/no-commit
    match given:
        case Cloud() as cloud:
            cloud.commit()
        case {"db": sqlite3.Connection() as inner}:
            inner.commit()  #! local/no-commit
    if maybe is None:
        return
    maybe.commit()  #! local/no-commit
```

## A value that may be one of two classes is reported for the banned one

One branch opens the real thing and the other a stand-in, and the code below is the same for both.

```python
import sqlite3

class Memory:
    def commit(self) -> None: ...

def run(dry: bool) -> None:
    store = Memory() if dry else sqlite3.connect("shop.db")
    store.commit()  #! local/no-commit
    only_memory = Memory()
    only_memory.commit()
    try:
        late = sqlite3.connect("late.db")
    except sqlite3.Error:
        late = None
    if late:
        late.commit()  #! local/no-commit
```

## Awaited values and asynchronous loops

A pool gives connections through `await`, `async with` and `async for`.

```python
import asyncio
import sqlite3
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager

class Pool:
    async def take(self) -> sqlite3.Connection: ...
    async def commit(self) -> None: ...
    def __aiter__(self) -> AsyncIterator[sqlite3.Connection]: ...
    @asynccontextmanager
    async def lend(self) -> AsyncIterator[sqlite3.Connection]:
        yield await self.take()

async def flush(pool: Pool) -> None:
    (await pool.take()).commit()  #! local/no-commit
    one, two = await asyncio.gather(pool.take(), pool.take())
    two.commit()  #! local/no-commit
    task = asyncio.create_task(pool.take())
    (await task).commit()  #! local/no-commit
    async with pool.lend() as lent:
        lent.commit()  #! local/no-commit
    async for each in pool:
        each.commit()  #! local/no-commit
    await pool.commit()
```

## A context manager hands over its value

`closing` and a generator with `@contextmanager` both give back what they hold.

```python
import sqlite3
from collections.abc import Iterator
from contextlib import closing, contextmanager

@contextmanager
def ledger() -> Iterator[sqlite3.Connection]:
    with closing(sqlite3.connect("ledger.db")) as db:
        yield db
        db.commit()  #! local/no-commit

with ledger() as first, ledger() as second:
    second.commit()  #! local/no-commit
with open("ledger.txt") as file:
    file.close()
```

## Fields of a data class, a named tuple and a typed dictionary

Settings objects carry the connection around under a name of their own.

```python
import sqlite3
from dataclasses import dataclass, field
from typing import NamedTuple, TypedDict

@dataclass
class Services:
    db: sqlite3.Connection
    backups: list[sqlite3.Connection] = field(default_factory=list)
    commit: str = "abc123"

    def finish(self) -> str:
        self.db.commit()  #! local/no-commit
        self.backups[0].commit()  #! local/no-commit
        return self.commit

class Link(NamedTuple):
    db: sqlite3.Connection
    label: str

class Options(TypedDict):
    db: sqlite3.Connection

def end(link: Link, options: Options) -> None:
    link.db.commit()  #! local/no-commit
    link[0].commit()  #! local/no-commit
    options["db"].commit()  #! local/no-commit
```

## An attribute that starts as None and is filled in later

A window or a service makes its connection when it is first needed. With no type written, the value it gets later counts.

```python
import sqlite3

class Archive:
    def __init__(self, given, path: str) -> None:
        self._db = None
        self._given = given
        self._path = path

    def open(self) -> None:
        self._db = sqlite3.connect(self._path)

    def close(self) -> None:
        if self._db is not None:
            self._db.commit()  #! local/no-commit
        self._given.commit()  #! local/no-commit possible
```

## With unknown = "ignore", only what has a type is reported

Half of a code base has type hints. The other half must stay quiet for a name as common as this one.

```toml
select = []

[[ban]]
id = "no-close"
names = ["socket.socket.close"]
unknown = "ignore"
message = "Use `with`."
```

```python
import socket
from somewhere import client

def untyped(sock):
    sock.close()
    client.close()
    if hasattr(sock, "close"):
        sock.close()

def typed(sock: socket.socket) -> None:
    sock.close()  #! local/no-close
    conn, address = sock.accept()
    conn.close()  #! local/no-close
    print(address)

def tested(thing) -> None:
    if isinstance(thing, socket.socket):
        thing.close()  #! local/no-close
    thing.close()
```

## A Path made by any of its own methods is a Path

Scripts build paths with `/`, `parent` and `glob`, and read them where the loop ends up. `os.path` and strings are not paths.

```toml
select = []

[[ban]]
id = "no-read-text"
names = ["pathlib.Path.read_text", "pathlib.Path.exists"]
message = "Call `files.load`."
```

```python
import os
from pathlib import Path

HERE = Path(__file__).resolve().parent

def notes(folder: str | Path) -> dict[str, str]:
    folder = Path(folder)
    found = {path.stem: path.read_text() for path in sorted(folder.glob("*.txt"))}  #! local/no-read-text
    found["about"] = (HERE / "docs" / "about.txt").read_text()  #! local/no-read-text
    if any(path.exists() for path in HERE.parent.iterdir()):  #! local/no-read-text
        found["here"] = str(HERE)
    if os.path.exists(str(folder)):
        found["there"] = os.fspath(folder)
    return found
```

## What subprocess gives back, as an attribute and not as a call

Reading `returncode` by hand is easy to forget to do. The error that `check=True` raises has one too, and is another class.

```toml
select = []

[[ban]]
id = "no-returncode"
names = ["subprocess.CompletedProcess.returncode"]
message = "Pass `check=True`."
```

```python
import subprocess

def tag() -> str:
    result = subprocess.run(["git", "describe"], capture_output=True, text=True)
    if result.returncode != 0:  #! local/no-returncode
        return "none"
    try:
        subprocess.run(["git", "fetch"], check=True)
    except subprocess.CalledProcessError as error:
        return f"failed with {error.returncode}"
    process = subprocess.Popen(["git", "gc"])
    process.wait()
    return f"{process.returncode} {result.stdout}"
```

## A logger from any place, but not the functions of the module

`logging.warning` is a function that uses the root logger. It is not `Logger.warning`.

```toml
select = []

[[ban]]
id = "no-warning"
names = ["logging.Logger.warning"]
message = "Raise, or use `info`."
```

```python
import logging

log = logging.getLogger(__name__)

class Printer:
    def __init__(self, logger: logging.Logger | None = None) -> None:
        self.log = logger or logging.getLogger("printer")
        self.child = self.log.getChild("tray")

    def warning(self, text: str) -> None:
        self.child.warning(text)  #! local/no-warning

    def jam(self) -> None:
        self.warning("paper jam")
        self.log.warning("paper jam")  #! local/no-warning
        logging.warning("paper jam")
        logging.getLogger().warning("paper jam")  #! local/no-warning

log.warning("loaded")  #! local/no-warning
```

## A method that is passed on without a call

Callbacks, `partial` and `map` use the method just as a call does.

```python
import atexit
import sqlite3
from functools import partial

class Undo:
    def commit(self) -> None: ...

def wire(db: sqlite3.Connection, undo: Undo, buttons: dict[str, object]) -> None:
    atexit.register(db.commit)  #! local/no-commit
    later = partial(db.commit)  #! local/no-commit
    buttons["save"] = lambda: db.commit()  #! local/no-commit
    buttons["undo"] = undo.commit
    list(map(sqlite3.Connection.commit, [db]))  #! local/no-commit
    later()
```

## Chained calls that return Self are followed to the end

Each step of a builder is a use of its own. A subclass that has its own version of a method replaces it for the whole chain.

```toml
select = []

[[ban]]
id = "no-raw"
names = ["a.Query.raw"]
message = "Use `where`."
```

```python
from typing import Self

class Query:
    def where(self, text: str) -> Self:
        return self

    def raw(self, text: str) -> Self:
        return self

class Paged(Query):
    def page(self, number: int) -> Self:
        return self

class Checked(Query):
    def raw(self, text: str) -> Self:
        return self

Paged().where("a").page(2).raw("b")  #! local/no-raw
Paged().raw("a").page(2).raw("b")  #! local/no-raw #! local/no-raw
Checked().where("a").raw("b").raw("c")
```

## Class methods and static methods, through a class, an object and type()

A factory is called in all of these ways. A class of the same shape has nothing to do with it.

```toml
select = []

[[ban]]
id = "no-guess"
names = ["a.Reader.guess", "a.Reader.sniff"]
message = "Name the format."
```

```python
class Reader:
    @classmethod
    def guess(cls, name: str) -> "Reader": ...
    @staticmethod
    def sniff(data: bytes) -> str: ...

class TableReader(Reader):
    @classmethod
    def standard(cls) -> Reader:
        return cls.guess("table")  #! local/no-guess

    def again(self, data: bytes) -> str:
        type(self).guess("table")  #! local/no-guess
        return self.__class__.sniff(data)  #! local/no-guess

class Dog:
    @classmethod
    def sniff(cls, data: bytes) -> str: ...

def pick(kind: type[Reader], reader: TableReader) -> None:
    kind.guess("a")  #! local/no-guess
    reader.sniff(b"")  #! local/no-guess
    Dog.sniff(b"")
```

## A class that replaces the method ends the ban for its own objects

What the new method calls with `super()`, or by naming the class, is still the banned one.

```toml
select = []

[[ban]]
id = "no-start"
names = ["threading.Thread.start"]
message = "Submit it to the pool."
```

```python
import threading

class Quiet(threading.Thread):
    def run(self) -> None: ...

class Counted(threading.Thread):
    started = 0

    def start(self) -> None:
        self.started += 1
        super().start()  #! local/no-start

class Named(Counted):
    def begin(self) -> None:
        self.start()
        threading.Thread.start(self)  #! local/no-start

Quiet().start()  #! local/no-start
Counted().start()
Named().start()
threading.Timer(5, print).start()  #! local/no-start
```

## A class that joins a mixin with the class that has the method

```python
import sqlite3

class Audited:
    def note(self) -> None: ...

class AuditedDb(Audited, sqlite3.Connection):
    def finish(self) -> None:
        self.note()
        self.commit()  #! local/no-commit
```

## A mixin that calls what another class brings

Nothing in `Audited` says where `commit` comes from, so it is only possible. A class with `@final`, or an enum with
members, has no subclass that could bring it.

```python
import sqlite3
from enum import Enum
from typing import Any, final

class Audited:
    def note(self) -> None:
        self.commit()  #! local/no-commit possible
        super().commit()  #! local/no-commit possible
        type(self).commit(self)  #! local/no-commit possible
        if self:
            self.commit()  #! local/no-commit possible
        done = [self.commit() for _ in range(2)]  #! local/no-commit possible
        if hasattr(self, "commit"):
            self.commit()  #! local/no-commit possible
        if hasattr(self, "commit") or hasattr(self, "save"):
            self.commit()  #! local/no-commit possible
        if not hasattr(self, "commit"):
            return
        self.commit()  #! local/no-commit possible

    @classmethod
    def make(cls) -> None:
        cls.commit  #! local/no-commit possible
        if hasattr(cls, "commit"):
            cls.commit  #! local/no-commit possible

    def other(self, one: "Audited") -> None:
        one.commit()
        Audited().commit()
        self.commits()

class AuditedDb(Audited, sqlite3.Connection): ...

class Log:
    def commit(self) -> None: ...

class Named(Log):
    def note(self) -> None:
        self.commit()
        super().commit()
        if hasattr(self, "commit"):
            self.commit()

class Made:
    def __init__(self) -> None:
        self.commit = print

    def note(self) -> None:
        self.commit()

class Partly(Log):
    def rollback(self) -> None:
        super().rollback()
        self.commit = print

class Loose(Any):
    def note(self) -> None:
        if hasattr(self, "save"):
            self.commit()

@final
class Alone:
    def note(self) -> None:
        self.commit()
        super().commit()

class Color(Enum):
    RED = 1

    def note(self) -> None:
        self.commit()
        super().commit()

class Shown(Enum):
    def note(self) -> None:
        self.commit()  #! local/no-commit possible
```

## A mixin whose `self` is also a type variable

`self` stands for the class that joins the mixin, and `Db` for one of its types. In a value that may be either, a method
that no type has may still come from another class, and one that only some types have is possible for that reason. An
operator on `cls` needs a method of its metaclass, which no other class brings. With a type variable as its own type
hint, `self` follows the types of that.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."

[[ban]]
id = "no-add"
names = ["a.Total.__add__"]
message = "Use `sum`."
```

```python
import sqlite3
from typing import TypeVar, final

class Total:
    def __add__(self, other: int) -> int: ...

@final
class Cloud: ...

@final
class Disk: ...

Db = TypeVar("Db", sqlite3.Connection, Cloud)
Store = TypeVar("Store", Disk, Cloud)
One = TypeVar("One", bound=Cloud)

class Audited:
    def note(self, db: Db, store: Store, one: One, own: bool) -> None:
        self.commit()  #! local/no-commit possible
        self + 1  #! local/no-add possible
        some = self if own else db
        some.commit()  #! local/no-commit possible
        none = self if own else store
        none.commit()  #! local/no-commit possible
        none + 1  #! local/no-add possible
        if hasattr(none, "commit"):
            none.commit()  #! local/no-commit possible
        single = self if own else one
        single.commit()  #! local/no-commit possible
        store.commit()

    @classmethod
    def make(cls, db: type[Db], store: type[Store], own: bool) -> None:
        some = cls if own else db
        some.commit  #! local/no-commit possible
        none = cls if own else store
        none.commit  #! local/no-commit possible
        none + 1
        cls + 1

    def typed(self: Db) -> None:
        self.commit()  #! local/no-commit possible

    def typed_without(self: Store) -> None:
        self.commit()

class Log:
    def commit(self) -> None: ...

    def note(self, store: Store, own: bool) -> None:
        (self if own else store).commit()

    @classmethod
    def make(cls, store: type[Store], own: bool) -> None:
        (cls if own else store).commit

@final
class Alone:
    def note(self, db: Db, store: Store, own: bool) -> None:
        (self if own else db).commit()  #! local/no-commit possible
        (self if own else store).commit()
```

## Type parameters with an upper bound, new types and aliases

All of these are ways to give one class another name in a type hint.

```python
import sqlite3
from typing import Annotated, NewType, Optional, TypeAlias

Main = NewType("Main", sqlite3.Connection)
Db: TypeAlias = "sqlite3.Connection | None"
type Store = sqlite3.Connection

class Holder[T: sqlite3.Connection]:
    def __init__(self, value: T) -> None:
        self.value = value

    def end(self) -> None:
        self.value.commit()  #! local/no-commit

def one(db: Main) -> None: db.commit()  #! local/no-commit
def two(db: Db) -> None: db.commit()  #! local/no-commit
def three(db: Store) -> None: db.commit()  #! local/no-commit
def four(db: Optional[Store]) -> None: db.commit()  #! local/no-commit
def five(db: Annotated[sqlite3.Connection, "main"]) -> None: db.commit()  #! local/no-commit
def six[T: str](text: T) -> None: text.commit()
```

## A type variable that stands for one of several classes

Helpers for two kinds of database, or for text and bytes, name both in a type variable. If only some of them have the
banned method, a use is possible. Checks with `isinstance` and `if` leave fewer, and a use is certain when all that are
left have it.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."

[[ban]]
id = "no-upper"
names = ["builtins.str.upper"]
message = "Use `casefold`."

[[ban]]
id = "no-percent"
names = ["builtins.str.__mod__"]
message = "Use an f-string."

[[ban]]
id = "no-add"
names = ["builtins.list.__add__"]
message = "Use `extend`."

[[ban]]
id = "no-equal"
names = ["builtins.object.__eq__"]
message = "Compare a field."
```

```python
import sqlite3
from typing import Any, AnyStr, ParamSpec, TypeVar

from not_installed import Gone

class Cloud:
    def commit(self) -> None: ...
    def upper(self) -> str: ...

class Quiet(sqlite3.Connection):
    def commit(self) -> None: ...

type Either = sqlite3.Connection | Cloud
Db = TypeVar("Db", sqlite3.Connection, Cloud)
Store = TypeVar("Store", bound=sqlite3.Connection | None)
Quoted = TypeVar("Quoted", bound="Later | None")
Fine = TypeVar("Fine", Quiet, Cloud)
Loop = TypeVar("Loop", bound="Loop")
Given = TypeVar("Given", default=sqlite3.Connection)
P = ParamSpec("P")

class Later(sqlite3.Connection): ...

def one(text: AnyStr) -> None: text.upper()  #! local/no-upper possible
def two(db: Db) -> None: db.commit()  #! local/no-commit possible
def three(db: Store) -> None:
    if db:
        db.commit()  #! local/no-commit
def four(db: Quoted) -> None: db.commit()  #! local/no-commit possible
def five[T: (sqlite3.Connection, Cloud)](db: T) -> None: db.commit()  #! local/no-commit possible
def six[T: Either](db: T) -> None: db.commit()  #! local/no-commit possible
def seven(db: Db | None, given: Db | sqlite3.Cursor) -> None:
    if db is not None:
        db.commit()  #! local/no-commit possible
    given.commit()  #! local/no-commit possible
def eight(kind: type[Db], db: Db) -> None: kind.commit(db)  #! local/no-commit possible
def nine[T: (str, bytes)](text: T) -> None: print(text % 1)  #! local/no-percent possible
def ten[T: type[sqlite3.Connection] | type[Cloud]](kind: T) -> None: print(kind.commit)  #! local/no-commit possible

def narrowed(db: Db, text: AnyStr) -> None:
    if isinstance(db, Cloud):
        db.commit()
    else:
        db.commit()  #! local/no-commit
    if isinstance(text, str):
        text.upper()  #! local/no-upper
        return
    text.upper()

def left[T: (sqlite3.Connection, str, None)](given: T, either: T | AnyStr) -> None:
    if not isinstance(given, sqlite3.Connection):
        given.commit()
    elif given:
        given.commit()  #! local/no-commit
    either.commit()  #! local/no-commit possible
    either.upper()  #! local/no-upper possible

def missing[T: (sqlite3.Connection, Gone)](db: T) -> None:
    db.commit()  #! local/no-commit possible
    if not isinstance(db, sqlite3.Connection):
        db.commit()  #! local/no-commit possible

def same(text: AnyStr, other: AnyStr, db: Db) -> None:
    print(text == other)
    print(db == other)  #! local/no-equal

def anything[T: Any](given: T) -> None:
    print(given == 1)  #! local/no-equal possible
    given.commit()  #! local/no-commit possible

def added[T: (list[int], list[str])](items: T, more: T) -> None:
    items += more
    print(items + more)  #! local/no-add

def fine(db: Fine, loop: Loop, given: Given, *args: P.args, **kwargs: P.kwargs) -> None:
    db.commit()
    loop.commit()
    given.commit()
    args.commit()
```

## A check on a tag leaves fewer types of a type variable than anyone can tell

Each class has a field that says which one it is, or a value is compared with a constant. Then a use is only possible,
as it is for what a class makes that a type variable stands for.

```toml
select = []

[[ban]]
id = "go"
names = ["a.Dog.go"]
message = "Use `walk`."

[[ban]]
id = "go-if-sure"
names = ["a.Dog.go"]
unknown = "ignore"
message = "Use `walk`."

[[ban]]
id = "any-go"
names = ["a.Dog.go", "a.Cat.go"]
unknown = "ignore"
message = "Use `walk`."

[[ban]]
id = "cat"
names = ["a.Cat.go"]
message = "Use `walk`."

[[ban]]
id = "add"
names = ["builtins.str.__add__"]
message = "Use an f-string."
```

```python
from typing import Literal, TypeVar

class Dog:
    kind: Literal["dog"]
    def go(self) -> None: ...

class Cat:
    kind: Literal["cat"]
    def go(self) -> None: ...

class Bird:
    def go(self) -> None: ...

class Puppy(Dog): ...

class Wolf(Dog):
    def go(self) -> None: ...

T = TypeVar("T", Dog, Cat)
Size = TypeVar("Size", bound=str | int)
Pet = TypeVar("Pet", bound=Dog | Cat)

def early(x: T) -> T:
    if x.kind == "dog":
        x.go()  #! local/go possible #! local/cat possible #! local/any-go #! local/any-go
        return x
    x.go()  #! local/go possible #! local/cat possible #! local/any-go #! local/any-go
    return x

def compared(x: Size) -> None:
    if x == 0:
        print(x + x)  #! local/add possible
    match x:
        case 1 | 2:
            print(x + x)  #! local/add possible
        case str():
            print(x + x)  #! local/add
    if x in (1, 2):
        print(x + x)  #! local/add possible

def make(kind: type[Pet]) -> Pet:
    if issubclass(kind, Dog):
        return kind()
    kind().go()  #! local/go possible #! local/cat possible #! local/any-go #! local/any-go
    thing = kind()
    thing.go()  #! local/go possible #! local/cat possible #! local/any-go #! local/any-go
    return thing

class Shop[P: (Dog, Cat)]:
    kind: type[P]

    def open(self) -> None:
        self.kind().go()  #! local/go possible #! local/cat possible #! local/any-go #! local/any-go

def beside(x: T | Bird, y: T | Dog) -> None:
    x.go()  #! local/go possible #! local/cat possible
    y.go()  #! local/go #! local/go-if-sure #! local/any-go #! local/cat possible

def replaced[W: (Wolf, Dog)](x: W) -> None:
    if x:
        x.go()  #! local/go possible

def mixed(y: type[T] | Dog) -> None:
    y.go()  #! local/go #! local/go-if-sure #! local/any-go #! local/cat possible

def same[P: (Dog, Puppy), Q: Dog](x: P, y: Q) -> None:
    x.go()  #! local/go #! local/go-if-sure #! local/any-go
    y.go()  #! local/go #! local/go-if-sure #! local/any-go
```

## A class that a type variable stands for is only possible

Factories take a class, such as `type[T]`, and pick another way for one of them. Nothing says for sure which classes
a check leaves, so a use is only possible unless every type has the banned method.

```toml
select = []

[[ban]]
id = "no-create"
names = ["a.Local.create"]
message = "Use `open_local`."

[[ban]]
id = "no-create-if-sure"
names = ["a.Local.create"]
unknown = "ignore"
message = "Use `open_local`."

[[ban]]
id = "no-close"
names = ["a.Local.close", "a.Remote.close"]
unknown = "ignore"
message = "Use `with`."

[[ban]]
id = "no-save"
names = ["a.Local.save"]
message = "Use `store`."
```

```python
class Local:
    @classmethod
    def create(cls) -> None: ...
    @classmethod
    def close(cls) -> None: ...
    def save(self) -> None: ...

class Remote:
    @classmethod
    def create(cls) -> None: ...
    @classmethod
    def close(cls) -> None: ...
    def save(self) -> None: ...

class Third:
    @classmethod
    def create(cls) -> None: ...

class Near(Local): ...

class Own(Local):
    @classmethod
    def create(cls) -> None: ...

def asked[T: (Local, Remote)](kind: type[T]) -> None:
    kind.create()  #! local/no-create possible "`a.Local.create`, which is banned: not every type that it may be has it"
    kind.close()  #! local/no-close #! local/no-close
    if issubclass(kind, Remote):
        kind.create()  #! local/no-create possible
    if issubclass(kind, Local):
        kind.create()  #! local/no-create #! local/no-create-if-sure
    if kind is Local:
        kind.create()  #! local/no-create #! local/no-create-if-sure

def one[T: Local, U: (Local, Near)](kind: type[T], other: type[U], given: T | type[T]) -> None:
    kind.create()  #! local/no-create #! local/no-create-if-sure
    other.create()  #! local/no-create #! local/no-create-if-sure
    given.create()  #! local/no-create #! local/no-create-if-sure

def replaced[T: (Local, Near)](kind: type[T]) -> None:
    if issubclass(kind, Own):
        kind.create()

def left[T: (Local, Remote, Third)](given: T) -> None:
    if isinstance(given, Local):
        type(given).create()  #! local/no-create #! local/no-create-if-sure
        return
    given.create()
    type(given).create()  #! local/no-create possible
    given.__class__.create()  #! local/no-create possible
    kind = type(given)
    kind.create()  #! local/no-create possible

def maybe[T: Local | Remote | None](given: T) -> None:
    if given is None or isinstance(given, Local):
        return
    type(given).create()  #! local/no-create possible

def either[T: (Local, Remote)](given: T | type[T]) -> None:
    if isinstance(given, Remote):
        given.save()  #! local/no-save possible
    if isinstance(given, type) and issubclass(given, Remote):
        given.create()  #! local/no-create possible
    if isinstance(given, type):
        given.create()  #! local/no-create possible
    given.close()  #! local/no-close #! local/no-close

def others[T: (Remote, Third)](kind: type[T]) -> None:
    kind.create()

def named[T: type[Local] | type[Remote]](kind: T) -> None:
    if issubclass(kind, Remote):
        kind.create()
    else:
        kind.create()  #! local/no-create #! local/no-create-if-sure

class Shop[T: (Local, Remote)]:
    kind: type[T]

    def open(self) -> None:
        self.kind.create()  #! local/no-create possible
```

## Two bans on a class that may be of a type nobody knows

A factory takes the class of the project or one from a package that is not installed. What one ban says about the
known class doesn't silence the other.

```toml
select = []

[[ban]]
id = "local"
names = ["a.Local.create"]
unknown = "ignore"
message = "Use `open_local`."

[[ban]]
id = "remote"
names = ["a.Remote.create"]
unknown = "report"
message = "Use `open_remote`."

[[ban]]
id = "repr"
names = ["builtins.object.__repr__"]
message = "Use `describe`."
```

```python
from collections.abc import Callable
from typing import Any

from gone import Gone

class Local:
    @classmethod
    def create(cls) -> None: ...

class Remote:
    @classmethod
    def create(cls) -> None: ...

def known[T: Local](kind: type[T]) -> None:
    kind.create()  #! local/local

def mixed[T: (Local, Gone)](kind: type[T], given: T) -> None:
    kind.create()  #! local/remote possible
    given.create()  #! local/remote possible
    if given:
        type(given).create()  #! local/remote possible

def shown[T: (Callable[..., Any], Local)](given: T) -> None:
    given.__repr__()  #! local/repr
```

## A type variable bound to a class, or to a class whose parent is not installed

A registry takes the classes themselves. An operator on a class uses its metaclass, and `type(kind)` is one, so neither
uses a method of the class. When nobody knows the parent of a class, it may have any method.

```toml
select = []

[[ban]]
id = "equal"
names = ["a.Model.__eq__"]
message = "Compare the keys."

[[ban]]
id = "save"
names = ["a.Model.save", "a.Model.__call__"]
message = "Use `store`."

[[ban]]
id = "commit"
names = ["a.Other.commit"]
unknown = "report"
message = "Use `with db:`."

[[ban]]
id = "commit-of-fake"
names = ["a.Fake.commit"]
message = "Use `with db:`."

[[ban]]
id = "object"
names = ["builtins.object.__eq__"]
message = "Compare a field."

[[ban]]
id = "meta"
names = ["a.Meta.__eq__"]
message = "Use `is`."
```

```python
from typing import TypeVar

from cloudlib import Connection

class Model:
    def __eq__(self, other: object) -> bool: ...
    def __call__(self) -> None: ...
    def save(self) -> None: ...

class User(Model): ...

class Meta(type):
    def __eq__(cls, other: object) -> bool: ...

class Made(metaclass=Meta): ...

class Other:
    def commit(self) -> None: ...

class Mine(Connection): ...

class Fake:
    def commit(self) -> None: ...

class Plain: ...

M = TypeVar("M", bound=type[Model])

def register(cls: M) -> M:
    if cls == User:
        cls.save(User())  #! local/save
    type(cls).__call__(cls)
    print(type(cls).save)
    return cls

def one[T: type[str]](cls: T) -> None: print(cls == str)
def two[T: (type[Model], type[User])](cls: T) -> None: print(cls == User)  #! local/object
def three[T: Model](cls: T | type[T]) -> None:
    if isinstance(cls, type):
        print(cls == User)  #! local/object
def four(first: type[Model] | type[Plain], given: Model | type[Model]) -> None:
    print(first == User)  #! local/object
    print(given == 1)  #! local/equal
def five[T: Made](given: T | type[T]) -> None: print(type(given) == Made)  #! local/meta #! local/object

def mixed[T: (Mine, Fake)](db: T) -> None:
    db.commit()  #! local/commit possible #! local/commit-of-fake possible
    if isinstance(db, Fake):
        db.commit()  #! local/commit-of-fake
def bound[T: Mine | Fake](db: T) -> None: db.commit()  #! local/commit possible #! local/commit-of-fake possible
def maybe[T: (Mine, Fake)](db: T | None) -> None:
    if db:
        db.commit()  #! local/commit possible #! local/commit-of-fake possible
def only[T: Mine](db: T) -> None: db.commit()  #! local/commit possible #! local/commit-of-fake possible
def beside[T: (Mine, Model)](given: T) -> None: print(given == 1)  #! local/object possible #! local/equal possible #! local/meta possible
```

## A type variable for classes that assign to an attribute they inherit

Two apps turn on a setting of their base class in `__init__`. Reading it is a use of the setting, whichever app it is.
A check may name a parent of the types, or leave a union of them.

```toml
select = []

[[ban]]
id = "debug"
names = ["a.Base.debug"]
message = "Use `log_level`."

[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."
```

```python
import sqlite3
from typing import TypeVar

class Base:
    debug: bool = False

class App(Base):
    def __init__(self) -> None: self.debug = True  #! local/debug

class Tool(Base):
    def __init__(self) -> None: self.debug = True  #! local/debug

class Other:
    debug = True

class Quiet(sqlite3.Connection):
    def commit(self) -> None: ...

class Loud(sqlite3.Connection): ...

class Cloud:
    def commit(self) -> None: ...

Db = TypeVar("Db", sqlite3.Connection, Cloud)
Silent = TypeVar("Silent", Quiet, None)

def plain(x: App | Tool) -> None: print(x.debug)  #! local/debug
def every[T: (App, Tool)](x: T) -> None: print(x.debug)  #! local/debug
def some[T: (App, Other)](x: T) -> None: print(x.debug)  #! local/debug possible
def none[T: (Other, None)](x: T) -> None: print(x.debug)
def maybe[T: App | None](x: T) -> None:
    if x:
        print(x.debug)  #! local/debug

def silent(db: Silent) -> None:
    if isinstance(db, sqlite3.Connection):
        db.commit()

def parent[T: (Quiet, Loud, None)](db: T) -> None:
    if isinstance(db, sqlite3.Connection):
        db.commit()  #! local/commit possible

def child[T: sqlite3.Connection](db: T) -> None:
    if isinstance(db, Quiet):
        db.commit()
    elif isinstance(db, Loud):
        db.commit()  #! local/commit

def beside(db: Db | None) -> None:
    if isinstance(db, (sqlite3.Connection, Cloud)):
        db.commit()  #! local/commit possible

def both[T: Quiet](db: T | Cloud) -> None:
    if isinstance(db, sqlite3.Connection):
        db.commit()  #! local/commit possible
```

## A result behind a decorator depends on the types of the decorator

`functools.cache` and a decorator with a `ParamSpec` keep the type. One without type hints hides it.

```python
import sqlite3
from collections.abc import Callable
from functools import cache

def timed[**P, R](work: Callable[P, R]) -> Callable[P, R]: ...
def traced(work): ...

@cache
def main() -> sqlite3.Connection: ...
@timed
def spare() -> sqlite3.Connection: ...
@traced
def lost() -> sqlite3.Connection: ...
@timed
def number() -> int: ...

main().commit()  #! local/no-commit
spare().commit()  #! local/no-commit
lost().commit()  #! local/no-commit possible
number().bit_length()
```

## A property and a cached property, read and assigned

A property looks like a plain attribute where it is used. The property of another class with the same name is not it.

```toml
select = []

[[ban]]
id = "no-size"
names = ["a.Image.size", "a.Image.pixels"]
message = "Use `shape`."
```

```python
from functools import cached_property

class Image:
    @property
    def size(self) -> int: ...
    @cached_property
    def pixels(self) -> bytes: ...

class Photo(Image):
    def area(self) -> int:
        return self.size * len(self.pixels)  #! local/no-size #! local/no-size

class Font:
    @property
    def size(self) -> int: ...

def show(photo: Photo, font: Font) -> str:
    return f"{photo.size} {font.size}"  #! local/no-size
```

## The members of an enum lead to its methods

Members come from the class, from a loop over it, from a lookup by value and from a comparison.

```toml
select = []

[[ban]]
id = "no-label"
names = ["a.Season.label"]
message = "Translate it."
```

```python
from enum import Enum

class Season(Enum):
    WET = "wet"
    DRY = "dry"

    def label(self) -> str:
        return self.value.title()

class Tide(Enum):
    LOW = 1

    def label(self) -> str: ...

names = [season.label() for season in Season]  #! local/no-label
Season("wet").label()  #! local/no-label
Season["DRY"].label()  #! local/no-label
Tide.LOW.label()

def tell(season: Season) -> str:
    return "rain" if season is Season.WET else season.label()  #! local/no-label
```

## Percent formatting on every kind of string, and not on numbers

Old code formats with `%` on literals, on strings joined over several lines and on results of calls.

```toml
select = []

[[ban]]
id = "no-percent"
names = ["builtins.str.__mod__"]
unknown = "ignore"
message = "Use an f-string."
```

```python
import time

WIDTH = 5

def report(name: str, count: int, rows) -> str:
    text = ("%s has "  #! local/no-percent
            "%d rows") % (name, count)
    text += ", ".join(["%s"] * count) % tuple(rows)  #! local/no-percent
    text += time.strftime("%H:%M %%s") % name  #! local/no-percent
    data = b"%d" % count
    if count % WIDTH == 0 or rows % 2:
        text += str(len(data) % 3)
    return text
```

## Reading and writing a key are two methods

A ban on assigning by key leaves reading alone. A target of `for`, of an unpacking and of `+=` is an assignment too.

```toml
select = []

[[ban]]
id = "no-set-item"
names = ["builtins.dict.__setitem__"]
unknown = "ignore"
message = "Make a new dictionary."
```

```python
from collections import OrderedDict

def fill(prices: dict[str, int], order: OrderedDict[str, int], sizes: list[int]) -> int:
    prices["pear"] = 3  #! local/no-set-item
    prices["pear"] += 1  #! local/no-set-item
    prices["fig"], sizes[0] = 4, 5  #! local/no-set-item
    for prices["last"] in range(3):  #! local/no-set-item
        pass
    order.move_to_end("fig")
    del prices["fig"]
    copy: dict[str, int] = {**prices, "plum": 1}
    return copy["plum"] + sizes[0] + prices["pear"]
```

## A with statement around one of several things

`with db:` ends the transaction but does not close the connection, which surprises people.

```toml
select = []

[[ban]]
id = "no-with-connection"
names = ["sqlite3.Connection.__enter__"]
message = "Use `closing(...)` too."
```

```python
import sqlite3
from contextlib import closing

def copy(db: sqlite3.Connection, spare: sqlite3.Connection | None) -> None:
    with (
        open("log.txt") as log,
        db as same,  #! local/no-with-connection
    ):
        log.write(str(same.total_changes))
    with closing(db) as same:
        same.total_changes
    with spare or db:  #! local/no-with-connection
        pass
```

## Objects of another file, through a re-export and an import for types only

A package gives its class a new name, a second file imports it only for the hints, and a third holds a shared object.

```toml
select = []

[[ban]]
id = "no-save"
names = ["shop.store.Store.save"]
unknown = "ignore"
message = "Use the queue."
```

```python shop/store.py
class Store:
    def save(self) -> "Store": ...

current = Store()
by_name: dict[str, Store] = {}
```

```python shop/__init__.py
from .store import Store as Shelf, current
```

```python shop/basket.py
class Basket:
    def save(self) -> None: ...
```

```python app/page.py
from __future__ import annotations
from typing import TYPE_CHECKING
import shop
from shop.basket import Basket
from shop.store import by_name
if TYPE_CHECKING:
    from shop.store import Store

shop.Shelf().save()  #! local/no-save
shop.current.save()  #! local/no-save
by_name["a"].save()  #! local/no-save

def render(store: Store, basket: Basket) -> None:
    store.save().save()  #! local/no-save #! local/no-save
    basket.save()
```

## The result of a regular expression, and other classes that can't have subclasses

`re.Match`, `re.Pattern`, `ContextVar` and the entries of `os.scandir` are generic and final. They come from calls, loops and
annotations.

```toml
select = []

[[ban]]
id = "no-group"
names = ["re.Match.group", "re.Match.__getitem__", "re.Pattern.sub", "contextvars.ContextVar.set", "os.DirEntry.is_dir"]
unknown = "ignore"
message = "Use the parser."
```

```python
import os
import re
from contextvars import ContextVar

LINE = re.compile(r"(\w+)=(\w+)")
user: ContextVar[str] = ContextVar("user")

class Team:
    def group(self) -> str: ...
    def set(self, name: str) -> None: ...

def key(text: str, team: Team) -> str:
    found = LINE.match(text)
    if found is None:
        return team.group()
    user.set(found["name"])  #! local/no-group #! local/no-group
    team.set(user.get())
    return found.group(1) + LINE.sub("", text)  #! local/no-group #! local/no-group

def either(value: re.Match[str] | Team | None) -> str:
    return value.group() if value else ""  #! local/no-group

words = [found.group() for found in LINE.finditer("a=1 b=2")]  #! local/no-group
folders = [entry for entry in os.scandir(".") if entry.is_dir()]  #! local/no-group
```

## A final generic class of the project itself

Its attributes, properties and operators count too, and so does a class method called on `Box[int]`.

```toml
select = []

[[ban]]
id = "no-box"
names = ["a.Box.value", "a.Box.empty", "a.Box.full", "a.Box.__add__"]
message = "Use `Crate`."
```

```python
from typing import final

@final
class Box[T]:
    def __init__(self, value: T) -> None:
        self.value = value

    @classmethod
    def empty(cls) -> "Box[T]": ...
    @property
    def full(self) -> bool: ...
    def __add__(self, other: "Box[T]") -> "Box[T]": ...
    def shake(self) -> None: ...

@final
class Crate[T]:
    value: T
    @classmethod
    def empty(cls) -> "Crate[T]": ...

def pack(box: Box[int], crate: Crate[int]) -> None:
    box.value = 3  #! local/no-box
    print(box.full, crate.value)  #! local/no-box
    (box + box).shake()  #! local/no-box
    Box.empty()  #! local/no-box
    Box[int].empty()  #! local/no-box
    Crate[int].empty()
```

## A class method of a class with its types in brackets

`dict[str, int].fromkeys` is the same method as `dict.fromkeys`.

```toml
select = []

[[ban]]
id = "no-fromkeys"
names = ["builtins.dict.fromkeys"]
message = "Use a comprehension."
```

```python
from collections import OrderedDict

names = ["ann", "bob"]
dict[str, int].fromkeys(names)  #! local/no-fromkeys
OrderedDict[str, int].fromkeys(names)
list[str].copy(names)
```

## A type alias that holds a union

Settings and results often have such an alias. A part of it may be another alias, or from a package that is not installed.

```python
import sqlite3
from missing_package import Remote

type MaybeDb = sqlite3.Connection | None
type Store = MaybeDb | str
type Kind = type[sqlite3.Connection] | None
type Elsewhere = Remote | None
type Json = dict[str, Json] | list[Json] | str | None

def close(db: MaybeDb, stores: list[Store], kind: Kind, value: Json) -> None:
    db.commit()  #! local/no-commit
    for store in stores:
        store.commit()  #! local/no-commit
    print(kind.commit)  #! local/no-commit
    value.commit()

def send(remote: Elsewhere) -> None:
    remote.commit()  #! local/no-commit possible
```

## A value that is worked out from itself

A loop builds up a dictionary from what is already in it. Nothing says what its values are.

```python
def collect(parts) -> None:
    tables = {}
    for name, part in parts:
        if name not in tables:
            tables[name] = part
        else:
            tables[name] = tables[name].commit()  #! local/no-commit possible

def count(words: list[str]) -> None:
    total = 0
    for word in words:
        total = total + len(word)
    total.commit()
```

## The setter of a banned property is part of its definition

The class can't do without it. In a subclass, the property is named through its class, and that is a use.

```toml
select = []

[[ban]]
id = "no-area"
names = ["a.Shape.area"]
message = "Use `measure`."
```

```python
class Shape:
    @property
    def area(self) -> int: ...
    @area.setter
    def area(self, value: int) -> None: ...
    @area.deleter
    def area(self) -> None: ...

class Square(Shape):
    @Shape.area.setter  #! local/no-area
    def area(self, value: int) -> None: ...

def grow(shape: Shape) -> None:
    shape.area = 2  #! local/no-area
```

## A module has no methods of a class

Not even one that is not installed, or after `hasattr`. What comes out of a module, or may be something else, can still have them.

```toml
select = []

[[ban]]
id = "no-close"
names = ["socket.socket.close", "subprocess.Popen.stdout"]
message = "Use `with`."
```

```python
import sys
import charts
import plots as p
from charts import window
try:
    import maybe
except ImportError:
    maybe = None

if hasattr(sys, "frozen"):
    print("frozen", file=sys.stdout)
charts.close()
p.close()
window.close()  #! local/no-close possible
maybe.close()  #! local/no-close possible
charts.figure().close()  #! local/no-close possible
def end(charts): charts.close()  #! local/no-close possible
```

## An object with the type `object` after hasattr

`hasattr` makes the call right for a type checker, and says nothing about the class. A class that says more is taken at its word.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."
```

```python
class Repo: ...

def save(thing: object, maybe: object | None, repo: Repo) -> None:
    if hasattr(thing, "commit"):
        thing.commit()  #! local/no-commit possible
    if not isinstance(thing, str) and hasattr(thing, "commit"):
        thing.commit()  #! local/no-commit possible
    if hasattr(maybe, "commit"):
        maybe.commit()  #! local/no-commit possible
    if hasattr(repo, "commit"):
        repo.commit()
```

## An object typed as a Protocol

It may be of any class that fits the Protocol, so also of the one with the banned method. A Protocol that asks for something else
rules that class out.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."
```

```python app/stores.py
from typing import Protocol

class Store(Protocol):
    def commit(self) -> None: ...

class Undoing(Store, Protocol):
    def rollback(self) -> None: ...

class Pushing(Store, Protocol):
    def push(self) -> None: ...

class Git(Protocol):
    def commit(self, message: str) -> str: ...

class Waiting(Protocol):
    async def commit(self) -> None: ...

class Memory:
    def commit(self) -> None: ...

class Fake(Store):
    def commit(self) -> None: ...
```

```python
import sqlite3
from app.stores import Fake, Git, Memory, Pushing, Store, Undoing, Waiting

def save(db: Store, maybe: Store | None, undoing: Undoing, several: list[Store]) -> None:
    db.commit()  #! local/no-commit possible "`sqlite3.Connection.commit`, which is banned: its class fits the Protocol"
    if maybe is not None:
        maybe.commit()  #! local/no-commit possible
    undoing.commit()  #! local/no-commit possible
    for each in several:
        each.commit()  #! local/no-commit possible

async def leave(pushing: Pushing, git: Git, waiting: Waiting, memory: Memory, fake: Fake) -> None:
    pushing.commit()
    git.commit("first")
    await waiting.commit()
    memory.commit()
    fake.commit()

save(sqlite3.connect("app.db"), None, sqlite3.connect("app.db"), [])
```

## An object typed as a Protocol, after a test for a class

What the test rules out is not what the object is, and neither is what inherits from that.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["app.db.Connection.commit"]
message = "Use `with db:`."

[[ban]]
id = "no-count"
names = ["builtins.list.count"]
message = "Use `Counter`."
```

```python app/db.py
class Base: ...

class Connection(Base):
    def commit(self) -> None: ...

class Pooled(Connection): ...
```

```python
from typing import Protocol
from app.db import Base, Connection, Pooled

class Store(Protocol):
    def commit(self) -> None: ...

class Counts(Protocol):
    def count(self, value: object, /) -> int: ...

def early(db: Store) -> None:
    if isinstance(db, Connection):
        return
    db.commit()

def branches(db: Store) -> None:
    if isinstance(db, Connection):
        db.commit()  #! local/no-commit "`app.db.Connection.commit` is banned"
    else:
        db.commit()

def negated(db: Store | None) -> None:
    if db and not isinstance(db, (Connection, str)):
        db.commit()

def matched(db: Store) -> None:
    match db:
        case Base():
            pass
        case _:
            db.commit()

def another_class(db: Store) -> None:
    if not isinstance(db, Pooled):
        db.commit()  #! local/no-commit possible
    if db:
        db.commit()  #! local/no-commit possible
    if not isinstance(db, str):
        db.commit()  #! local/no-commit possible

def generic(names: Counts) -> int:
    if isinstance(names, list):
        return 0
    return names.count("a")

def generic_too(names: Counts) -> int:
    return names.count("a")  #! local/no-count possible
```

## A type variable that may stand for a Protocol

The banned class may be behind the Protocol, so a use is possible, also when another type has a `commit` of its own.
Code for another version of Python follows the same rules.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with db:`."
```

```python
import sqlite3
import sys
from typing import Literal, Protocol

class Store(Protocol):
    def commit(self) -> None: ...

class Git(Protocol):
    def commit(self, message: str) -> str: ...

class Holds[T](Protocol):
    def commit(self) -> None: ...

class Cloud:
    def commit(self) -> None: ...

def bound[T: Store](db: T) -> None:
    db.commit()  #! local/no-commit possible "fits the Protocol"
    if isinstance(db, sqlite3.Connection):
        db.commit()  #! local/no-commit
        return
    db.commit()

def several[T: (Store, Cloud)](db: T) -> None: db.commit()  #! local/no-commit possible "fits the Protocol"
def beside[T: (Store, sqlite3.Connection)](db: T) -> None: db.commit()  #! local/no-commit possible "not every type"
def other[T: (Git, Cloud)](db: T) -> None: db.commit("first")
def union[T: (sqlite3.Connection, Cloud)](db: T | Store) -> None: db.commit()  #! local/no-commit possible

def old(db: Store, git: Git) -> None:
    if sys.version_info < (3, 0):
        db.commit()  #! local/no-commit possible "fits the Protocol"
        git.commit("first")
        if not isinstance(db, sqlite3.Connection):
            db.commit()

def bracket_in_text(db: Holds[Literal["["]], other: Holds[Literal["]"]]) -> None:
    if not isinstance(db, sqlite3.Connection):
        db.commit()
    if not isinstance(other, sqlite3.Connection):
        other.commit()
```

## An object typed as a Protocol that `float` fits

As a type hint, `float` also stands for `int`.

```toml
select = []

[[ban]]
id = "no-hex"
names = ["builtins.float.hex", "builtins.complex.conjugate"]
message = "Use `format`."
```

```python
from typing import Protocol

class Hex(Protocol):
    def hex(self) -> str: ...

class Conjugate(Protocol):
    def conjugate(self) -> complex: ...

def show(value: Hex, other: Conjugate) -> None:
    value.hex()  #! local/no-hex possible
    other.conjugate()  #! local/no-hex possible
```

## An object typed as a Protocol, when objects of no known type are left out

The same setting is for both.

```toml
select = []

[[ban]]
id = "no-commit"
names = ["sqlite3.Connection.commit"]
unknown = "ignore"
message = "Use `with db:`."
```

```python
from typing import Protocol

class Store(Protocol):
    def commit(self) -> None: ...

def save(db: Store, thing) -> None:
    db.commit()
    thing.commit()
```

## A subclass of a named tuple that calls `super().__new__`

A class that inherits from a named tuple often checks its values in `__new__`. The method it calls is that of `tuple`.

```toml
select = []

[[ban]]
id = "no-new"
names = ["builtins.tuple.__new__"]
message = "Check the values in a function that makes the tuple."
```

```python
from collections import namedtuple
from typing import NamedTuple


class Pair(NamedTuple):
    low: int
    high: int


class Range(Pair):
    def __new__(cls, low, high):
        return super().__new__(cls, low, high)  #! local/no-new


class Step(namedtuple("Step", "size")):
    def __new__(cls, size):
        return super().__new__(cls, size)  #! local/no-new


class Other(dict):
    def __new__(cls, size):
        return super().__new__(cls)
```
