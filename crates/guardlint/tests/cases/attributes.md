# Attributes

```toml
select = ["attributes/no-dynamic-access"]
```

## Reading the first option that an object has

```python
def label(item: object) -> str:
    for name in ("title", "name"):
        if hasattr(item, name):  #! attributes/no-dynamic-access "not a plain string"
            return str(getattr(item, name))  #! attributes/no-dynamic-access
    return "?"
```

## A test that replaces an attribute through a fixture

`monkeypatch.setattr` is a method with the same name, and it puts the old value back.

```python
import pytest


def test_label(monkeypatch: pytest.MonkeyPatch, patched) -> None:
    monkeypatch.setattr("shop.stock.count", lambda: 3)
    patched.setattr(str, "title", str.upper)
    patched.delattr(str, "title")
    with monkeypatch.context() as inner:
        inner.setattr(str, "title", str.upper)
```

## A method that is looked up and called at once

Command handlers do this. The lookup is reported once, whatever is done with its result.

```python
class Shell:
    def run(self, command: str, line: str) -> None:
        getattr(self, f"do_{command}")(line)  #! attributes/no-dynamic-access "not a plain string"
        getattr(self, "do_" "quit")(line)  #! attributes/no-dynamic-access "hides which attribute"
        getattr(self, "state").line = line  #! attributes/no-dynamic-access "hides which attribute"
```

## A lookup in the middle of another expression

```python
def show(ticket: object, tickets: list[object]) -> str:
    match ticket:
        case _ if hasattr(ticket, "seat"):  #! attributes/no-dynamic-access
            return f"seat {getattr(ticket, 'seat')}"  #! attributes/no-dynamic-access
    tickets.sort(key=lambda each: getattr(each, "price"))  #! attributes/no-dynamic-access
    return ", ".join(
        str(value)
        for each in tickets
        if (value := getattr(each, "row", None))  #! attributes/no-dynamic-access
    )
```

## Keeping getattr under a short name for speed

The place that takes `getattr` is reported, not each use of the short name.

```python
def total(orders: list[object], *, read=getattr) -> int:  #! attributes/no-dynamic-access
    look = getattr  #! attributes/no-dynamic-access
    return sum(look(order, "cost") + read(order, "fee") for order in orders)
```

## Sorting by several attributes at once

`itemgetter` reads from tuples and dictionaries, so it is something else.

```python
from operator import attrgetter, itemgetter


def ranked(teams: list, column: str) -> None:
    teams.sort(key=attrgetter("points", "league.name"))  #! attributes/no-dynamic-access "hides which attribute"
    teams.sort(key=attrgetter("points", column))  #! attributes/no-dynamic-access "not a plain string"
    teams.sort(key=itemgetter("points"))
```

## A lookup through the dictionary of the class

Descriptors and registries read the dictionary of a class so that nothing is bound. Only the start of such a chain is reported.

```python
class Plug:
    def wires(self, name: str) -> object:
        first = type(self).__dict__["left"]["red"]  #! attributes/no-dynamic-access "`__dict__` hides"
        second = self.__class__.__dict__.get(name)  #! attributes/no-dynamic-access "`__dict__` uses an attribute whose name"
        return first or second
```

## Moving a value between two names in the dictionary of an object

```python
def rename(shape: object) -> None:
    vars(shape)["width"] = vars(shape).pop("wide")  #! attributes/no-dynamic-access #! attributes/no-dynamic-access
    shape.__dict__.setdefault("height", 0)  #! attributes/no-dynamic-access
```

## The variables of the module and of the function

These are not attributes of an object, even when they are read by name.

```python
def pick(name: str) -> object:
    here = 1
    return globals().get(name) or locals()["here"] or vars().get(name)
```

## Copying and comparing whole objects by their dictionary

Nothing is looked up by its name here, so only the stricter rule reports it.

```toml
select = ["attributes/no-dynamic-access", "attributes/no-dict-access"]
```

```python
class Point:
    def __eq__(self, other: object) -> bool:
        return isinstance(other, Point) and self.__dict__ == other.__dict__  #! attributes/no-dict-access #! attributes/no-dict-access

    def copy(self) -> "Point":
        made = Point.__new__(Point)
        made.__dict__.update(self.__dict__)  #! attributes/no-dict-access #! attributes/no-dict-access
        return made

    def describe(self) -> str:
        return ", ".join(f"{name}={value}" for name, value in vars(self).items())  #! attributes/no-dict-access
```

## One place gets one finding when both rules are on

```toml
select = ["attributes/no-dynamic-access", "attributes/no-dict-access"]
```

```python
def read(lamp: object, name: str) -> object:
    known = vars(lamp).get(name)  #! attributes/no-dynamic-access
    lamp.__dict__["seen"] = True  #! attributes/no-dynamic-access
    everything = vars(lamp)  #! attributes/no-dict-access
    return known or everything[name]
```

## Setting a value in a frozen class

The usual way around a frozen data class is for the stricter rule. Defining the methods is fine, and calling the ones of the parent is not.

```toml
select = ["attributes/no-dynamic-access", "attributes/no-dict-access"]
```

```python
from dataclasses import dataclass


@dataclass(frozen=True)
class Box:
    side: int

    def __post_init__(self) -> None:
        object.__setattr__(self, "area", self.side**2)  #! attributes/no-dict-access "`__setattr__`"


class Locked:
    def __setattr__(self, name: str, value: object) -> None:
        super().__setattr__(name, value)  #! attributes/no-dict-access

    def __delattr__(self, name: str) -> None:
        raise TypeError(name)
```

## A widget that builds its parts in helpers of `__init__`

Helpers that `__init__` calls, also through each other, are part of setting up. A signal that is only connected there runs later.

```toml
select = ["attributes/no-defined-outside-init"]
```

```python
class Panel:
    def __init__(self, button) -> None:
        self._build()
        button.clicked.connect(self._on_click)

    def _build(self) -> None:
        self.title = "Panel"
        self._add_rows()

    def _add_rows(self) -> None:
        self.rows, self.columns = 3, 4

    def _on_click(self) -> None:
        self.rows = 5
        self.last_click = 1  #! attributes/no-defined-outside-init "`last_click` is created in `_on_click`"
```

## Test classes that prepare their values

Test runners call these methods before each test. Other methods with a similar name are not known to them.

```toml
select = ["attributes/no-defined-outside-init"]
```

```python
import unittest


class PlainTest:
    def setup_method(self) -> None:
        self.cart = []

    def test_add(self) -> None:
        self.cart = [1]
        self.total = 1  #! attributes/no-defined-outside-init


class LoopTest(unittest.IsolatedAsyncioTestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.server = "x"

    async def asyncSetUp(self) -> None:
        self.client = 1

    def prepare(self) -> None:
        self.client = 2
        self.extra = 3  #! attributes/no-defined-outside-init
```

## An attribute that a parent in another file sets

```toml
select = ["attributes/no-defined-outside-init"]
```

```python shop/base.py
class Record:
    def __init__(self) -> None:
        self.state = "new"


class Dated(Record):
    day = 1
```

```python shop/orders.py
from .base import Dated


class Order(Dated):
    def close(self) -> None:
        self.state = "closed"
        self.day = 2
        self.closed_by = "me"  #! attributes/no-defined-outside-init
```

## An attribute of a class in the standard library

```toml
select = ["attributes/no-defined-outside-init"]
```

```python
import threading


class Pump(threading.Thread):
    def prepare(self) -> None:
        self.daemon = True
        self.name = "pump"
        self.pressure = 1  #! attributes/no-defined-outside-init
```

## An object that is made and filled in `__new__`

```toml
select = ["attributes/no-defined-outside-init"]
```

```python
class Version(str):
    def __new__(cls, text: str) -> "Version":
        made = super().__new__(cls, text)
        made.parts = text.split(".")
        return made

    def bump(self) -> None:
        self.parts = [*self.parts, "1"]
        self.bumped = True  #! attributes/no-defined-outside-init
```

## An attribute that several methods set is reported once

A loop, a `with` and an unpacking create attributes too. Each is reported where it comes first.

```toml
select = ["attributes/no-defined-outside-init"]
```

```python
class Reader:
    def __init__(self) -> None:
        self.path = "x"

    def open(self) -> None:
        with open(self.path) as self.file:  #! attributes/no-defined-outside-init
            for self.line in self.file:  #! attributes/no-defined-outside-init
                self.head, *self.rest = self.line  #! attributes/no-defined-outside-init #! attributes/no-defined-outside-init

    def again(self) -> None:
        self.line = self.head = ""

    def close(self) -> None:
        del self.file
        self.path.strip().size = 1
```

## A value that is worked out on first use

A lazy property makes the attribute late, so objects can lack it. With the attribute set to `None` in `__init__`, all is fine.

```toml
select = ["attributes/no-defined-outside-init"]
```

```python
class Map:
    def __init__(self) -> None:
        self._scale: int | None = None

    @property
    def scale(self) -> int:
        if self._scale is None:
            self._scale = 3
        return self._scale

    @property
    def legend(self) -> str:
        try:
            return self._legend
        except AttributeError:
            self._legend = "rivers"  #! attributes/no-defined-outside-init
            return self._legend
```
