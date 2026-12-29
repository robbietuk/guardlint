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
