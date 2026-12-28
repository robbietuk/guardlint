# Patterns

```toml
select = []
```

## An array that is converted and kept under its own name

Common in numerical code. Only a conversion of the same thing counts, also when it is an attribute or an element.

```toml
select = []

[[pattern]]
id = "no-astype-onto-itself"
match = '$X = $X.astype($$$_)'
message = "Create the array with the right type."
```

```python
import numpy as np


def prepare(weights, scan, frames):
    weights = weights.astype(np.float32)  #! local/no-astype-onto-itself "`weights = weights.astype(np.float32)` has a banned shape"
    scan.data = scan.data.astype("uint8", copy=False)  #! local/no-astype-onto-itself
    frames[0] = frames[0].astype(float)  #! local/no-astype-onto-itself
    frames[1] = frames[0].astype(float)
    small = weights.astype(np.float16)
    weights = small = weights.astype(np.float16)
    return weights.astype(int)
```

## Counting in a dictionary by hand

The key and the dictionary each have to be the same in both places.

```toml
select = []

[[pattern]]
id = "use-counter"
match = '$D[$K] = $D.get($K, 0) + $N'
message = "Use `collections.Counter`."
```

```python
def tally(words, seen, other):
    for word in words:
        seen[word.kind] = seen.get(word.kind, 0) + 1  #! local/use-counter
        seen[word.kind] = seen.get(word.name, 0) + 1
        seen[word.kind] = other.get(word.kind, 0) + 1
        seen[word.kind] = seen.get(word.kind, 1) + 1
        seen[word.kind] = seen.get(word.kind) + 1
        seen[word.kind] = 1 + seen.get(word.kind, 0)
```

## A boolean mask on the array that it was made from

The first blank is used again inside the brackets, and the second is any limit.

```toml
select = []

[[pattern]]
id = "use-clip"
match = '$A[$A > $LIMIT] = $LIMIT'
message = "Use `np.minimum`."
```

```python
def limit(dose, mask, top):
    dose[dose > top] = top  #! local/use-clip
    dose[dose > 2 * top] = 2 * top  #! local/use-clip
    dose[mask > top] = top
    dose[dose >= top] = top
    dose[dose > top] = 0
    dose[(dose > top) & mask] = top
```

## A slice is compared by the ends that it has

A pattern with `:` is about the whole axis, not about part of it.

```toml
select = []

[[pattern]]
id = "no-bare-column"
match = '$TABLE[:, $COLUMN]'
message = "Give the columns names."
```

```python
def columns(table, start):
    first = table[:, 0]  #! local/no-bare-column
    span = table[:, 1:3]  #! local/no-bare-column
    late = table[start:, 0]
    every = table[::2, 0]
    deep = table[:, 0, 1]
    row = table[0, :]
    return first, span, late, every, deep, row
```

## A chain of comparisons is not a comparison of two

`a < b` is not in `a < b < c`, and `is not` is neither `is` nor `!=`.

```toml
select = []

[[pattern]]
id = "no-equal-none"
match = [
    '$X == None',
    '$X != None',
]
message = "Use `is None`."

[[pattern]]
id = "no-empty-range"
match = '$LOW < $_ < $LOW'
message = "This is never true."
```

```python
def check(low, high, value, sign):
    a = value == None  #! local/no-equal-none
    b = not (value.kind != None)  #! local/no-equal-none
    c = low == None == high
    d = value is None or value is not None
    e = None == value
    f = low < value < low  #! local/no-empty-range
    g = low < value < high
    h = low < value <= low
    return a, b, c, d, e, f, g, h
```

## A condition with more parts than the pattern names

`$$$_` between the operators takes any number of parts. Without it, the number has to be the same.

```toml
select = []

[[pattern]]
id = "no-always-true"
match = '$$$_ or True or $$$_'
message = "This is always true."

[[pattern]]
id = "one-isinstance"
match = 'isinstance($X, $_) or isinstance($X, $_)'
message = "Give `isinstance` a tuple."
```

```python
def choose(a, b, c):
    p = a or True  #! local/no-always-true
    q = a or b or True or c  #! local/no-always-true
    r = a and True
    s = a or (b and True)
    t = isinstance(a, int) or isinstance(a, str)  #! local/one-isinstance
    u = isinstance(a, int) or isinstance(b, str)
    v = isinstance(a, int) or isinstance(a, str) or c
    w = c and (isinstance(a, int) or isinstance(a, str))  #! local/one-isinstance
    return p, q, r, s, t, u, v, w
```

## A named argument among positional ones and unpacked ones

A program started through a shell. Only the argument with that name and value counts.

```toml
select = []

[[pattern]]
id = "no-shell"
match = 'subprocess.$F($$$_, shell=True)'
message = "Pass a list, without a shell."
```

```python
import subprocess


def start(command, options):
    subprocess.run(command, shell=True, check=True)  #! local/no-shell
    subprocess.Popen(  #! local/no-shell
        *command,
        env=None,
        shell=True,
        **options,
    )
    subprocess.run(command, shell=False)
    subprocess.run(command, options, True)
    subprocess.run(command, **options)
    subprocess.run(["shell=True"])
    command.run(shell=True)
```

## A query put together before it is run

`%` and `.format` in the first argument of a query, with or without parameters after it.

```toml
select = []

[[pattern]]
id = "no-built-query"
match = [
    '$C.execute($A % $B, $$$_)',
    '$C.execute($A.format($$$_), $$$_)',
    '$C.execute($A + $B, $$$_)',
]
message = "Pass the values as parameters."
```

```python
def find(cursor, table, key):
    cursor.execute("SELECT * FROM t WHERE k = '%s'" % key)  #! local/no-built-query
    cursor.execute("SELECT * FROM %s WHERE k = ?" % table, (key,))  #! local/no-built-query
    cursor.execute("SELECT * FROM {}".format(table))  #! local/no-built-query
    cursor.execute("SELECT * FROM " + table + " WHERE k = ?", (key,))  #! local/no-built-query
    cursor.execute("SELECT * FROM t WHERE k = %s", (key,))
    cursor.execute("SELECT * FROM t WHERE k = ?", (key % 10,))
    cursor.executemany("SELECT * FROM %s" % table, [])
```

## A lambda without parameters given to a signal

`lambda: ...` in a pattern says that there are no parameters. `lambda $$$_: ...` takes any.

```toml
select = []

[[pattern]]
id = "no-bare-lambda-slot"
match = '$SIGNAL.connect(lambda: $_)'
message = "The signal sends a value. Accept it."

[[pattern]]
id = "no-lambda-timer"
match = 'QTimer.singleShot($$$_, lambda $$$_: $_)'
message = "Connect a method."
```

```python
def wire(window, button, QTimer):
    button.clicked.connect(lambda: window.save())  #! local/no-bare-lambda-slot
    button.toggled.connect(lambda on: window.show_grid(on))
    button.toggled.connect(lambda *_: window.save())
    button.clicked.connect(window.save)
    QTimer.singleShot(0, lambda: window.save())  #! local/no-lambda-timer
    QTimer.singleShot(0, window, lambda w=window: w.save())  #! local/no-lambda-timer
    QTimer.singleShot(0, window.save)
```

## async makes another loop, with block and comprehension

For a function the pattern may leave `async` out, but not for these.

```toml
select = []

[[pattern]]
id = "no-read-loop"
match = '''
for $LINE in $FILE:
    $$$_
'''
message = "Read it at once."

[[pattern]]
id = "no-plain-lock"
match = '''
with $LOCK:
    $$$_
'''
message = "Use `async with`."

[[pattern]]
id = "no-copy-list"
match = '[$X async for $X in $_]'
message = "Return the generator."

[[pattern]]
id = "no-empty-body"
match = '''
def $F($$$_):
    ...
'''
message = "Write the body."
```

```python
async def drain(queue, lock, stream):
    async for item in queue:
        queue.keep(item)
    for item in stream:  #! local/no-read-loop
        queue.keep(item)
    async with lock:
        queue.clear()
    with lock:  #! local/no-plain-lock
        queue.clear()
    rows = [row async for row in stream]  #! local/no-copy-list
    return rows + [row for row in stream]


async def later(queue): ...  #! local/no-empty-body
```

## Waiting in a loop until something is set

A loop with exactly these parts, wherever the loop is.

```toml
select = []

[[pattern]]
id = "no-polling"
match = '''
while not $EVENT.is_set():
    $$$_
    await asyncio.sleep($_)
    $$$_
'''
message = "Wait for the event itself."
```

```python
import asyncio


async def watch(done, jobs):
    while not done.is_set():  #! local/no-polling
        await asyncio.sleep(0.1)
    if jobs:
        while not jobs.ready.is_set():  #! local/no-polling
            jobs.check()
            await asyncio.sleep(1)
            jobs.report()
    while not done.is_set():
        jobs.check()
    while not done.is_set():
        if jobs:
            await asyncio.sleep(1)
    while done.is_set():
        await asyncio.sleep(1)
```

## One more argument to gather

A starred argument is one argument, so a named one beside it makes another call.

```toml
select = []

[[pattern]]
id = "name-the-errors"
match = 'await asyncio.gather(*$JOBS)'
message = "Say what happens to errors."
```

```python
import asyncio


async def fetch(jobs, first):
    await asyncio.gather(*jobs)  #! local/name-the-errors
    await asyncio.gather(*[job() for job in jobs])  #! local/name-the-errors
    pages = (await asyncio.gather(*jobs))[0]  #! local/name-the-errors
    await asyncio.gather(*jobs, return_exceptions=True)
    await asyncio.gather(first, *jobs)
    await asyncio.gather(first)
    return pages, asyncio.gather(*jobs)
```

## A decorator with brackets is not the one without

`@fixture`, `@fixture()` and `@fixture(...)` are three shapes. `fixture($$$_)` takes the last two.

```toml
select = []

[[pattern]]
id = "no-shared-fixture"
match = '''
@pytest.fixture($$$_, scope="session")
def $F($$$_):
    $$$_
'''
message = "Make one for each test."

[[pattern]]
id = "no-called-fixture"
match = '''
@pytest.fixture()
def $F($$$_):
    $$$_
'''
message = "Leave out the brackets."
```

```python
import pytest


@pytest.fixture(autouse=True, scope="session")  #! local/no-shared-fixture
async def server(): ...


@pytest.fixture()  #! local/no-called-fixture
def client(server) -> str:
    return server.url


@pytest.fixture
def user(): ...


@pytest.fixture(scope="module")
def folder(): ...


class TestPage:
    @pytest.mark.slow  #! local/no-shared-fixture
    @pytest.fixture(scope="session")
    def page(self): ...
```

## A property that only passes on an attribute

The name after `self.` is a blank as well. One more statement, such as a docstring, makes another function.

```toml
select = []

[[pattern]]
id = "no-plain-getter"
match = '''
@property
def $F(self):
    return self.$NAME
'''
message = "Make the attribute public."
```

```python
class Lamp:
    @property  #! local/no-plain-getter
    def colour(self) -> str:
        return self._colour

    @property
    def power(self):
        return self._bulb.power

    @property
    def label(self):
        """What is printed on it."""
        return self._label

    def height(self):
        return self._height

    @height.setter
    def height(self, value):
        self._height = value
```

## Cleaning up in finally, whatever handles the errors

The pattern has no handler, so there may be some. The `finally` itself has to be there and hold only this.

```toml
select = []

[[pattern]]
id = "use-with-for-close"
match = '''
try:
    $$$_
finally:
    $X.close()
'''
message = "Use `with`."
```

```python
def copy(source, target):
    try:  #! local/use-with-for-close
        target.write(source.read())
    finally:
        source.close()
    try:  #! local/use-with-for-close
        target.write(b"end")
    except OSError as error:
        target.fail(error)
    finally:
        target.close()
    try:
        source.close()
    finally:
        target.flush()
        target.close()
    try:
        target.write(b"end")
    except OSError:
        target.close()
```

## Raising the caught error again by its name

The name after `as` has to be the one that is raised. `raise ... from ...` is another statement.

```toml
select = []

[[pattern]]
id = "use-bare-raise"
match = '''
try:
    $$$_
except $_ as $E:
    $$$_
    raise $E
'''
message = "Write `raise` alone."
```

```python
def load(path, log):
    try:  #! local/use-bare-raise
        return path.read_text()
    except (OSError, ValueError) as error:
        log.append(error)
        raise error
    try:
        return path.read_text()
    except OSError as error:
        raise log.wrap(error)
    try:
        return path.read_text()
    except OSError as error:
        raise error from None
    try:
        return path.read_text()
    except OSError:
        raise
```

## An optional import that leaves None behind

The module and the name that becomes `None` are the same blank, once as an import and once as a name.

```toml
select = []

[[pattern]]
id = "no-none-module"
match = '''
try:
    import $M
except ImportError:
    $M = None
'''
message = "Import it where it is needed."
```

```python
try:  #! local/no-none-module
    import cupy
except ImportError:
    cupy = None

try:
    import cupy
except ImportError:
    numpy = None

try:
    import cupy
except ImportError:
    cupy = None
    HAS_GPU = False

try:
    from cupy import fft
except ImportError:
    fft = None
```

## A name bound by the walrus operator in a condition

The pattern finds the assignment inside `if`, `while` and a comprehension, with or without brackets.

```toml
select = []

[[pattern]]
id = "no-walrus-match"
match = '($M := $R.match($$$_))'
message = "Match first, then test."
```

```python
import re


def scan(lines, rule):
    if found := rule.match(lines[0]):  #! local/no-walrus-match
        return found
    while (found := re.match("a", lines.pop())) is None:  #! local/no-walrus-match
        pass
    if found := rule.search(lines[0]):
        return found
    found = rule.match(lines[0])
    return [hit for line in lines if (hit := rule.match(line))]  #! local/no-walrus-match
```

## How an f-string shows its value

A format in the pattern has to be the same. Without one, `repr` and `=` are fine, but a format or other text is not.

```toml
select = []

[[pattern]]
id = "use-str"
match = 'f"{$X}"'
message = "Use `str`."

[[pattern]]
id = "no-two-decimals"
match = 'f"{$X:.2f}"'
message = "Use `format_price`."
```

```python
def show(price, name, width):
    a = f"{price}"  #! local/use-str
    b = f"{name!r}"  #! local/use-str
    c = f"{price:.2f}"  #! local/no-two-decimals
    d = f"{price:.3f}"
    e = f"{price:{width}}"
    f = f"{name}: "
    g = "{name}"
    h = f"{name=}"  #! local/use-str
    return a, b, c, d, e, f, g, h
```

## A match statement with one real case

Each case of the statement has to be in the pattern. A guard counts, and a blank can be any shape.

```toml
select = []

[[pattern]]
id = "use-if"
match = '''
match $_:
    case $_:
        $$$_
    case _:
        $$$_
'''
message = "Use `if`."
```

```python
def area(shape):
    match shape:  #! local/use-if
        case {"side": side, **rest}:
            return side**2 + len(rest)
        case _:
            return 0


def edges(shape):
    match shape:
        case [first, *_] if first:
            return 1
        case _:
            return 0


def corners(shape):
    match shape:
        case "square" | "kite":
            return 4
        case "triangle":
            return 3
        case _:
            return 0
```

## The names of what is caught in a case are compared

`*rest` and `**rest` each have a name. Another name is another shape.

```toml
select = []

[[pattern]]
id = "no-rest"
match = '''
match $_:
    case [$_, *rest]:
        $$$_
'''
message = "Name what is left."

[[pattern]]
id = "no-other"
match = '''
match $_:
    case {"kind": $_, **other}:
        $$$_
'''
message = "Name what is left."
```

```python
def head(items):
    match items:  #! local/no-rest
        case [first, *rest]:
            return first, rest


def tail(items):
    match items:
        case [first, *lines]:
            return first, lines


def kind(items):
    match items:  #! local/no-other
        case {"kind": "a" | "b", **other}:
            return other


def name(items):
    match items:
        case {"kind": str(), **options}:
            return options


def both(items):
    match items:
        case {"kind": str()}:
            return items
```

## A class with one base among others

The first pattern names two bases, the second only the metaclass. Others and the metaclass may be there, but not inside the brackets of a base.

```toml
select = []

[[pattern]]
id = "no-enum-text"
match = '''
class $C(str, Enum):
    $$$_
'''
message = "Use `StrEnum`."

[[pattern]]
id = "no-metaclass"
match = '''
class $C(metaclass=$M):
    $$$_
'''
message = "Use `__init_subclass__`."
```

```python
from enum import Enum


class Side(str, Enum):  #! local/no-enum-text
    LEFT = "left"


class Tagged(Side, str, Enum, boundary=None):  #! local/no-enum-text
    """More bases."""


class Turned(Enum, str): ...


class Size(Enum):
    SMALL = 1


class Made(dict[str, Enum]): ...


class Kept(Made, metaclass=Registry):  #! local/no-metaclass
    name: str
```

## A chain of calls over several lines

The chain is reported where it starts. A longer chain holds the shorter one.

```toml
select = []

[[pattern]]
id = "one-filter"
match = '$Q.filter($$$_).filter($$$_)'
message = "Use one `filter`."
```

```python
def recent(query, day):
    a = query.filter(open=True).filter(day=day)  #! local/one-filter
    b = (
        query.join("owner")  #! local/one-filter
        .filter(open=True)  # still open
        .filter(day=day)
        .order_by("day")
    )
    c = query.filter(open=True).order_by("day").filter(day=day)
    d = query.filter(query.filter(day=day))
    return a, b, c, d
```

## A rule with a list of patterns

Each pattern reports what it finds, and the first one does not hide the others.

```toml
select = []

[[pattern]]
id = "no-debug"
match = [
    'print($$$_)',
    'pprint.$F($$$_)',
    '$F("debug", $$$_)',
]
message = "Use the log."
```

```python
import pprint


def run(log, step):
    log("debug", step)  #! local/no-debug
    print(step, end="")  #! local/no-debug
    pprint.pp(step)  #! local/no-debug
    log("info", "debug")
    log.print(step)
    return pprint.PrettyPrinter
```

## A flag that can only be given by name

A `*` in the pattern makes the way a parameter is given count. Before it, a parameter may also be given by position.

```toml
select = []

[[pattern]]
id = "no-named-only-flag"
match = "def $F($$$_, *, $X=True, **$$$_): $$$_"
message = "Write two functions."

[[pattern]]
id = "no-flag-by-position"
match = "def $F($$$_, $X=True, *, $$$_): $$$_"
message = "Put a `*` before it."
```

```python
def draw(shape, filled=True): ...  #! local/no-flag-by-position


def paint(shape, *, filled=True): ...  #! local/no-named-only-flag


def trace(*shapes, filled=True, width=1): ...  #! local/no-named-only-flag


def fill(shape, filled=True, /, *, width=1): ...  #! local/no-flag-by-position


def erase(shape, filled, *, width=1): ...
```

## Any number of parameters after a star or before a slash

After a `*`, the blank takes what can only be given by name, and before a `/` what can only be given by position.

```toml
select = []

[[pattern]]
id = "only-names"
match = "def $F(self, *, $$$_): $$$_"
message = "Use a data class."

[[pattern]]
id = "only-positions"
match = "def $F($X, $$$_, /): $$$_"
message = "Let callers name them."
```

```python
class Lamp:
    def paint(self, *, colour, shine=1): ...  #! local/only-names

    def set(self, *, colour, **options): ...  #! local/only-names

    def turn(self, angle, axis): ...

    def move(self, *steps, fast): ...

    def bend(self, angle, *, axis): ...


def add(a, b, /): ...  #! local/only-positions


def take(a, b): ...


def drop(a, /, b): ...


def keep(*, b): ...
```

## Code that fits two patterns of one rule

It is one finding, whatever else is in the file.

```toml
select = []

[[pattern]]
id = "no-debug"
match = ['print($$$_)', '$F("debug", $$$_)']
message = "Use the log."
```

```python
print("debug", 1)  #! local/no-debug
print(2)  #! local/no-debug
```

## A with item whose value has a name

The pattern has no `as`, so there may be one.

```toml
select = []

[[pattern]]
id = "no-broad-raises"
match = '''
with pytest.raises(Exception):
    $$$_
'''
message = "Name the error."
```

```python
import pytest


def test_load(load):
    with pytest.raises(Exception):  #! local/no-broad-raises
        load("a")
    with pytest.raises(Exception) as caught:  #! local/no-broad-raises
        load("b")
    with pytest.raises(ValueError) as caught, pytest.raises(Exception):
        load("c")
    assert caught
```

## An elif is an if in the else before it

The branches after the `elif` belong to it.

```toml
select = []

[[pattern]]
id = "no-boolean-return"
match = '''
if $X:
    return True
else:
    return False
'''
message = "Return the condition."
```

```python
def is_open(door):
    if door.locked:
        return None
    elif door.handle:  #! local/no-boolean-return
        return True
    else:
        return False


def is_shut(door):
    if door.locked:
        return None
    elif door.handle:
        return True
    elif door.glass:  #! local/no-boolean-return
        return True
    else:
        return False
```

## The bound of a type parameter and its default

A `:` in the pattern is not a `=` in the code.

```toml
select = []

[[pattern]]
id = "no-int-bound"
match = "class $C[$T: int]: $$$_"
message = "Use `int` itself."
```

```python
class Box[T: int]: ...  #! local/no-int-bound


class Crate[T = int]: ...
```
