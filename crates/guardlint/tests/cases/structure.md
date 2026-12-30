# Structure

```toml
select = ["structure/max-instance-attributes"]

[rules."structure/max-instance-attributes"]
max = 3
```

## A window that keeps every widget as an attribute

All methods count, not only `__init__`, and the finding is on the name of the class.

```python
class Window:  #! structure/max-instance-attributes "`Window` has 5 attributes, and the limit is 3"
    def __init__(self, parent: object) -> None:
        self.parent = parent
        self._build()

    def _build(self) -> None:
        self.ok = self.cancel = "button"
        self.ok = "other button"

    def show(self) -> None:
        self.x, (self.y, _) = 1, (2, 3)
        self.parent.shown = True
        self.ok.title().size = 4
```

## Attributes that are only declared in the body of a plain class

Without a decorator, names in the body belong to the class, with an annotation or without.

```python
class Theme:
    name: str = "plain"
    dark: bool
    font = "sans"
    size = 12

    def __init__(self) -> None:
        self.name = "mine"
        self.zoom = self.angle = 1
```

## Slots without a method that sets them

`__slots__` alone does not count. What the methods set does, however the slots are written.

```python
class Pair:
    __slots__ = ("left", "right", "above", "below")

    def __init__(self) -> None:
        self.left = self.right = 1


class Square(Pair):  #! structure/max-instance-attributes "`Square` has 4 attributes"
    __slots__ = ["a", "b", "c", "d"]

    def __init__(self) -> None:
        self.a, self.b, *self.c = 1, 2, 3
        self.d = 4
```

## A data class whose methods add more attributes

A field and an attribute with the same name count once.

```python
from dataclasses import dataclass, field


@dataclass(slots=True, kw_only=True)
class Trip:
    start: str
    end: str = field(default="home")
    stops: list[str] = field(default_factory=list)

    def __post_init__(self) -> None:
        self.end = self.end.strip()


@dataclass
class Ride:  #! structure/max-instance-attributes "`Ride` has 4 attributes"
    start: str
    end: str
    price: float

    def __post_init__(self) -> None:
        self.end = self.end.strip()
        self.length = 1
```

## What a parent holds does not count for its children

```python
from dataclasses import dataclass


@dataclass
class Animal:
    name: str
    age: int
    legs: int


@dataclass
class Dog(Animal):
    owner: str
    breed: str
```

## What is no field in a data class

Constants of the class, arguments that are not kept, plain names, methods and nested classes are no attributes of the object.

```python
import dataclasses
import typing as t


@dataclasses.dataclass(frozen=True)
class Plan:
    name: str
    days: int
    price: float
    limits: t.ClassVar[dict[str, int]] = {}
    seed: dataclasses.InitVar[int | None] = None
    unit = "day"

    class Kind:
        pass

    @property
    def total(self) -> float:
        return self.price * self.days
```

## Setting attributes on the class

Counters and registries on the class belong to the class.

```python
class Registry:
    @classmethod
    def reset(cls) -> None:
        cls.names = cls.ages = cls.jobs = cls.notes = ()

    @staticmethod
    def fill(other) -> None:
        other.a = other.b = other.c = other.d = 1

    def __init_subclass__(cls) -> None:
        cls.e = cls.f = cls.g = cls.h = 1
```

## Counting up and annotating what was set already

```python
class Meter:
    def __init__(self) -> None:
        self.low: int = 0
        self.high: int = 9
        self.now = 0

    def step(self) -> None:
        self.now += 1
        self.low -= 1
        for self.now in range(3):
            self.high: int = self.now
```

## A class made inside a method has its own attributes

```python
class Factory:
    def __init__(self) -> None:
        self.name = "f"
        self.count = 0

    def make(self) -> type:
        class Part:  #! structure/max-instance-attributes "`Part` has 4 attributes"
            def __init__(self) -> None:
                self.a = self.b = self.c = self.d = 1

        return Part
```

## A data class with its decorator on another line

The finding is on the line with the name, not on the first decorator.

```python
import functools
from dataclasses import dataclass


@functools.total_ordering
@dataclass(
    frozen=True,
)
class Score:  #! structure/max-instance-attributes
    wins: int
    losses: int
    draws: int
    team: str
```

## A long module without a line break at its end

The last line counts too, and the finding is on the first line.

```toml
select = ["structure/max-file-lines"]

[rules."structure/max-file-lines"]
max = 4
```

```python long.py
"""Numbers."""  #! structure/max-file-lines "has 5 lines, and the limit is 4"

ONE = 1
# The next one
TWO = 2
```

```python short.py
ONE = 1

TWO = 2
THREE = 3
```

## Long tables and texts count as code

With `count = "code"`, each line of a table or a text that is used counts, but not the comments between its rows.

```toml
select = ["structure/max-file-lines"]

[rules."structure/max-file-lines"]
max = 6
count = "code"
```

```python table.py
PRICES = {  #! structure/max-file-lines "has 7 lines of code, and the limit is 6"
    # Fruit
    "apple": 1,

    # Bread
    "roll": 2,
}
QUERY = f"""
    price of {PRICES["apple"]}
"""
```

```python prose.py
"""Explains a lot.

In many lines.
"""

# Why
# this is here


def stay() -> int:
    """Waits.

    Then goes on.
    """
    a = 1; b = 2  # two on a line
    return a + \
        b
```

## A property and the attribute behind it

They hold one value, so they count once. A property that only gives a value does not count at all.

```python
class Lens:
    def __init__(self) -> None:
        self.zoom = 1
        self.angle = 0

    @property
    def zoom(self) -> int:
        return self._zoom

    @zoom.setter
    def zoom(self, value: int) -> None:
        self._zoom = value

    @property
    def angle(self) -> int:
        return self._angle

    @angle.setter
    def angle(self, value: int) -> None:
        self._angle = value

    @property
    def double(self) -> int:
        return 2 * self._zoom


class Mirror:  #! structure/max-instance-attributes "`Mirror` has 4 attributes"
    def __init__(self) -> None:
        self.tilt = 1
        self.width = self.height = self.depth = 1

    @property
    def tilt(self) -> int:
        return self._tilt

    @tilt.setter
    def tilt(self, value: int) -> None:
        self._tilt = value
```

## A named tuple with many fields

The fields of a `NamedTuple` are attributes. The keys of a `TypedDict` are not.

```python
import typing
from typing import NamedTuple, TypedDict


class Parcel(NamedTuple):  #! structure/max-instance-attributes "`Parcel` has 4 attributes"
    sender: str
    receiver: str
    weight: float
    price: float = 1.0


class Letter(typing.NamedTuple):
    sender: str
    receiver: str
    stamp: str

    @property
    def is_free(self) -> bool:
        return not self.stamp


class Labels(TypedDict):
    red: str
    green: str
    blue: str
    white: str
```

## Functions inside a method that have their own `self`

```python
class Maker:
    def make(self, kind: type) -> None:
        def start(self) -> None:
            self.a = self.b = self.c = self.d = 1

        kind.start = start
        self.made = 1
```

## Functions that were never written

A docstring alone is a promise. What stands there for others, or says that it does nothing, is left alone.

```toml
select = ["structure/no-empty-function"]
```

```python
from collections.abc import Callable
from typing import overload

import click


def refund(amount: int) -> None:  #! structure/no-empty-function "`refund` has only a docstring"
    """Refund the customer."""


async def close(user: int, *, why: str) -> bool:  #! structure/no-empty-function
    """Close the account, and refund what is open."""
    ...


def test_refund_is_sent() -> None:  #! structure/no-empty-function
    """A refund reaches the customer.

    TODO: write it.
    """
    pass


def operate(x: int) -> None:  #! structure/no-empty-function
    """Start a new operation. There is no option for that yet."""


def skip_refund(amount: int) -> None:
    """Does nothing: cash is never refunded."""


def on_cash(amount: int) -> None:
    """A no-op."""


def _noop_refund(amount: int) -> None:
    """For shops that take only cash."""


def _on_sent(amount: int) -> None:
    """Called when a refund is sent."""


SENT: Callable[[int], None] = _on_sent


@click.group()
def shop() -> None:
    """Commands of the shop."""


@overload
def find(name: str) -> int:
    """Find by name."""


@overload
def find(name: int) -> int:
    """Find by number."""


def find(name: str | int) -> int:
    """Find it."""
    return int(name)


def later(amount: int) -> None:
    """Refund next year."""
    raise NotImplementedError


try:
    from fast import sync
except ImportError:

    def sync(path: str) -> None:
        """Write the file to the disk."""


class Payment:
    def refund(self) -> None:
        """Refund the customer."""

    def __init__(self) -> None:
        """Make a payment."""


refund(1)
```

```python shop.pyi
def refund(amount: int) -> None:
    """Refund the customer."""
```

```python migrations/a1_merge.py
def upgrade() -> None:
    """Upgrade schema."""
    pass


def downgrade() -> None:
    """Downgrade schema."""
    pass
```

## A client that is set without `global`

The function sets a variable of its own, and the others go on reading `None`.

```toml
select = ["structure/no-hidden-global"]
```

```python
import sys

_client: object | None = None
_out = _err = None
cache = None
limit = None
page = None
retries = 3


def connect(url: str) -> None:
    _client = url  #! structure/no-hidden-global "a local variable of `connect`, so the module's `_client` stays `None`, and `send` reads that one"
    print(_client)
    _client = url.lower()


def send(text: str) -> None:
    if _client is None:
        raise RuntimeError(text)


def set_up_logging() -> None:
    global _out, err
    _out = sys.stdout
    _err = sys.stderr  #! structure/no-hidden-global


def error_stream() -> object:
    return _err or _out


class Shop:
    page = 1

    def open(self) -> None:
        def later() -> None:
            page, _ = 2, 3  #! structure/no-hidden-global "a local variable of `later`"

        later()

    def show(self) -> object:
        return page


def fill(rows: list[str]) -> list[str]:
    cache = rows

    def first() -> str:
        cache = rows[1:]
        return cache[0]

    return [first(), *cache]


def try_twice(limit: int) -> int:
    limit = limit * 2
    return limit


def configure(value: int) -> None:
    retries = value
    print(retries)


def newest(pages: list[str]) -> str | None:
    page = None
    for each in pages:
        if each:
            page = each
    return page


def show(name: str, page: str | None = None, *cache: str, _err: int = 0, **limit: int) -> None:
    if page is None:
        page = name
    cache = cache[1:]
    limit = {**limit, "a": 1}
    _err = _err + 1
    print(page, cache, limit, _err)


def other_ways(items: list[str]) -> None:
    for page in items:
        page = page.strip()
        print(page)
    with open("a") as cache:
        cache = cache.read()
    try:
        import limit

        limit = limit.LIMIT
    except ImportError as _err:
        _err = str(_err)
        print(_err)
    print(cache, limit)


def more_ways(items: list[str]) -> None:
    match items:
        case [page, *limit]:
            page = page.strip()
            limit = limit[1:]
            print(page, limit)

    def _err() -> None: ...

    _err = str(_err)
    cache = open("a")
    print(cache, _err)
    del cache


def limits() -> object:
    return limit, cache


def last_two(pages: list[str]) -> tuple[str, int]:
    page = pages[-1]
    return page, 2


def attempts() -> int:
    return retries
```

## Two modules that need each other, and an interface that imports both

Each import that is part of the cycle counts, and none of those around it.

```toml
select = ["structure/no-import-cycles"]
```

```python app/main.py
from app import cart, order
import app.order as orders
```

```python app/cart.py
import json
from app.money import Money
from app.order import (  #! structure/no-import-cycles "a cycle: app/cart.py -> app/order.py -> app/cart.py"
    Order,
    Line,
)
from app.order import find  #! structure/no-import-cycles
```

```python app/order.py
from . import (
    money,
    cart,  #! structure/no-import-cycles "a cycle: app/order.py -> app/cart.py -> app/order.py"
)
```

```python app/money.py
```

## A package whose `__init__.py` imports its modules

Its modules may import each other, but not take from the package what it takes from them. A module that is
not there may be compiled, and `limits` has a stub that says so.

```toml
select = ["structure/no-import-cycles"]
```

```python shop/__init__.py
"""A shop."""
from . import price
from .cart import Cart  #! structure/no-import-cycles "a cycle: shop/__init__.py -> shop/cart.py -> shop/__init__.py"
from .limits import MOST
from ._version import version
from .views import *  #! structure/no-import-cycles

def helper() -> None: ...
```

```python shop/cart.py
from . import _speedups, _version, limits, price
from shop import price as prices
import shop.price
from shop.price import Price
from . import helper  #! structure/no-import-cycles
```

```python shop/price.py
from shop import _version
```

```python shop/limits.pyi
from shop import Cart
MOST: int
```

```python shop/views/__init__.py
from .page import Page  #! structure/no-import-cycles
```

```python shop/views/page.py
import shop  #! structure/no-import-cycles "shop/views/page.py -> shop/__init__.py -> shop/views/__init__.py -> shop/views/page.py"
from ..cart import Cart  #! structure/no-import-cycles
```

## Imports that do not run when the file is imported

They are how such a cycle is broken, or have nothing to do with it.

```toml
select = ["structure/no-import-cycles"]
```

```python
import typing
import sys
from typing import TYPE_CHECKING
import a

if TYPE_CHECKING:
    import b
elif typing.TYPE_CHECKING or False:
    import b
if not TYPE_CHECKING:
    pass
else:
    import b
if __name__ == "__main__" and sys.argv:
    import b


def load() -> None:
    import b


class Loader:
    def load(self) -> None:
        import b


lazy import b
lazy from b import x
```

```python b.py
import a
```

## Imports in a branch, a class or a loop at the top of a file

```toml
select = ["structure/no-import-cycles"]
```

```python
import sys

if sys.platform == "win32":
    import b  #! structure/no-import-cycles
elif not __debug__:
    import b  #! structure/no-import-cycles
else:
    import b  #! structure/no-import-cycles
try:
    import b  #! structure/no-import-cycles
except ImportError:
    from b import x  #! structure/no-import-cycles
with open("x") as f:
    import os, b  #! structure/no-import-cycles


class A:
    import b  #! structure/no-import-cycles
```

```python b.py
if __name__ != "__main__":
    import a  #! structure/no-import-cycles
```

## Folders without an `__init__.py`, and modules with a stub

A stub is read instead of the module, but it never runs.

```toml
select = ["structure/no-import-cycles"]
```

```python src/tools/text.py
from tools import lines  #! structure/no-import-cycles
import tools.width
```

```python src/tools/lines.py
from . import text  #! structure/no-import-cycles
```

```python src/tools/lines.pyi
```

```python src/tools/width.py
```

```python src/tools/width.pyi
import tools.text
```

## A package that runs because something inside it is imported

`tools/text.py` imports nothing. But Python runs `tools/__init__.py` first, and that needs `app.py`.

```toml
select = ["structure/no-import-cycles"]
```

```python app.py
from tools.text import wrap  #! structure/no-import-cycles "app.py -> tools/__init__.py -> app.py"
```

```python tools/__init__.py
import app  #! structure/no-import-cycles
```

```python tools/text.py
```

## A package that runs although what it is asked for is not found

What is asked for may be compiled, or made while the program runs. Python runs the `__init__.py` files on the
way there first. Those around the file itself have started already.

```toml
select = ["structure/no-import-cycles"]
```

```python app.py
from tools import _fast  #! structure/no-import-cycles "app.py -> tools/__init__.py -> app.py"
from tools import made, _fast  #! structure/no-import-cycles
from tools._fast import go  #! structure/no-import-cycles "app.py -> tools/__init__.py -> app.py"
from tools.sub import _fast  #! structure/no-import-cycles "app.py -> tools/sub/__init__.py -> tools/text.py -> app.py"
from tools.sub._fast import go  #! structure/no-import-cycles
from missing import go
from missing.sub import go
```

```python tools/__init__.py
from app import X  #! structure/no-import-cycles
globals().update(made=1)
```

```python tools/sub/__init__.py
import tools.text  #! structure/no-import-cycles
```

```python tools/text.py
import app  #! structure/no-import-cycles
from . import _fast
from ._fast import go
from tools._fast import go
from .sub import _fast  #! structure/no-import-cycles "tools/text.py -> tools/sub/__init__.py -> tools/text.py"
from .sub._fast import go  #! structure/no-import-cycles
from ... import above
```

## A helper that was copied to a second file and renamed

The texts may differ. The copy inside a class is found too, and a function inside a copy is not reported again.

```toml
select = ["structure/no-copied-function"]
```

```python
def read_names(path):  #! structure/no-copied-function "the same body as `Users.load` in shop/users.py and one other"
    with open(path) as file:
        rows = [line.strip() for line in file]
    rows.sort()
    if not rows:
        raise ValueError(f"{path} has no names")
    return rows


def count(path):
    with open(path) as file:
        rows = [line.strip() for line in file]
    rows.sort()
    if rows:
        raise ValueError(f"{path} has no names")
    return rows


def timed(run):  #! structure/no-copied-function "`logged` in this file"
    def wrapper(*args, **options):
        start = clock.now()
        result = run(*args, **options)
        log.info(f"{run.__name__} took {clock.now() - start}")
        return result

    return wrapper


def logged(call):  #! structure/no-copied-function "`timed` in this file"
    def inner(*args, **options):
        before = clock.now()
        value = call(*args, **options)
        log.info(f"called {call.__name__}: {clock.now() - before}")
        return value

    return inner
```

```python shop/users.py
class Users:
    def load(self, where):  #! structure/no-copied-function "`read_names` in a.py and one other"
        """Reads the users."""
        with open(where) as source:
            users = [user.strip() for user in source]
        users.sort()
        if not users:
            raise ValueError("no " "users" f" in {where}")
        return users

    def load_old(self, where):  #! structure/no-copied-function
        with open(where) as source:
            old = [user.strip() for user in source]
        old.sort()
        if not old:
            raise ValueError(f"{where}")
        return old
```

## Alike, but not a copy

What is called on an object, the operators and the numbers have to be the same. So have the places where a name comes back.

```toml
select = ["structure/no-copied-function"]
```

```python
def first(items, key, size=10):
    found = [item for item in items if item.key == key and item.size > 10]
    found.sort()
    return found[:size], len(found) + 1


def other_method(items, key, size=10):
    found = [item for item in items if item.key == key and item.size > 10]
    found.reverse()
    return found[:size], len(found) + 1


def other_number(items, key, size=10):
    found = [item for item in items if item.key == key and item.size > 20]
    found.sort()
    return found[:size], len(found) + 1


def other_end(items, key, size=10):
    found = [item for item in items if item.key == key and item.size > 10]
    found.sort()
    return found[size:], len(found) + 1


def other_name(items, key, size=10):
    found = [item for item in items if item.key == key and item.size > 10]
    found.sort()
    return found[:size], len(items) + 1


async def waits(items, key, size=10):
    found = [item async for item in items if item.key == key and item.size > 10]
    found.sort()
    return found[:size], len(found) + 1
```

## Tables, texts and versions

A table of texts is a copy only when its texts are the same too. Two functions of one name in one file are versions of one, but a third
elsewhere is a copy of them.

```toml
select = ["structure/no-copied-function"]
```

```python
def colors():  #! structure/no-copied-function "`paints` in this file"
    names = ["red", "orange", "yellow", "green", "blue", "indigo", "violet", "black", "white", "grey", "brown", "pink", "cyan", "olive", "teal", "navy", "lime", "plum", "sand", "rust", "gold", "jade", "ruby", "mint", "rose", "wine"]
    return names


def paints():  #! structure/no-copied-function "`colors` in this file"
    found = ["red", "orange", "yellow", "green", "blue", "indigo", "violet", "black", "white", "grey", "brown", "pink", "cyan", "olive", "teal", "navy", "lime", "plum", "sand", "rust", "gold", "jade", "ruby", "mint", "rose", "wine"]
    return found


def numbers():
    names = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "dozen", "score", "gross", "pair", "trio", "solo", "half", "third", "fifth", "sixth", "tenth", "zero", "none", "many"]
    return names


def price_schema():
    return {
        "type": "object",
        "required": ["price", "currency"],
        "properties": {"price": {"type": "number", "minimum": 0}, "currency": {"type": "string"}, "vat": {"type": "number"}},
    }


def user_schema():
    return {
        "type": "object",
        "required": ["age", "name"],
        "properties": {"age": {"type": "integer", "minimum": 0}, "name": {"type": "string"}, "height": {"type": "number"}},
    }


if sys.platform == "win32":

    def size(path):  #! structure/no-copied-function "`length` in b.py"
        found = os.stat(path)
        total = found.st_size + found.st_blocks * 512
        log.info(f"{path} has {total:,} bytes")
        return total, found.st_mtime

else:

    def size(path):  #! structure/no-copied-function "`length` in b.py"
        found = os.stat(path)
        total = found.st_size + found.st_blocks * 512
        log.info(f"{path} has {total:,} bytes")
        return total, found.st_mtime


def other_format(path):
    found = os.stat(path)
    total = found.st_size + found.st_blocks * 512
    log.info(f"{path} has {total:.2f} bytes")
    return total, found.st_mtime


def outer(items, limit):  #! structure/no-copied-function "`around` in b.py"
    def inner(item):
        """Says whether one item will do."""
        return item.size < limit and item.price > 10 and item.weight + item.size > 3

    return [inner(item) for item in items]
```

```python b.py
def length(path):  #! structure/no-copied-function "`size` in a.py"
    stat = os.stat(path)
    size = stat.st_size + stat.st_blocks * 512
    log.info("the file " f"{path}: " f"{size:,}")
    return size, stat.st_mtime


def around(items, limit):  #! structure/no-copied-function "`outer` in a.py"
    def fits(item):
        return item.size < limit and item.price > 10 and item.weight + item.size > 3

    return [fits(item) for item in items]
```

## The same record under two names

```toml
select = ["structure/no-copied-fields"]
```

```python
import attrs
from dataclasses import dataclass
from typing import ClassVar, TypedDict


@dataclass
class IndexedSection:  #! structure/no-copied-fields "the same fields as `Section` in store.py"
    heading: str
    level: int
    lines: "list[ str ]"
    kind: ClassVar[str] = "section"


@dataclass
class Plain:
    x: int
    y: int
    z = 3


class Shape(TypedDict):
    heading: str
    level: int
    lines: list[str]
```

```python store.py
import attrs


@attrs.frozen
class Section:  #! structure/no-copied-fields "`IndexedSection` in a.py"
    lines: list[str] = attrs.field(factory=list)
    heading: str = ""
    level: int = 0
```

## A helper that stayed when its work moved

`cli.py` once called all of these. Those that still have a use are found by import, by attribute, by a text, or by a text that is
put together.

```toml
select = ["structure/no-unused-private-function"]
```

```python app/cli.py
"""Runs commands. `_describe` and `_run_stop` are mentioned here, which counts as a use."""
import sys


def _seconds(value):  #! structure/no-unused-private-function "nothing in the project uses `_seconds`"
    return value * 60


def _run_start(): ...
def _run_stop(): ...
def _describe(): ...
def _print(): ...
def _load(): ...


if sys.platform == "win32":
    def _width():  #! structure/no-unused-private-function
        return 80
else:
    def _width():  #! structure/no-unused-private-function
        return 100


def main(name):
    def _seconds_left():
        return 1

    return globals()[f"_run_{name}"]()
```

```python app/clock.py
from .cli import (
    main,
    _load as load,
)


def _seconds(value):
    return value * 60


def wait():
    # `_width` was used here.
    return _seconds(1)
```

```python tests/test_cli.py
def test_print(monkeypatch):
    monkeypatch.setattr("app.cli._print", None)
```

## A notebook whose commands use a helper

```toml
select = ["structure/no-unused-private-function"]
include = ["notes.ipynb"]
```

```json notes.ipynb
{
 "cells": [
  {"cell_type": "code", "metadata": {}, "execution_count": 1, "outputs": [],
   "source": ["def _load(): ...\n", "def _name(): ...\n", "def _old(): ..."]},
  {"cell_type": "code", "metadata": {}, "execution_count": 2, "outputs": [],
   "source": ["%time _load()\n", "x = !echo {_name()}"]}
 ],
 "metadata": {},
 "nbformat": 4,
 "nbformat_minor": 2
}
```

```expected
notes.ipynb:3 structure/no-unused-private-function
```
