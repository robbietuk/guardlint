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

## Filling a text with the variables of the function

Without an argument, `vars()` is `locals()`, which has nothing to do with attributes.

```toml
select = ["attributes/no-dict-access"]
```

```python
def fill(name: str, person: object) -> str:
    greeting = "Hello"
    return "%(greeting)s %(name)s" % vars() + str(vars(person))  #! attributes/no-dict-access
```
