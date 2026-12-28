# Rules in Python

Each case has a rule that a project could want, and small versions of the code it met. The file with the rule is checked too.

```toml
select = []

[python-plugins]
paths = ["rules.py"]
```

## Text files that are opened without an encoding

Files are opened through functions, paths and `with` statements with several parts. The mode can be given by position
or by name, and `**options` may hold the encoding. A function that gets a second name is a use where that happens, and
not where the second name is called.

```python rules.py
from guardlint import rule


@rule(uses=["builtins.open", "pathlib.Path.open", "pathlib.Path.read_text"], help="Pass `encoding='utf-8'`.")
def text_has_encoding(use):
    """Bans text files without an encoding."""
    given = {argument.keyword for argument in use.arguments}
    is_binary = any("Literal" in (a.type or "") and "b" in a.text for a in use.arguments if a.text[0] in "'\"")
    is_open_ended = any(argument.text.startswith("**") for argument in use.arguments)
    if "encoding" not in given and not is_binary and not is_open_ended:
        yield f"`{use.text}` without an encoding"
```

```python
import io
from pathlib import Path


def load(menu: Path, spare: Path | None, *names, **options):
    with menu.open() as first, open(names[0], "rb") as second:  #! python/text-has-encoding "`menu.open`"
        print(first, second)
    with open(menu, *names, **options) as third:
        print(third)
    read = open  #! python/text-has-encoding "`open`"
    read(menu, mode="a")
    if spare:
        spare.read_text()  #! python/text-has-encoding
        spare.read_text(encoding="ascii")
    return [
        open(  #! python/text-has-encoding
            name,
            # The usual mode.
            "r",
        )
        for name in names
    ]


class Shelf:
    def open(self, door):
        return door


Shelf().open(io.StringIO())
```

## A clock without a time zone, called or handed on

`datetime.now` is often not called but handed on, as the default of a field. `use.is_call` tells the two apart.

```python rules.py
from guardlint import rule


@rule(uses=["datetime.datetime.now", "datetime.datetime.utcnow"], help="Use `datetime.now(timezone.utc)`.")
def aware_time(use):
    """Bans times without a zone."""
    if not use.is_call:
        return "handed on, so nothing passes a zone"
    if not use.arguments or use.arguments[0].text == "None":
        return "called without a zone"
    return None
```

```python
import datetime as clock
from dataclasses import dataclass, field
from datetime import datetime, timezone


@dataclass
class Order:
    placed: datetime = field(default_factory=datetime.now)  #! python/aware-time "handed on"
    due: datetime = field(default_factory=lambda: datetime.now(timezone.utc))

    def age(self, now=clock.datetime.now(tz=None)):  #! python/aware-time "called"
        return now - self.placed


class Stamp(datetime):
    pass


print(Stamp.now(), f"{datetime.utcnow():%H:%M}")  #! python/aware-time "called" #! python/aware-time "called"
print(datetime.now(timezone.utc), Order(datetime.max).due.now)  #! python/aware-time "handed on"
```

## Signals connected to a lambda that keeps its widget alive

Signals are attributes of the class, and the slot comes by position or by name. The rule reads the lambda from the syntax tree,
and yields the use where the type of the object is not known, so that the finding is only possible.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["ui.Signal.connect"], help="Connect a method.")
def no_lambda_slot(file):
    """Bans a lambda with `self` as a slot."""
    for use in file.uses:
        call = file.node(use)
        if not isinstance(call, ast.Call):
            continue
        for slot in [*call.args, *(word.value for word in call.keywords)]:
            names = {node.id for node in ast.walk(slot) if isinstance(node, ast.Name)}
            if isinstance(slot, ast.Lambda) and "self" in names:
                yield slot if use.certain else use, f"`{use.text}` keeps `self` alive"
```

```python ui.py
class Signal:
    def connect(self, slot, queued=False): ...


class Button:
    clicked = Signal()


class Tool(Button):
    toggled = Signal()
```

```python
from functools import partial

from ui import Button, Tool


class Panel:
    def __init__(self, tools: dict[str, Tool]):
        self.save = Button()
        self.save.clicked.connect(self.store)
        self.save.clicked.connect(lambda: print("saved"))
        self.save.clicked.connect(partial(self.store, "all"))
        self.save.clicked.connect(
            lambda _checked=False: self.store("all"),  #! python/no-lambda-slot "`self.save.clicked.connect`"
            queued=True,
        )
        for name, tool in tools.items():
            tool.clicked.connect(slot=lambda: self.store(name))  #! python/no-lambda-slot
        tools["zoom"].toggled.connect(lambda: self.store("zoom"))  #! python/no-lambda-slot "toggled.connect` keeps"

    def store(self, name=""):
        self.name = name

    def link(self, database):
        database.connect(lambda: self.store())  #! python/no-lambda-slot possible
```

## Numbers from the shared generator, but not from one with a seed

`random.random` is a method of a hidden object in the module. The same method of a generator that the code made is another matter.

```python rules.py
from guardlint import rule


@rule(uses=["random.random", "random.choice", "random.shuffle"], help="Take a `random.Random(seed)`.")
def no_shared_random(use):
    """Bans the shared generator."""
    yield f"`{use.name}` can't be repeated"
```

```python
import random
from random import choice as pick


class Dealer:
    def __init__(self, seed: int):
        self.random = random.Random(seed)

    def deal(self, cards: list[str], key=random.random):  #! python/no-shared-random
        self.random.shuffle(cards)
        self.random.random()
        random.shuffle(cards)  #! python/no-shared-random "`random.shuffle`"
        return pick(cards), self.random.choice(cards)  #! python/no-shared-random "`random.choice`"
```

## Comparing decimal numbers with ==

A rule can ask for operators by the name of their method. Such a use is no call, and its text is the whole comparison.

```python rules.py
from guardlint import rule


@rule(uses=["builtins.float.__eq__"], unknown=False, help="Use `math.isclose`.")
def no_exact_float(use):
    """Bans `==` between decimal numbers."""
    yield f"{use.text}, {use.is_call}, {len(use.arguments)}"
```

```python
def settle(price: float, paid: float, count: int, note):
    if price == paid:  #! python/no-exact-float "price == paid, False, 0"
        return True
    if count == 3 or note == price:
        return False
    return [row for row in (1.5, 2.5) if row / 2 == paid]  #! python/no-exact-float "row / 2 == paid"
```

## A function that changes the list it was given

The rule goes from the call out to the function, and compares the object with the function's own parameters.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(
    uses=["builtins.list.sort", "builtins.list.append", "builtins.dict.update"],
    unknown=False,
    help="Work on a copy.",
)
def keeps_arguments(file):
    """Bans changing an argument in place."""
    for use in file.uses:
        call = file.node(use)
        if not isinstance(call, ast.Call) or not isinstance(call.func.value, ast.Name):
            continue
        for around in file.parents(use):
            if isinstance(around, (ast.FunctionDef, ast.AsyncFunctionDef)):
                if call.func.value.id in {given.arg for given in around.args.args}:
                    yield use, f"`{around.name}` changes `{call.func.value.id}`"
                break
```

```python
class Rows(list[int]):
    pass


def rank(scores: list[int], best: Rows, limits: dict[str, int] | None = None):
    scores.sort()  #! python/keeps-arguments "`rank` changes `scores`"
    best.append(1)  #! python/keeps-arguments "changes `best`"
    if limits is not None:
        limits.update(low=0)  #! python/keeps-arguments "changes `limits`"
    fresh = list(scores)
    fresh.append(2)

    def inner(seen: list[int]):
        scores.append(3)
        seen.append(4)  #! python/keeps-arguments "`inner` changes `seen`"

    return inner


async def collect(queue: list[int], other):
    queue.append(other.sort())  #! python/keeps-arguments "`collect`"
```

## Tests that check nothing

Such a rule is about what is missing, so it needs no name. The settings say where it applies. An `assert` in a function
inside the test doesn't count.

```toml
select = []

[python-plugins]
paths = ["lint"]

[rules."python/tests-check-something"]
only-in = ["tests"]
```

```python lint/rules.py
import ast

from guardlint import file_rule

from ._walk import own_nodes


@file_rule(help="Check the result.")
def tests_check_something(file):
    """Bans a test without a check."""
    for node in ast.walk(file.tree):
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) or not node.name.startswith("test"):
            continue
        texts = [ast.unparse(inside) for inside in own_nodes(node) if isinstance(inside, (ast.Assert, ast.Call))]
        if not any(text.startswith(("assert", "pytest.raises", "self.assert")) for text in texts):
            yield node, f"`{node.name}` checks nothing"
```

```python lint/_walk.py
import ast


def own_nodes(function):
    for node in ast.iter_child_nodes(function):
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
            yield node
            yield from own_nodes(node)
```

```python tests/test_oven.py
import pytest


@pytest.mark.slow
@pytest.mark.parametrize("heat", [1, 2])
def test_warms(heat):  #! python/tests-check-something "`test_warms`"
    print(heat)


async def test_bakes():
    async with open("oven") as oven:
        assert oven


def test_burns():
    with pytest.raises(ValueError):
        int("x")


class TestDoor:
    def test_opens(self):  #! python/tests-check-something "`test_opens`"
        def check(door):
            assert door

        return check

    def test_shuts(self):
        self.assertTrue(True)
```

```python oven.py
def test_heat():
    return 5
```

## State that all instances share

The rule yields the statement, also when it takes several lines or stands in a class inside a function.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(help="Set it in `__init__`, or mark it with `ClassVar`.")
def no_shared_state(file):
    """Bans a list, dictionary or set as an attribute of a class."""
    for node in ast.walk(file.tree):
        for part in node.body if isinstance(node, ast.ClassDef) else ():
            if isinstance(part, ast.Assign) and isinstance(part.value, (ast.List, ast.Dict, ast.Set)):
                yield part, f"`{ast.unparse(part.targets[0])}` is shared by every `{node.name}`"
```

```python
from typing import ClassVar


class Cart:
    items = []  #! python/no-shared-state "`items` is shared by every `Cart`"
    kinds: ClassVar[list[str]] = []
    sizes = ("s", "m")

    def __init__(self):
        self.lines = {}


def make():
    class Shelf:
        prices = {  #! python/no-shared-state "every `Shelf`"
            "tea": 2,
        }

    return Shelf
```

## Several rules in one file, one of which looks at the file with the rules

Without `exclude`, the rules are checked as well. Names in the strings of a rule, such as those in `uses`, are not uses.

```python rules.py
from guardlint import file_rule, rule

PRINTS = ["builtins.print", "pprint.pprint"]


@rule(uses=PRINTS, help="Use the logger.", bad=["print(1)"], good=["input()"])
def no_print(use):
    """Bans printing."""
    yield f"`{use.text}` writes to the screen"


@rule(uses=["builtins.input", *PRINTS], help="Keep it out of the library.")
def no_terminal(use):
    """Bans the terminal."""
    if use.name not in PRINTS:
        yield f"`{use.text}` waits for someone"


@file_rule(help="Say what the file is for.")
def has_docstring(file):
    """Asks for a docstring."""
    if not file.source.startswith('"""'):
        print(file.path)  #! python/no-print
        yield 1, f"{file.path} has none"


#
```

```python
"""Asks for a name."""
name = input("Who? ")  #! python/no-terminal
print(name)  #! python/no-print
```

```expected
rules.py:1 python/has-docstring "rules.py has none"
```

## A record that reaches a log through a union, a subclass or an option

`argument.classes` answers for the object itself. Text made from it, a list of it, its class, and a class with the same name
from elsewhere are other things.

```python rules.py
from guardlint import rule


@rule(
    uses=["logging.Logger.info", "logging.Logger.exception"],
    classes=["people.Guest", "builtins.dict"],
    unknown=False,
    help="Log the number of the guest.",
)
def no_guest_in_log(use):
    """Bans a guest in the log."""
    for argument in use.arguments:
        if "people.Guest" in argument.classes:
            place = argument.keyword or ("unpacked" if argument.text.startswith("*") else "by position")
            yield f"`{argument.text}`, {place}, {len(argument.classes)}"
```

```python people.py
class Guest:
    number = 1


class Regular(Guest):
    def greet(self, log): ...


class Account(dict[str, int], Guest): ...
```

```python other.py
class Guest: ...
```

```python
import logging
from typing import Annotated, Optional

import other
from people import Account, Guest, Regular

log = logging.getLogger(__name__)


class Waiter:
    log = logging.getLogger("waiter")

    def __init__(self, table: "Optional[Guest]", helper=None):
        self.table = table
        self.helper = helper

    def serve(self, found: Regular | str, seen: Annotated[Guest, "now"], *rest: Guest, **named: Guest):
        self.log.info("%s", self.table)  #! python/no-guest-in-log "`self.table`, by position, 1"
        self.log.info("%s", found, extra=named)  #! python/no-guest-in-log "`found`"
        log.exception("late", exc_info=Account())  #! python/no-guest-in-log "`Account()`, exc_info, 2"
        log.info(seen or "nobody")  #! python/no-guest-in-log "`seen or "nobody"`"
        log.info("%s %s", rest[0], named["host"])  #! python/no-guest-in-log "rest[0]" #! python/no-guest-in-log "host"
        if isinstance(self.helper, Guest):
            log.info(self.helper)  #! python/no-guest-in-log "`self.helper`"
        if not isinstance(found, Guest):
            log.info(found)
        log.info(f"{seen.number} {seen}", str(seen), [seen], Guest, other.Guest(), self.helper)
```

## Options that are passed on, in the order they are written

A wrapper passes on `*args` and `**kwargs`. The stars belong to the text, `keyword` is empty, and an argument by position may follow a named one.

```python rules.py
from guardlint import rule


@rule(uses=["net.fetch", "net.Client.send"], help="Pass `timeout=`.")
def has_timeout(use):
    """Asks for a time limit."""
    if use.is_call and all(argument.keyword != "timeout" for argument in use.arguments):
        yield " ".join(f"{argument.keyword}:{argument.text}" for argument in use.arguments) or "no arguments"
```

```python net.py
def fetch(*parts, **options): ...


class Client:
    def send(self, *parts, **options): ...


class Retrying(Client):
    def twice(self, *parts, **options):
        super().send(*parts, **options)  #! python/has-timeout "None:*parts None:**options"
        Client.send(self, timeout=None)
```

```python
from net import Retrying, fetch as get


def ask(client: Retrying, urls, *parts, **options):
    get(verify=False, *parts)  #! python/has-timeout "verify:False None:*parts"
    get(*urls[1:], *parts, **{"timeout": 1}, **options)  #! python/has-timeout "None:*urls[1:] None:*parts None:**{"timeout": 1} None:**options"
    client.send((url for url in urls))  #! python/has-timeout "None:(url for url in urls)"
    client.send()  #! python/has-timeout "no arguments"
    client.send("a", timeout=(1, 2))
    return map(get, urls)
```

## A decorator with brackets and one without

`@cached` hands the function over, and `@cached(...)` is a call. Both are found, also on a method and a class, and
the node around each is what they decorate. A finding there is on the line with `def` or `class`.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["store.cached"], help="Give it a size.")
def cache_has_size(file):
    """Asks for the size of a cache."""
    for use in file.uses:
        around = next(file.parents(use))
        if isinstance(around, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            if not any(argument.keyword == "size" for argument in use.arguments):
                yield around, f"{around.name}, {use.is_call}"
```

```python store.py
def cached(function=None, *, size=0):
    return function or cached
```

```python
import store
from store import cached


@cached
class Menu:  #! python/cache-has-size "Menu, False"
    @property
    @store.cached()
    def soups(self):  #! python/cache-has-size "soups, True"
        return cached(self.salads)

    @cached(size=8)
    def salads(self):
        @store.cached
        async def fresh():  #! python/cache-has-size "fresh, False"
            return 1

        return fresh
```

## A task that nobody keeps

The statement around the call shows whether its result is used. Python may throw away a task that nothing refers to.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["asyncio.create_task", "asyncio.TaskGroup.create_task"], help="Keep the task.")
def keep_task(file):
    """Bans a task that nothing refers to."""
    for use in file.uses:
        if use.name == "asyncio.create_task" and use.is_call and isinstance(next(file.parents(use)), ast.Expr):
            yield use, f"`{use.text}` starts a task that may vanish"
```

```python
import asyncio
from asyncio import create_task as start


async def boil(): ...


async def cook(tasks: set):
    asyncio.create_task(boil())  #! python/keep-task "`asyncio.create_task`"
    tasks.add(start(boil()))
    start(boil()).add_done_callback(tasks.discard)
    pan = asyncio.create_task(
        boil(),
    )
    async with asyncio.TaskGroup() as group:
        group.create_task(boil())
    if tasks:
        await pan; start(boil(), name="é")  #! python/keep-task "`start`"
    (start)(boil())  #! python/keep-task "`start`"
```

## A method on an object that nothing is known about

The same rule twice. By default it also hears of objects without a known type, and its finding is only possible. With `unknown=False` it
doesn't. A function of a module is never mistaken for a method.

```python rules.py
from guardlint import rule

METHODS = ["ledger.Book.close", "ledger.audit"]


@rule(uses=METHODS, help="Use `with`.")
def no_close(use):
    """Bans closing a book by hand."""
    yield f"`{use.text}` {use.certain}"


@rule(uses=METHODS, unknown=False, help="Use `with`.")
def no_sure_close(use):
    """The same, for books only."""
    yield f"`{use.text}` {use.certain}"
```

```python ledger.py
class Book:
    def close(self): ...


def audit(): ...
```

```python
from ledger import Book


def end(book: Book, other, door: list[int]):
    book.close()  #! python/no-close "True" #! python/no-sure-close "True"
    other.close()  #! python/no-close possible "False"
    other.audit()
    door.close()
```

## Findings at an argument, a name in an import, a handler and a parameter

A rule can yield any node that has a position. The finding is on its line, not on the first line of the statement.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(help="")
def odd_parts(file):
    """Points at parts of statements."""
    for node in ast.walk(file.tree):
        if isinstance(node, ast.keyword) and node.arg == "colour":
            yield node, "a keyword"
        if isinstance(node, ast.alias) and node.asname == node.name:
            yield node, "an import"
        if isinstance(node, ast.ExceptHandler) and node.type is None:
            yield node, "a handler"
        if isinstance(node, ast.arg) and node.arg == "l":
            yield node, "a parameter"
```

```python
from os import (
    path,
    sep as sep,  #! python/odd-parts "an import"
)


def paint(
    size,
    *,
    l=1,  #! python/odd-parts "a parameter"
):
    try:
        print(
            path,
            colour=size,  #! python/odd-parts "a keyword"
        )
    except ValueError:
        return sep
    except:  #! python/odd-parts "a handler"
        return lambda l: l  #! python/odd-parts "a parameter"
```

## Writing to the environment, not reading it

A use of a name that is not called says nothing about what happens to it. The nodes around it do.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["os.environ"], help="Pass `env=` to the program.")
def no_environment_change(file):
    """Bans changing the environment."""
    for use in file.uses:
        around = next(file.parents(use))
        if isinstance(around, ast.Subscript) and not isinstance(around.ctx, ast.Load):
            yield use, f"`{ast.unparse(around)}` changes it"
        elif isinstance(around, ast.Attribute) and around.attr in {"update", "setdefault", "pop"}:
            yield use, f"`.{around.attr}` changes it"
```

```python
import os
from os import environ as env

os.environ["THREADS"] = "1"  #! python/no-environment-change "THREADS"
env.setdefault("COLOUR", env.get("TERM", ""))  #! python/no-environment-change "setdefault"
if "HOME" in os.environ and env["HOME"]:
    del env["HOME"], os.environ.copy()["HOME"]  #! python/no-environment-change "HOME"
env["PATH"] += os.pathsep + env["EXTRA"]  #! python/no-environment-change "PATH"


class Fake:
    environ = {}


Fake.environ["THREADS"] = "2"
```

## Two files with rules that share a helper, which has a rule of its own

A file whose name starts with `_` is not a list of rules, but a rule that others import from it does run, and only once.
Importing a function is not a use of it.

```toml
select = []
exclude = ["lint"]

[python-plugins]
paths = ["lint"]

[rules."python/no-exit"]
allow-in = ["main.py"]
```

```python lint/_common.py
from guardlint import rule

STOPS = ("sys.exit", "os.abort")


@rule(uses=STOPS, help="Raise an error.")
def no_exit(use):
    """Bans ending the program."""
    return f"`{use.name}` ends the program"
```

```python lint/first.py
from guardlint import rule

from ._common import no_exit

RULES = [no_exit]


@rule(uses=["builtins.quit"], help="Raise an error.")
def no_quit(use):
    """Bans `quit`."""
    return [f"`{use.text}` is for the prompt"]
```

```python lint/second.py
from guardlint import file_rule

from . import _common


@file_rule(uses=_common.STOPS, help="Import `sys` instead.")
def exit_by_module(file):
    """Asks for the name of the module."""
    return [(use, f"write `{use.name}`") for use in file.uses if use.text != use.name]
```

```python
import sys
from sys import exit

if len(sys.argv) > 3:
    sys.exit(2)  #! python/no-exit "`sys.exit` ends the program"
if len(sys.argv) > 2:
    exit()  #! python/exit-by-module "write `sys.exit`" #! python/no-exit
quit()  #! python/no-quit
```

```python main.py
import sys

sys.exit(0)
```

## An exception for one of two rules on the same line

A comment lets one rule pass, and the other still reports the line. A finding inside a call that takes several lines belongs to its own line.

```python rules.py
import ast

from guardlint import file_rule, rule


@rule(uses=["builtins.eval"], help="Use `ast.literal_eval`.")
def no_eval(use):
    """Bans `eval`."""
    yield f"`{use.text}` runs text"


@file_rule(help="Name the number.")
def no_magic_number(file):
    """Bans large numbers without a name."""
    for node in ast.walk(file.tree):
        if isinstance(node, ast.Constant) and isinstance(node.value, int) and node.value > 99:
            yield node, f"{node.value} has no name"
```

```python
eval("1")  # guardlint: ignore[python/no-eval] the text is ours
eval("2", {}, {"limit": 100})  # guardlint: ignore[python/no-eval] the text is ours  #! python/no-magic-number
# guardlint: ignore[python/no-magic-number] the sizes come from the maker
print(
    200,
    300,
)
print(
    400,  # guardlint: ignore[python/no-magic-number] the size comes from the maker
    500,  #! python/no-magic-number "500"
)
```

## A name in quotes in a type

A name inside a string is a use of its own, and `file.node` gives the string. So a rule can tell types from code that runs.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["decimal.Decimal"], help="Use `Money`.")
def no_decimal(file):
    """Bans plain decimals."""
    for use in file.uses:
        yield use, f"{use.text} in {type(file.node(use)).__name__}"
```

```python
from typing import TYPE_CHECKING, cast

if TYPE_CHECKING:
    from decimal import Decimal


def total(prices: "list[Decimal]", tax: "Decimal | None" = None) -> "str":  #! python/no-decimal "in Constant" #! python/no-decimal "in Constant"
    print("Decimal", tax)
    return cast("Decimal", sum(prices))  #! python/no-decimal "in Constant"
```

## An override that forgets the method of its parent

Widgets have to pass some events on to their parent class. The rule looks for a use inside each override, through `super()` or
by the name of the class.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["ui.Window.on_close"], help="Call `super().on_close(event)`.")
def passes_close_on(file):
    """Asks an override of `on_close` to call the one of its parent."""
    calls = {id(around) for use in file.uses if use.is_call and use.certain for around in file.parents(use)}
    for node in ast.walk(file.tree):
        if isinstance(node, ast.ClassDef) and node.bases:
            for part in node.body:
                if isinstance(part, ast.FunctionDef) and part.name == "on_close" and id(part) not in calls:
                    yield part, f"`{node.name}` keeps the event"
```

```python ui.py
class Window:
    def on_close(self, event): ...


class Dialog(Window):
    def show(self): ...
```

```python
import ui
from ui import Dialog


class Editor(Dialog):
    def on_close(self, event):
        if event:
            super().on_close(event)


class Viewer(Dialog):
    def on_close(self, event):  #! python/passes-close-on "`Viewer` keeps the event"
        event.window.on_close(event)
        return super().on_close


class Player(ui.Window):
    def on_close(self, event):
        ui.Window.on_close(self, event)


class Door:
    def on_close(self, event):
        print(event)
```

## A notebook

Lines count through all the cells with code, one after the other, and a rule about files sees them as one file.

```toml
select = []
include = ["report.ipynb"]

[python-plugins]
paths = ["rules.py"]
```

```python rules.py
import ast

from guardlint import file_rule, rule


@rule(uses=["builtins.print"], help="End the cell with the value.")
def no_print(use):
    """Bans printing."""
    yield f"`{use.arguments[0].text}` is printed"


@file_rule(uses=["builtins.print"], help="Name it.")
def no_lambda(file):
    """Bans a named lambda."""
    for node in ast.walk(file.tree):
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Lambda):
            yield node, f"line {node.lineno} of {len(file.lines)}, with {len(file.uses)} uses"
```

```json report.ipynb
{"cells": [
 {"cell_type": "markdown", "metadata": {}, "source": ["# print(0)"]},
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["size = 1\n", "print(size)"]},
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["grow = lambda x: x + size\n", "print(grow(2))"]}
], "metadata": {"language_info": {"name": "python"}}, "nbformat": 4, "nbformat_minor": 5}
```

```expected
report.ipynb:2 python/no-print "`size` is printed"
report.ipynb:3 python/no-lambda "line 3 of 4, with 2 uses"
report.ipynb:4 python/no-print "`grow(2)`"
```

## A file that Python can't read, and a rule that only looks around each use

Python gives up at 200 brackets inside each other, and guardlint does not. The rule never names `file.tree`, but needs it all
the same, so the file must not look clean.

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["time.sleep"], help="Use `await asyncio.sleep(...)`.")
def no_blocking(file):
    """Bans blocking calls in `async` functions."""
    for use in file.uses:
        for parent in file.parents(use):
            if isinstance(parent, ast.AsyncFunctionDef):
                yield use, f"`{use.text}` blocks the event loop"
                break
```

```python
import time


async def wait():
    time.sleep(1)


DEEP = (((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((1)))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))  #! guardlint/not-checked "`python/no-blocking` could not check this file"
```

## Classes with a second name, and classes made by a call

A project keeps an old name with `Old = New`, and the standard library has `IOError` and `threading.Lock`. A rule may use either name.

```python rules.py
from guardlint import rule


@rule(uses=["builtins.print"], classes=["shop.Old", "shop.Point", "builtins.IOError", "threading.Lock"], help="")
def shows(use):
    """Shows classes."""
    for argument in use.arguments:
        if argument.classes:
            yield f"{argument.text}: {argument.classes[0]}"
```

```python shop.py
from collections import namedtuple


class New: ...


Old = New
Point = namedtuple("Point", "x y")
```

```python
import threading

from shop import New, Point


class Corner(Point): ...


print(New())  #! python/shows "New(): shop.Old"
print(Point(1, 2))  #! python/shows "Point(1, 2): shop.Point"
print(Corner(1, 2))  #! python/shows "shop.Point"
print(OSError("x"))  #! python/shows "builtins.IOError"
print(threading.Lock())  #! python/shows "threading.Lock"
print(New, (1, 2), threading.RLock())
```

## A named tuple is a tuple, a function is a function

What an argument is an instance of is not always written down. A lambda counts where it stands, and a value that is only known to be
callable does not count.

```python rules.py
from guardlint import rule


@rule(
    uses=["builtins.print"],
    classes=["builtins.tuple", "builtins.dict", "types.FunctionType", "types.MethodType", "types.ModuleType", "builtins.type"],
    help="",
)
def shows(use):
    """Shows classes."""
    for argument in use.arguments:
        yield f"{argument.text}: {' '.join(argument.classes)}."
```

```python
import math
from collections import namedtuple
from collections.abc import Callable
from typing import NamedTuple, TypedDict

Size = namedtuple("Size", "width height")


class Spot(NamedTuple):
    x: int


class Near(Spot): ...


class Corner(namedtuple("Corner", "x y")): ...


class Edge(NamedTuple("Edge", [("x", int)])): ...


class Other(type("Made", (), {})): ...


class Row(TypedDict):
    x: int


def draw(then: Callable[[], int], row: Row, kind: type[Spot]):
    print(then)  #! python/shows "then: ."
    print(row)  #! python/shows "row: builtins.dict."
    print(kind)  #! python/shows "kind: builtins.type."


print(Spot(1))  #! python/shows "Spot(1): builtins.tuple."
print(Near(1))  #! python/shows "Near(1): builtins.tuple."
print(Corner(1, 2))  #! python/shows "Corner(1, 2): builtins.tuple."
print(Edge(1))  #! python/shows "Edge(1): builtins.tuple."
print(Other())  #! python/shows "Other(): ."
print(Size(1, 2))  #! python/shows "Size(1, 2): builtins.tuple."
print(Spot(1)._asdict)  #! python/shows "Spot(1)._asdict: types.MethodType."
print(draw)  #! python/shows "draw: types.FunctionType."
print(lambda: 1)  #! python/shows "lambda: 1: types.FunctionType."
print(len)  #! python/shows "len: ."
print("x".join)  #! python/shows "join: ."
print(math)  #! python/shows "math: types.ModuleType."
print(Spot)  #! python/shows "Spot: builtins.type."
print(1)  #! python/shows "1: ."
```

## A notebook with lines for the shell and for IPython

Python can't read `!ls` or `%matplotlib inline`, but the rest of the notebook is still checked. Each such command is `...` in the tree,
`size?` is `size`, and `file.source` keeps them as they are.

```toml
select = []
include = ["report.ipynb"]

[python-plugins]
paths = ["rules.py"]
```

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["builtins.print"], help="Name it.")
def no_lambda(file):
    """Bans lambda, and prints in a loop."""
    for use in file.uses:
        if any(isinstance(around, ast.For) for around in file.parents(use)):
            yield use, f"a print in {len(file.lines)} lines"
    for node in ast.walk(file.tree):
        if isinstance(node, ast.Lambda):
            yield node, "a lambda"
        if isinstance(node, ast.Constant) and node.value is ...:
            yield node, file.lines[node.lineno - 1].strip()
```

```json report.ipynb
{"cells": [
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["%matplotlib inline\n", "size = 1"]},
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["for name in 'é':\n", "    names = !ls \\\n", "        -a\n", "    !é\n", "    print(names)"]},
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["size?\n", "grow = lambda x: x + size"]}
], "metadata": {"language_info": {"name": "python"}}, "nbformat": 4, "nbformat_minor": 5}
```

```expected
report.ipynb:1 python/no-lambda "%matplotlib inline"
report.ipynb:4 python/no-lambda "names = !ls"
report.ipynb:6 python/no-lambda "!é"
report.ipynb:7 python/no-lambda "a print in 9 lines"
report.ipynb:9 python/no-lambda "a lambda"
```

## A notebook whose only special lines ask for help

`size?` shows what `size` is. The question mark is all that Python can't read, also after brackets on several lines and with more code behind it.

```toml
select = []
include = ["help.ipynb"]

[python-plugins]
paths = ["rules.py"]
```

```python rules.py
import ast

from guardlint import file_rule


@file_rule(uses=["builtins.print"], help="End the cell with the value.")
def no_print(file):
    """Bans printing."""
    for use in file.uses:
        yield file.node(use), ast.unparse(file.node(use))
```

```json help.ipynb
{"cells": [
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["x = [1]\n", "x?; print(1), print(2)"]},
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["x.copy??\n", "x[\n", "  0\n", "]?; print(3)\n", "print(4)"]}
], "metadata": {"language_info": {"name": "python"}}, "nbformat": 4, "nbformat_minor": 5}
```

```expected
help.ipynb:2 python/no-print "print(1)"
help.ipynb:2 python/no-print "print(2)"
help.ipynb:6 python/no-print "print(3)"
help.ipynb:7 python/no-print "print(4)"
```

## A notebook with a command that goes on after an old line end

Some files end lines with a lone `\r`. It counts as a line for Python too, so what follows stays on its line.

```toml
select = []
include = ["old.ipynb"]

[python-plugins]
paths = ["rules.py"]
```

```python rules.py
from guardlint import file_rule


@file_rule(uses=["builtins.print"], help="End the cell with the value.")
def no_print(file):
    """Bans printing."""
    for use in file.uses:
        yield file.node(use), f"line {file.node(use).lineno} of {len(file.lines)}"
```

```json old.ipynb
{"cells": [
 {"cell_type": "code", "execution_count": null, "metadata": {}, "outputs": [], "source": ["!ls \\\r  -a\r", "print(1)\n", "print(2)"]}
], "metadata": {"language_info": {"name": "python"}}, "nbformat": 4, "nbformat_minor": 5}
```

```expected
old.ipynb:3 python/no-print "line 3 of 4"
old.ipynb:4 python/no-print "line 4 of 4"
```
