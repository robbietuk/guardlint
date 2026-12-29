# Bans on functions, classes, modules and packages

```toml
select = []

[[ban]]
id = "old-price"
names = ["shop.legacy.price"]
message = "Call `shop.quote.total`."
```

## A layer may not import another one, however the import is written

The layer may use a package with a similar name, and other folders may use the banned one.

```toml
select = []

[[ban]]
id = "no-store"
names = ["shop.store"]
message = "Pass in the rows."

[rules."local/no-store"]
only-in = ["shop/core"]
```

```python shop/__init__.py
from .store import connect
```

```python shop/store/__init__.py
def connect(): ...
```

```python shop/store/rows.py
class Row: ...
```

```python shop/stores.py
OPEN = 1
```

```python shop/web.py
from .store import connect
```

```python shop/core/__init__.py
```

```python shop/core/basket.py
from __future__ import annotations
import importlib
from typing import TYPE_CHECKING
import shop.store  #! local/no-store
import shop.store.rows as rows  #! local/no-store
from shop import store, stores  #! local/no-store
from .. import store as shelf  #! local/no-store
from ..store import connect  #! local/no-store
from ..store.rows import Row  #! local/no-store
from ..stores import OPEN

if TYPE_CHECKING:
    from shop.store import rows as typed  #! local/no-store

def load():
    from ..store import connect  #! local/no-store
    importlib.import_module("shop.store.rows")  #! local/no-store
    return connect()
```

```python shop/core/total.py
import shop

shop.store.connect()  #! local/no-store
shop.connect()
"import shop.store"
```

## A module in a list of imports is reported on its own line

A formatter splits long imports. An import inside a function, a class or a handler counts as well.

```toml
select = []

[[ban]]
id = "no-models"
names = ["shop.models"]
message = "Use `shop.api`."
```

```python shop/__init__.py
```

```python shop/models.py
class Item: ...
```

```python shop/models_old.py
```

```python
from shop import (
    models_old,
    models,  #! local/no-models
)
from shop.models import (  #! local/no-models
    Item,
)
import shop.models_old, shop.models  #! local/no-models

class Loader:
    import shop.models as inner  #! local/no-models

    def load(self):
        try:
            from shop.models import Item  #! local/no-models
        except ImportError:
            import shop.models as again  #! local/no-models
```

## A script folder may not import the package it stands beside

```toml
select = []

[[ban]]
id = "no-shop"
names = ["shop"]
message = "Call the command line."

[rules."local/no-shop"]
only-in = ["scripts"]
```

```python shop/__init__.py
```

```python shop/cart.py
from . import tax
import shop.tax
```

```python shop/tax.py
```

```python scripts/report.py
import shop  #! local/no-shop
import shop.cart  #! local/no-shop
from shop.cart import tax  #! local/no-shop
import shopping
from shopping import shop as other
from .shop import tax as own
__import__("shop")  #! local/no-shop
```

## A function that its package re-exports

The package renames it, takes it over with a star, or has the module as an attribute.

```python shop/__init__.py
from .legacy import *
from .legacy import price as cost
from . import legacy
__all__ = legacy.__all__ + ["cost"]
```

```python shop/legacy.py
__all__ = ["price"]
def price(): ...
```

```python
import shop as s
from shop import *
from shop import cost, price as p
price()  #! local/old-price
cost()  #! local/old-price
p()  #! local/old-price
s.price()  #! local/old-price
s.legacy.price()  #! local/old-price
```

## A star import leaves out what `__all__` does not list

```python shop/__init__.py
```

```python shop/legacy.py
__all__ = ["other"]
def other(): ...
def price(): ...
```

```python
from shop.legacy import *
price()
```

```python b.py
from shop.legacy import price
price()  #! local/old-price
```

## Relative imports of the banned function and of its module

A parameter can have the name of either.

```python shop/__init__.py
```

```python shop/legacy.py
def price(): ...
```

```python shop/web/__init__.py
```

```python shop/web/page.py
from .. import legacy
from ..legacy import price as p
legacy.price()  #! local/old-price
p()  #! local/old-price
def show(price): return price()
def draw(legacy): return legacy.price()
```

## A script that imports the file beside it

Scripts are started by their path, so `legacy` alone is found there.

```python shop/legacy.py
def price(): ...
```

```python shop/run.py
import legacy
from legacy import price
price()  #! local/old-price
legacy.price()  #! local/old-price
```

## The project's own function in the file that defines it

Defining, listing and deleting it are not uses. Calling itself is one, and so is giving it a second name.

```python shop/__init__.py
```

```python shop/legacy.py
def price(count):
    return price(count - 1) if count else 0  #! local/old-price
old_price = price  #! local/old-price
__all__ = ["price"]
del price
```

## A function with several definitions

It can depend on the system, stand in for a package that is missing, or have overloads.

```toml
select = []

[[ban]]
id = "several"
names = ["shop.a.on_system", "shop.a.stand_in", "shop.a.overloaded"]
message = "No."
```

```python shop/__init__.py
from .a import overloaded as overloaded
```

```python shop/a.py
import sys
from typing import overload

if sys.platform == "win32":
    def on_system(): return 1
else:
    def on_system(): return 2

try:
    from fast_shop import stand_in
except ImportError:
    def stand_in(): return 2

@overload
def overloaded(a: int) -> int: ...
@overload
def overloaded(a: str) -> str: ...
def overloaded(a): return a
```

```python
from shop import overloaded
from shop.a import on_system, stand_in
on_system()  #! local/several
stand_in()  #! local/several
overloaded("a")  #! local/several
```

## Type aliases that refer to each other

The brackets of `List` and other types call no method of a list, so ty is not asked about them. It could take forever.

```toml
select = []

[[ban]]
id = "no-item"
names = ["builtins.list.__getitem__", "builtins.dict.__getitem__"]
message = "No."
```

```python
import collections.abc
import typing as t
from collections.abc import Mapping
from dataclasses import dataclass

try:
    from typing import Dict, List, Union
except ImportError:
    from typing_extensions import Dict, List, Union

def in_function() -> None:
    global Tree
    Branch = Dict[str, "Tree"]
    Row = List["Tree"]
    Tree = Union[Branch, Row, str, int, None]

def with_builtins() -> None:
    global Shrub
    Branch = dict[str, "Shrub"]
    Row = t.List["Shrub"]
    Shrub = t.Optional[t.Union[Branch, Row, str]]

class Box(t.Generic[t.TypeVar("T")]): ...

@dataclass
class Node(t.Generic[t.TypeVar("T")]): ...

Boxes = Box["Json"]
Nodes = Node["Json"]
Rows = List["Json"]
Pairs = Mapping[str, "Json"]
Others = collections.abc.Sequence["Json"]
Json = Union[Boxes, Nodes, Rows, Pairs, Others, None]

if not t.TYPE_CHECKING:
    # ty takes this for code that never runs, and knows no types in it.
    Plain = List[int]
```

The same goes for code for another version of Python, which ty sees only once the version is hidden from it.

```python old.py
import sys
import typing as t
from dataclasses import dataclass
from typing import Dict, List, Union

if sys.version_info < (3, 0):
    @dataclass
    class Node(t.Generic[t.TypeVar("T")]): ...

    Nodes = Node["Json"]
    Rows = List["Json"]
    Pairs = Dict[str, "Json"]
    Json = Union[Nodes, Rows, Pairs, None]

    def last(rows: Rows, node: Nodes, either: Json) -> object:
        # Of `Node["Json"]`, no more is known once ty doesn't see the name in it.
        node[0]  #! local/no-item possible
        either | None
        return rows[-1]  #! local/no-item
```

## Brackets of values that look like a type

A name counts as a type only when everything that gives it something gives it the same class or form of `typing`.

```toml
select = []

[[ban]]
id = "no-item"
names = ["builtins.list.__getitem__", "builtins.dict.__getitem__", "own.Shelf.__getitem__"]
message = "No."
```

```python own.py
class Shelf:
    def __getitem__(self, key: str) -> int: ...

class Crate:
    def __class_getitem__(cls, item: str) -> str: ...

class Meta(type):
    def __getitem__(cls, key: str) -> int: ...

class Named(metaclass=Meta): ...

def swapped(cls: type) -> dict[str, int]: ...

@swapped
class Table: ...
```

```python
import typing
import own
from own import Crate, Named, Shelf, Table
from typing import List, __all__ as names

class Rows: ...

Shelf["a"]
own.Shelf["a"]
Crate["a"]
Named["a"]
Shelf()["a"]  #! local/no-item
Table["a"]  #! local/no-item
own.Table["a"]  #! local/no-item
names[0]  #! local/no-item
typing.__all__[0]  #! local/no-item

def shadowed(List: list[int], rows: dict[str, int]) -> int:
    Rows = [1]
    return (
        List[0]  #! local/no-item
        + Rows[0]  #! local/no-item
        + rows["a"]  #! local/no-item
    )
```

## Brackets of a name that may be one of two classes

The brackets of a class call a method of its class. ty tells which, unless the name can only be that one class.

```toml
select = []

[[ban]]
id = "no-item"
names = ["enum.EnumMeta.__getitem__", "new.Meta.__getitem__"]
message = "No."
```

```python new.py
from enum import Enum

class Meta(type):
    def __getitem__(cls, key: str) -> int: ...

class Color(Enum):
    RED = 1

class Named(metaclass=Meta): ...
```

```python old.py
from enum import Enum

class Color(Enum):
    RED = 1
```

```python
import new

try:
    from new import Color
except ImportError:
    from old import Color

if input():
    class Own(metaclass=new.Meta): ...
else:
    class Own(metaclass=new.Meta): ...

Color["RED"]  #! local/no-item
Own["a"]  #! local/no-item
```

## Brackets of a name that something else may replace

A class or an import is no proof of a type when other code, in any scope, can give the name something else.

```toml
select = []

[[ban]]
id = "no-item"
names = ["builtins.list.__getitem__", "own.Shelf.__getitem__"]
message = "No."
```

```python own.py
class Shelf:
    def __getitem__(self, key: str) -> int: ...

from collections import deque as Crate

def swap() -> None:
    global Crate
    Crate = [1]
```

```python passed_on.py
from own import *
```

```python __builtins__.pyi
bytearray: list[int]
```

```python stub.pyi
from collections import deque
from typing import List
```

```python
import own
import own as plain
from collections import deque as rows
from passed_on import Crate
from typing import List

def load() -> None:
    global rows, List
    rows = [1]
    List = [1]

def first() -> int:
    from collections import deque as Far
    def swap() -> None:
        nonlocal Far
        Far = [1]
    def read() -> int:
        return Far[0]  #! local/no-item
    return (
        rows[0]  #! local/no-item
        + List[0]  #! local/no-item
    )

Crate[0]  #! local/no-item
own.Crate[0]  #! local/no-item
plain.Crate[0]  #! local/no-item

def give(rows: list[list[int]]) -> None:
    global map, range, set
    map = [1]
    [range := [row] for row in rows]
    for set in rows: ...

class Holder:
    global zip
    zip = [1]
    def give(self) -> int:
        global filter
        filter = [1]
        return filter[0]  #! local/no-item

map[0]  #! local/no-item
range[0]  #! local/no-item
set[0]  #! local/no-item
zip[0]  #! local/no-item
bytearray[0]  #! local/no-item

import stub
from own import Shelf as Kind
from stub import deque as private

if isinstance(own.Shelf, list):
    own.Shelf[0]  #! local/no-item possible
if isinstance(plain, list):
    plain.Shelf[0]  #! local/no-item possible
if isinstance(Kind, list):
    Kind[0]  #! local/no-item possible
private[0]  #! local/no-item possible
stub.List[0]  #! local/no-item possible
# `builtins.pyi` imports this for itself.
Sequence[0]  #! local/no-item possible

shelf = own.Shelf()
other = own.Shelf()

class Body:
    first = shelf["a"]  #! local/no-item
    second = other["a"]  #! local/no-item
    class shelf: ...
    from collections import deque as other
```

## A function that is replaced by a decorated version of itself

```python shop/__init__.py
```

```python shop/legacy.py
from functools import lru_cache

def logged(function):
    def inner(*values): return function(*values)
    return inner

@logged
def price(): return 1
price = lru_cache(price)  #! local/old-price
```

```python
from shop.legacy import price
price()  #! local/old-price
```

## A function that is passed on instead of called

As an argument, in a table, as a default or as a decorator.

```python shop/__init__.py
```

```python shop/legacy.py
def price(*parts): ...
```

```python
from functools import partial
import shop.legacy as old
from shop.legacy import price

half = partial(price, 0.5)  #! local/old-price
TABLE = {"a": price, "b": (old.price,)}  #! local/old-price #! local/old-price
list(map(price, []))  #! local/old-price
@old.price  #! local/old-price
def show(first=price):  #! local/old-price
    yield price  #! local/old-price
    yield from price(1)  #! local/old-price
later = lambda: price()  #! local/old-price
if (kept := price):  #! local/old-price
    kept(1)
print(f"{price(1)!r}", *price())  #! local/old-price #! local/old-price
print(old.price.__name__)  #! local/old-price
old.prices()
TABLE["price"]
"price()"
```

## Every place where a class can stand

```toml
select = []

[[ban]]
id = "old-class"
names = ["shop.models.Order", "shop.models.Failed"]
message = "No."
```

```python shop/__init__.py
```

```python shop/models.py
class Order:
    @classmethod
    def make(cls) -> "Order": ...  #! local/old-class
class Failed(Exception): ...
class Worse(Failed): ...  #! local/old-class
```

```python
from __future__ import annotations
from dataclasses import dataclass, field
from shop import models
from shop.models import Failed, Order

@dataclass
class Box[T: Order]:  #! local/old-class
    one: Order = field(default_factory=Order)  #! local/old-class #! local/old-class
    two: "list[models.Order] | None" = None  #! local/old-class

def ship(order: Order | None) -> dict[str, Order]:  #! local/old-class #! local/old-class
    match order:
        case Order(): ...  #! local/old-class
        case models.Order(id=1): ...  #! local/old-class
        case {"Order": 1}: ...
    try: ...
    except (ValueError, Failed): ...  #! local/old-class
    raise Failed from None  #! local/old-class

try: ...
except* models.Failed: ...  #! local/old-class
type Many = list[Order]  #! local/old-class
isinstance(1, (int, Order))  #! local/old-class
Order.make()  #! local/old-class
raise models.Worse
```

## A constant, a member of an enum and a settings object

Reading one is a use, and so is assigning to it from another file.

```toml
select = []

[[ban]]
id = "values"
names = ["shop.config.LIMIT", "shop.config.State.OLD", "shop.config.settings"]
message = "No."
```

```python shop/__init__.py
```

```python shop/config.py
from enum import Enum
LIMIT = 3
class Settings:
    debug = False
settings = Settings()
class State(Enum):
    OLD = 1
    NEW = 2
def check(count=LIMIT): return count > LIMIT  #! local/values #! local/values
def raise_limit():
    global LIMIT
    LIMIT = 4
```

```python
from shop import config
from shop.config import LIMIT, State, settings
settings.debug = True  #! local/values
config.settings.debug  #! local/values
config.LIMIT = 5  #! local/values
print(LIMIT)  #! local/values
match State.NEW:
    case State.OLD: ...  #! local/values
def f(settings): return settings.debug
```

## A name that holds another function in one scope only

```toml
select = []

[[ban]]
id = "loads"
names = ["json.loads"]
message = "Use `shop.parse`."
```

```python
import sys
try:
    import fast_json as json
except ImportError:
    import json
json.loads("1")  #! local/loads

if sys.version_info >= (3, 14):
    from new_json import loads
else:
    from json import loads
loads("1")  #! local/loads

class Reader:
    @staticmethod
    def loads(text): ...
    def read(self): return loads("1")  #! local/loads
Reader.loads("1")

def one():
    from other_json import loads
    return loads("1")
def two():
    import other_json as json
    return json.loads("1")
def three():
    json = Reader()
    json.loads("1")
def four(json, loads):
    return json.loads(loads)
```

## A function reached through a value that holds its module

```toml
select = []

[[ban]]
id = "loads"
names = ["json.loads"]
message = "Use `shop.parse`."
```

```python
import json
import importlib
again = json
again.loads("1")  #! local/loads
importlib.import_module("json").loads("1")  #! local/loads
def read(fast):
    return (json if fast else again).loads("1")  #! local/loads
for module in (json,):
    module.loads("1")  #! local/loads
class Reader:
    def __init__(self): self.json = json
    def read(self): return self.json.loads("1")  #! local/loads
class Other:
    def __init__(self): self.json = {}
    def read(self): return self.json["loads"]
```

## A project that has its own `print`

Only the file with the wrapper may use the builtin. Importing the wrapper is what the rule asks for.

```toml
select = []

[[ban]]
id = "no-print"
names = ["builtins.print", "logging.getLogger"]
message = "Import from `shop.log`."

[rules."local/no-print"]
allow-in = ["shop/log.py"]
```

```python shop/__init__.py
```

```python shop/log.py
import builtins, logging
def print(*parts): builtins.print(*parts)
def get(name): return logging.getLogger(name)
```

```python shop/web.py
from shop.log import get, print
print("a")
get("a")
```

```python shop/cart.py
from not_installed import print
print("a")
def inner():
    from builtins import print as out
    out("a")  #! local/no-print
```

```python shop/plain.py
import logging
print("a")  #! local/no-print
log = logging.getLogger("a")  #! local/no-print
class Page:
    def print(self): print(self)  #! local/no-print
    def show(self): self.print()
```

## A package that is not installed, under all its names

```toml
select = []

[[ban]]
id = "missing"
names = ["not_installed.plots.draw", "not_installed.Frame"]
message = "No."
```

```python
import not_installed as ni
import not_installed.plots as nip
import not_installed.plots
from not_installed.plots import draw as d, other
from not_installed import plots
from not_installed.core import Frame
ni.plots.draw()  #! local/missing
nip.draw()  #! local/missing
not_installed.plots.draw()  #! local/missing
d(); other()  #! local/missing
plots.draw()  #! local/missing
Frame()
ni.Frames
ni.frame.Frame
def lazy():
    from not_installed import Frame
    return Frame()  #! local/missing
def show(ni, d=d):  #! local/missing
    return ni.Frame
[ni.Frame(x) for x in "ab"]  #! local/missing
[ni.Frame for ni in "ab"]
class Mine(ni.Frame):  #! local/missing
    def copy(self) -> "ni.Frame | None": ...  #! local/missing
```

## An optional package that may be `None`

```toml
select = []

[[ban]]
id = "missing"
names = ["not_installed.get"]
message = "No."
```

```python
try:
    from not_installed import get
except ImportError:
    get = None

def fetch():
    if get is None:  #! local/missing
        raise RuntimeError("install it")
    return get("a")  #! local/missing
```

## A whole package that is not installed

Importing it is reported, not each use. When only the package around a banned module is imported, the uses are.

```toml
select = []

[[ban]]
id = "gone"
names = ["not_installed", "partly.old"]
message = "No."
```

```python
import not_installed.api as api  #! local/gone
from not_installed.api import get  #! local/gone
import not_installed_either
from not_installed_either import not_installed as other
from partly.old import thing  #! local/gone
from partly.older import thing as good
import partly
def lazy():
    import not_installed  #! local/gone
get()
other()
partly.old.go()  #! local/gone
partly.new.go()
```

## A call that is spread over several lines

The finding is on the line where the function's name starts, not where its call ends.

```toml
select = []

[[ban]]
id = "no-reduce"
names = ["functools.reduce"]
message = "Write a loop."
```

```python
import functools
total = functools.reduce(  #! local/no-reduce
    max,
    functools.reduce(min, [[1]]),  #! local/no-reduce
)
other = (
    functools  #! local/no-reduce
    .reduce(max, [1])
)
```

## Two bans that share a module

```toml
select = []

[[ban]]
id = "module"
names = ["shop.legacy"]
message = "No."

[[ban]]
id = "both"
names = ["shop.legacy", "shop.legacy.price"]
message = "No."
```

```python shop/__init__.py
```

```python shop/legacy.py
def price(): ...
def total(): ...
```

```python
from shop.legacy import price, total  #! local/module #! local/both "`shop.legacy` is banned"
price()  #! local/both "`shop.legacy.price` is banned"
total()
```

## A package that is itself called `src`

Applications that start with `python -m src.main` are laid out like this.

```toml
select = []

[[ban]]
id = "no-db"
names = ["src.db"]
message = "Pass in the rows."

[[ban]]
id = "old-fetch"
names = ["src.db.fetch"]
message = "No."

[rules."local/no-db"]
only-in = ["src/web"]
```

```python src/__init__.py
```

```python src/db.py
def fetch(): ...
```

```python src/main.py
from .db import fetch
fetch()  #! local/old-fetch
```

```python src/web/__init__.py
```

```python src/web/page.py
from .. import db  #! local/no-db
from ..db import fetch  #! local/no-db
fetch()  #! local/old-fetch
db.fetch()  #! local/old-fetch
```

```python src/web/other.py
from src.db import fetch  #! local/no-db
fetch()  #! local/old-fetch
```

## A package in `src` beside an `__init__.py` that does not belong there

The package is `shop`, and the bans name it so.

```toml
select = []

[[ban]]
id = "no-db"
names = ["shop.db"]
message = "No."
```

```python src/__init__.py
```

```python src/shop/__init__.py
```

```python src/shop/db.py
```

```python src/shop/core.py
from . import db  #! local/no-db
from .db import connect  #! local/no-db
from shop.db import connect  #! local/no-db
```

## A banned module under another name

Tests can import a package through `src`, and a script finds the file beside it. Another file can have the same name.

```toml
select = []

[[ban]]
id = "no-db"
names = ["shop.db"]
message = "No."
```

```python src/shop/__init__.py
```

```python src/shop/db/__init__.py
```

```python src/shop/db/rows.py
```

```python tests/test_db.py
from src.shop.db import connect  #! local/no-db
from src.shop import db, dbx  #! local/no-db
import src.shop.db.rows as rows  #! local/no-db
import missing.db
```

```python web/db.py
```

```python web/run.py
import db
from .db import connect
from db import other
```

## The file beside a script is the banned module

```toml
select = []

[[ban]]
id = "no-db"
names = ["tools.db"]
message = "No."
```

```python tools/db.py
def connect(): ...
```

```python tools/run.py
import db  #! local/no-db
from db import connect  #! local/no-db
```

## A function in a submodule that the file does not import itself

The code works, because something else has imported the submodule. What the package itself calls `store` is not the module.

```toml
select = []

[[ban]]
id = "through-package"
names = ["unittest.mock.patch", "importlib.util.find_spec", "shop.states.DONE", "shop.store.connect"]
message = "No."
```

```python shop/__init__.py
store = open("a")
```

```python shop/states.py
DONE = 1
```

```python shop/store.py
def connect(): ...
```

```python
import importlib
import unittest
import shop as s

@unittest.mock.patch("a")  #! local/through-package
def check(): ...
importlib.util.find_spec("a")  #! local/through-package
s.states.DONE  #! local/through-package
s.states.OTHER
s.store.connect()
def show(unittest): unittest.mock.patch("a")
```

## A name that a package imports only when it is needed

`shop.Box` works, although nothing defines it, so it is compared by import name.

```toml
select = []

[[ban]]
id = "old-box"
names = ["shop.Box"]
message = "No."
```

```python shop/__init__.py
import importlib
_LAZY = {"Box": "shop.box"}

def __getattr__(name):
    return getattr(importlib.import_module(_LAZY[name]), name)
```

```python shop/box.py
class Box: ...
```

```python shop/lid.py
from . import Box
class Lid(Box): ...  #! local/old-box
```

```python
import shop
from shop import Box as B
shop.Box()  #! local/old-box
B()  #! local/old-box
shop.Boxes
def pack(shop): return shop.Box
```

## A module with a stub beside it

An import leads to the stub, and code in the module to the module itself.

```toml
select = []

[[ban]]
id = "old-run"
names = ["tool.Tool.run", "tool.helper"]
message = "Use `start`."
```

```python tool.pyi
def helper() -> None: ...
class Tool:
    def run(self) -> None: ...
```

```python tool.py
def helper(): ...
class Tool:
    def run(self): ...
    def twice(self):
        self.run()  #! local/old-run
        helper()  #! local/old-run
class Other:
    def run(self): ...
    def twice(self): self.run()
```

```python page.py
from tool import Tool, helper
Tool().run()  #! local/old-run
helper()  #! local/old-run
```

## A folder called `src` without an `__init__.py` that the bans take for a package

```toml
select = []

[[ban]]
id = "no-db"
names = ["src.db"]
message = "No."
```

```python src/db.py
```

```python src/main.py
from .db import fetch  #! local/no-db
from src.db import save  #! local/no-db
```
