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
