# Typing

```toml
select = ["typing"]
```

## Any inside a callable and in keyword arguments

Wrappers and hooks often take whatever they are given.

```python
from collections.abc import Callable
from typing import Any

Hook = Callable[..., Any]  #! typing/no-any
Step = Callable[[Any], str]  #! typing/no-any

def run(step: Step, *args: Any, **options: Any) -> None:  #! typing/no-any #! typing/no-any
    step(*args, **options)
```

## Any as a base class and as a value

Test doubles inherit from `Any`, and code that reads annotations hands it around.

```python
from typing import Any

class FakeBoat(Any):  #! typing/no-any
    pass

FIELDS: dict[str, object] = {"cargo": Any}  #! typing/no-object #! typing/no-any
```

## Names that only look like Any

A query language has its own `Any`, and texts use the word.

```python
from fleet.query import Any, Boat
from unittest.mock import ANY

crew = Any(Boat.crew, "Ada")
label = "Any boat"
choices = ["Any", "None"]

def find(text: str = "Any") -> bool:
    """Any boat will do."""
    return any(text == ANY for _ in choices)
```

## Any that comes through a module of the project

A project often keeps its shared types in one file, which may import `Any` under another name.

```python app/shapes.py
from typing import Any, Any as Payload

Json = dict[str, object]  #! typing/no-object
```

```python app/post.py
from app.shapes import Any, Json, Payload

def send(body: Payload, head: Json) -> Any:  #! typing/no-any #! typing/no-any
    return body
```

## Fields made by calling NamedTuple and TypedDict

The older way to write these holds types in a list or a dictionary.

```python
from typing import Any, NamedTuple, TypedDict

Buoy = NamedTuple("Buoy", [("name", str), ("data", "Any")])  #! typing/no-any
Light = TypedDict("Light", {"colour": str, "Any": "list[Any]"})  #! typing/no-any
```

## Quoted types in overloads, async functions and class variables

Libraries that support circular imports put whole signatures in quotes.

```python
import typing
from collections.abc import AsyncIterator
from typing import Any, ClassVar, overload

class Harbour:
    berths: ClassVar["dict[str, Any]"] = {}  #! typing/no-any

    @overload
    def get(self, name: "str") -> "typing.Any": ...  #! typing/no-any
    @overload
    def get(self, name: "list[str]") -> "list[Any]": ...  #! typing/no-any

    async def watch(self) -> "AsyncIterator[typing.Any]":  #! typing/no-any
        yield 1
```

## A quoted type whose class is imported for type checkers only

A ban holds for a type in quotes as well, however the name was imported.

```toml
select = []
[[ban]]
id = "no-decimal"
names = ["decimal.Decimal"]
message = "Use whole cents."
```

```python
from __future__ import annotations
from typing import TYPE_CHECKING, Optional, cast

if TYPE_CHECKING:
    import decimal
    from decimal import Decimal as Money

def pay(price: "Money", tip: Optional["Money"] = None) -> "decimal.Decimal":  #! local/no-decimal #! local/no-decimal #! local/no-decimal
    shown = "Money"
    return cast("Money", price)  #! local/no-decimal
```

## A quoted class that is defined further down

Two classes in one file that point at each other need the quotes. Another class with the same name is left alone.

```toml
select = []
[[ban]]
id = "no-old-deck"
names = ["yard.Deck"]
message = "Use Floor."
```

```python yard.py
class Ship:
    def top(self) -> "Deck | None":  #! local/no-old-deck
        return None

class Deck:
    ship: "Ship"
```

```python cards.py
class Player:
    hand: "Deck"

class Deck: ...
```

## Text in Literal, in metadata and in a dictionary is no type

Only the first part of `Annotated` is a type, and the choices of a `Literal` are plain text.

```python
from typing import Annotated, Any, Literal

Scope = Literal["Any", "Own"]
scope: Scope = "Any"
Name = Annotated[str, "Any", {"title": "Any"}]
Extra = Annotated["dict[str, Any]", "Any"]  #! typing/no-any
sizes = {"Any": 1}["Any"]
```

## A cast to a quoted Any

```python
import typing as t

def crew(boat: object) -> list[str]:  #! typing/no-object
    return t.cast("list[t.Any]", boat)  #! typing/no-any
```

## Object where a type is expected

Aliases, casts and type variables say what something is without an annotation.

```python
import builtins
import typing as t
from builtins import object as Whatever
from collections.abc import Callable
from typing import Annotated, NewType, Optional, TypeVar, cast

Json = dict[str, list[object]] | None  #! typing/no-object
Hook = Callable[[Whatever], None]  #! typing/no-object
Maybe = Optional["builtins.object"]  #! typing/no-object
Either = int | object | None  #! typing/no-object
Boat = NewType("Boat", object)  #! typing/no-object
T = TypeVar("T", str, object)  #! typing/no-object
crew = cast(typ=dict[str, object], val={})  #! typing/no-object
ports = t.DefaultDict[str, object](list)  #! typing/no-object

class Dock[B: object](list["object"]):  #! typing/no-object #! typing/no-object
    berth: Annotated[object, "north"]  #! typing/no-object

def later():
    return 1
    berth: r"object | None" = None  #! typing/no-object
```

## Object as a value

A sentinel, a base class and a check of a class are no types, and nor is what stands in a text or in metadata.

```python
import builtins
from typing import Annotated, Literal

class Boat(object, metaclass=type): ...
class Ship(builtins.object): ...

registry = {object: "all"}
found = registry[object]
known = {"object": [object, (int, object)]}["object"]
flags = {1: registry}[1 | 2]
kind: Literal["object"] = "object"
size: Annotated[int, object, issubclass(int, object)] = 1
make = object.__new__(Boat)

def find(default=object, *others) -> bool:
    """Any object | None will do."""
    return isinstance(default, (int, object)) or default is object
```

## The type of what a class is compared with

`__eq__` and `__ne__` have to take every object. Nothing else is left out, and nor is the rest of their types.

```python
from typing import TYPE_CHECKING

class Boat:
    def __eq__(self, other: object, /) -> bool:
        def __eq__(first: str, second: object) -> bool: ...  #! typing/no-object
        same: object = other  #! typing/no-object
        return self is same

    if TYPE_CHECKING:
        def __ne__(self, other: "object") -> bool: ...

class Ship:
    def __eq__(self, other: r"object") -> object: ...  #! typing/no-object
    def __ne__(self, other: "list[object]") -> bool: ...  #! typing/no-object
    def __contains__(self, item: object) -> bool: ...  #! typing/no-object

def __eq__(first: str, second: object) -> bool: ...  #! typing/no-object
```

## Every place for a type holds Any too

```python
from typing import Any, TypeAlias, TypeVar, cast

def star(*args: Any, **kwargs: "list[Any]") -> int | Any: ...  #! typing/no-any #! typing/no-any #! typing/no-any
Alias = dict[str, Any]  #! typing/no-any
Alias2: TypeAlias = Any  #! typing/no-any
type Alias3 = list[Any]  #! typing/no-any
T = TypeVar("T", bound=Any)  #! typing/no-any
c = cast(Any, 1)  #! typing/no-any
class Box(list[Any]): ...  #! typing/no-any
class Boat:
    def __eq__(self, other: Any) -> bool: ...  #! typing/no-any
```

## Ignore comments with little or no space

Not every tool writes its comments the same way.

```python
import json  #noqa  #! typing/no-unexplained-ignore
import sys  #  NOQA:F401,E402  #! typing/no-unexplained-ignore
import os  # noqa : F401  #! typing/no-unexplained-ignore
size: int = "1"  # type:ignore  #! typing/no-unexplained-ignore
name = json.nme  # pylint:disable=E1101  #! typing/no-unexplained-ignore
```

## Reasons after a dash, in brackets, after a comma or a semicolon

People separate the reason from the code in many ways, and all of them count.

```python
import sys  # noqa: F401 - the plugins need it
import os  # noqa: F401 (the plugins need it)
import re  # noqa: F401; the plugins need it
import io  # noqa: F401, the plugins need it
import gc  # noqa: F401 -- the plugins need it
import abc  # The plugins need it  # noqa: F401
x: int = "1"  # type: ignore[assignment]    # the stub says int
```

## Codes for two checkers with one reason

The reason may stand after either of them. Without one, the line is reported once.

```python
a: int = "1"  # type: ignore[assignment]  # pyright: ignore[reportAssignmentType]  # read as text
b: int = "2"  # type: ignore[assignment]  # pyright: ignore[reportAssignmentType]  #! typing/no-unexplained-ignore
c = 3  # noqa: B008, FBT001  # type: ignore[assignment]  #! typing/no-unexplained-ignore
```

## A tool instruction after an ignore comment is no reason

What tells coverage, an import sorter or a formatter to skip a line does not explain why a check is off.

```python
import sys  # noqa: E402  # isort:skip  #! typing/no-unexplained-ignore
x = 1  # type: ignore  # pragma: no cover  #! typing/no-unexplained-ignore
y = 2  # pragma: no cover  # noqa: E501  #! typing/no-unexplained-ignore
z = 3  # fmt: skip
```

## Comments that explain or name a tool but switch nothing off

```python
# mypy can't see through the alias below.
# pyright does not take a classmethod for a class variable, so this is a function.
# Lines that end in noqa are skipped by the linter.
# pylint: enable=line-too-long
# mypy: disallow-untyped-defs
total = 0  # type: int
names = []  # type: list[str]
```

## Ignore comments inside a text

Tests of tools keep whole files in strings. Only real comments count.

```python
SOURCE = """
import os  # noqa
x = 1  # type: ignore
"""
LINES = [
    "import os  # noqa",
    "y = 2  # type: ignore",  # noqa: E501  #! typing/no-unexplained-ignore
]
```

## Settings for mypy below a copyright line

The notice at the top of a file is no reason. A sentence of its own above the setting is.

```python app/plain.py
# Copyright (C) 2020 The Harbour Authors
# mypy: allow-untyped-defs, allow-untyped-calls  #! typing/no-unexplained-ignore "allow-untyped-defs"
```

```python app/apart.py
# This module is part of Harbour.

# mypy: ignore-errors  #! typing/no-unexplained-ignore
```

```python app/reason.py
# Copyright (C) 2020 The Harbour Authors
#
# The generated tables have no types.
# mypy: disable-error-code="misc, no-any-return"
```

## A decorator that switches the type checker off

`@no_type_check` does for a whole function what `# type: ignore` does for a line. The reason goes beside it or above it.

```python
import typing
from functools import cache
from typing import no_type_check
from typing import no_type_check as untyped

@no_type_check  #! typing/no-unexplained-ignore "`@no_type_check` gives no reason"
def bare(): ...

class Boat:
    @typing.no_type_check  #! typing/no-unexplained-ignore "`@typing.no_type_check` gives no reason"
    def sail(self): ...

    # The stubs of the engine are wrong.
    @no_type_check
    def start(self): ...

    @cache
    @untyped  # pragma: no cover  #! typing/no-unexplained-ignore
    def crew(self): ...

@untyped  #! typing/no-unexplained-ignore
class Harbour: ...

@no_type_check  # the plugin makes these fields
class Pier: ...

# The checker needs minutes for this,
# see its issue 12.
@no_type_check
@cache
def slow(): ...

@cache
# Only the tests call it.
@no_type_check
def between(): ...

x = 1  # not about the function below
@no_type_check  #! typing/no-unexplained-ignore
def after(): ...

# Above an empty line it is about something else.

@no_type_check  #! typing/no-unexplained-ignore
def apart(): ...

@no_type_check  #! typing/no-unexplained-ignore
def below():  # sorted by name
    # The first is the oldest.
    return 1

@no_type_check  #! typing/no-unexplained-ignore
class Below:
    # Only the tests use it.
    x = 1

def is_untyped(decorator) -> bool:
    return decorator is no_type_check
```

## An ignore comment on a line of a longer statement

The finding is on the line of the comment, which is where the reason goes.

```python
boats = load(
    "harbour",
    limit="10",  # type: ignore[arg-type]  #! typing/no-unexplained-ignore
    deep=True,
)  # type: ignore[no-untyped-call]  # the loader has no types
```

## A licence notice above a setting for mypy

Its last line stands where a reason would, whatever it starts with.

```python app/tables.py
# app/tables.py
# Copyright (C) 2020 The Harbour Authors
#
# This module is part of Harbour and is released under
# the MIT License: https://example.org/mit
# mypy: ignore-errors  #! typing/no-unexplained-ignore
```

```python app/notice.py
# See the LICENSE file for details.
# mypy: allow-untyped-defs  #! typing/no-unexplained-ignore
```

```python app/reason.py
# Copyright (C) 2020 The Harbour Authors
# The license server has no stubs.
# mypy: ignore-errors
```

## Instructions to two tools behind one sign

The second is no reason for the first, with or without a `#` of its own.

```python
import app.files  # NOQA isort:skip  #! typing/no-unexplained-ignore
import app.views  # noqa: E402, isort:skip  #! typing/no-unexplained-ignore
x = 1  # noqa: E501 fmt: skip  #! typing/no-unexplained-ignore
y = 2  # noqa: E501 pragma: no cover  #! typing/no-unexplained-ignore
z = 3  # noqa: E501 pylint: disable=line-too-long  #! typing/no-unexplained-ignore
import app.urls  # noqa isort:skip the settings have to come first
```

## A reason that mentions a licence

It goes on after the word, as a notice does not.

```python app/keys.py
# Untyped, see the license package for why
# mypy: ignore-errors
```

```python app/vendored.py
# Vendored from Harbour under the BSD license, so not typed
# mypy: ignore-errors
```

```python app/notice.py
# Use of this code is governed by a BSD-style license that can be found in the LICENSE file.
# mypy: ignore-errors  #! typing/no-unexplained-ignore
```
