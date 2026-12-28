# Files

Which files are checked, how they are read, and what a name means that comes from another file. Where a case
is about reading alone, the rule is a ban on `getattr`.

```toml
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
```

## A notebook with magics, shell commands and questions about an object

Notes that install something, time a line and look at an object stay checked. A finding has the line that it
would have if all code cells were one file, magics included.

```toml
include = ["notes.ipynb"]
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
```

```json notes.ipynb
{
 "cells": [
  {"cell_type": "code", "metadata": {}, "execution_count": 1, "outputs": [],
   "source": ["%matplotlib inline\n", "!pip install -q pandas\n", "%load_ext autoreload"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 2, "outputs": [],
   "source": ["names = !ls *.csv\n", "here = %pwd\n", "len?\n", "?len\n", "len??\n", "getattr(here, 'title')"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 3, "outputs": [],
   "source": ["for name in names:\n", "    !head -1 {name}\n", "    %timeit -n 1 len(name)\n", "    getattr(name, 'title')"]}
 ],
 "metadata": {},
 "nbformat": 4,
 "nbformat_minor": 2
}
```

```expected
notes.ipynb:9 local/dynamic
notes.ipynb:13 local/dynamic
```

## A notebook with text, raw and empty cells between the code

Text and raw cells have no lines, and an empty code cell has one. Python code that is quoted in the text or was printed is not
checked.

```toml
include = ["notes.ipynb"]
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
```

```json notes.ipynb
{
 "cells": [
  {"cell_type": "markdown", "metadata": {}, "source": ["# Rainfall\n", "getattr(1, 'text')"]},
  {"cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": ["x = 1"]},
  {"cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": []},
  {"cell_type": "raw", "metadata": {}, "source": ["getattr(1, 'raw')"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 4,
   "outputs": [{"name": "stdout", "output_type": "stream", "text": ["getattr(1, 'output')\n"]}],
   "source": "getattr(x, 'real')"}
 ],
 "metadata": {},
 "nbformat": 4,
 "nbformat_minor": 5
}
```

```expected
notes.ipynb:3 local/dynamic
```

## A cell that runs another language, and one that is only timed

`%%bash` hands the whole cell to another program, but `%%time` and `%%capture` run it as Python.

```toml
include = ["notes.ipynb"]
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
```

```json notes.ipynb
{
 "cells": [
  {"cell_type": "code", "metadata": {}, "execution_count": 1, "outputs": [],
   "source": ["%%bash\n", "for f in *.csv; do\n", "  getattr(1, 'shell')\n", "done"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 2, "outputs": [],
   "source": ["%%html\n", "<b>getattr(1, 'page')</b>"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 3, "outputs": [],
   "source": ["%%time\n", "getattr(1, 'timed')"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 4, "outputs": [],
   "source": ["%%capture out\n", "getattr(1, 'captured')"]}
 ],
 "metadata": {},
 "nbformat": 4,
 "nbformat_minor": 2
}
```

```expected
notes.ipynb:2 local/dynamic
notes.ipynb:4 local/dynamic
```

## A name that one cell imports and a later one uses

A notebook is one program. An exception in it covers its own line, not the same code in the next cell. A
semicolon at the end hides the output, and `await` needs no function around it.

```toml
include = ["notes.ipynb"]
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
```

```json notes.ipynb
{
 "cells": [
  {"cell_type": "code", "metadata": {}, "execution_count": 1, "outputs": [],
   "source": ["from builtins import getattr as look"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 2, "outputs": [],
   "source": ["look(1, 'a')  # guardlint: ignore[local/dynamic] shows what this does"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 3, "outputs": [],
   "source": ["look(1, 'a');"]},
  {"cell_type": "code", "metadata": {}, "execution_count": 4, "outputs": [],
   "source": ["await look(1, 'b')"]}
 ],
 "metadata": {},
 "nbformat": 4,
 "nbformat_minor": 2
}
```

```expected
notes.ipynb:3 local/dynamic
notes.ipynb:4 local/dynamic
```

## A notebook for another language

It says so in its details. Its code is not Python with mistakes, so nobody is asked to correct it.

```toml
include = ["trend.ipynb", "a.py"]
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
```

```json trend.ipynb
{
 "cells": [
  {"cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [],
   "source": ["x <- c(1, 2)\n", "y <- x %>% sum()"]},
  {"cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": ["getattr(x, 'y')"]}
 ],
 "metadata": {"kernelspec": {"display_name": "R", "language": "R", "name": "ir"}, "language_info": {"name": "R"}},
 "nbformat": 4,
 "nbformat_minor": 2
}
```

```python
getattr(1, "real")  #! local/dynamic
```

## One file for Python 2 does not stop the others

Old demos keep the `print` statement, octal numbers and backticks. Each such file is one finding, on the first line that
can't be read, and what it does is not checked.

```python demo/show.py
value = getattr(1, "real")
print "value:", value  #! guardlint/syntax-error "not checked"
```

```python demo/mode.py
import os
os.chmod("log", 0644)  #! guardlint/syntax-error
```

```python demo/text.py
label = `42`  #! guardlint/syntax-error
```

```python demo/new.py
print("value:", getattr(1, "real"))  #! local/dynamic
```

## A template that is not Python yet

A project generator keeps files with blanks in them. A blank inside a string is plain text, so that
file is checked like any other.

```python template/main.py
from {{ package }} import run  #! guardlint/syntax-error "not checked"

run()
```

```python template/settings.py
NAME = "{{ package }}"
print(getattr(NAME, "title"))  #! local/dynamic
```

## Code with the marks of a merge that is not finished

The marks are on lines of their own, and the first one is where reading stops.

```python
def area(width: int, height: int) -> int:
<<<<<<< HEAD  #! guardlint/syntax-error
    return width * height
=======
    return height * width
>>>>>>> feature
```

## Code for the newest Python

A library may support old versions and still have one file for new ones. All of it is read, also inside a template string
and an f-string that uses its own quotes again.

```python
type Rows[T] = list[T]


def show[T](rows: Rows[T]) -> str:
    try:
        return f"{getattr(rows, "title")}"  #! local/dynamic
    except* ValueError:
        pass
    page = t"{getattr(rows, 'title')}"  #! local/dynamic
    match rows:
        case [first, *_] if getattr(first, "ok"):  #! local/dynamic
            pass
    return str(page)
```

## Names that became keywords in some places

`match`, `case` and `type` are still names, and old code uses them as such.

```python
import re

match = re.match("a", "abc")
type = "text"
case = {"type": type}
if match:
    print(match.group(), case[type], getattr(match, type))  #! local/dynamic
```

## Code that can be read but not compiled

An exercise with `return` outside of a function, or a `break` outside of a loop, is an error for Python. What is wrong around it
is found all the same.

```python
value = getattr(1, "real")  #! local/dynamic
if value:
    return getattr(1, "imag")  #! local/dynamic
break
```

## A module of the project that is called like one of Python's

Many packages have a `logging.py` or a `json.py` of their own. Inside the package, `import logging` is still Python's.

```toml
select = []
[[ban]]
id = "logger"
names = ["logging.getLogger"]
message = "Use `app.logging.logger_for`."
```

```python app/__init__.py
```

```python app/logging.py
import logging


def getLogger(name: str) -> logging.Logger:
    return logging.getLogger(f"app.{name}")  #! local/logger
```

```python app/views.py
import logging as python_logging

from app import logging
from .logging import getLogger

logging.getLogger("views")
getLogger("views")
python_logging.getLogger("views")  #! local/logger
```

## Folders without an `__init__.py`

A package under `src` works without one, for full names, relative ones and the tests beside it.

```toml
select = []
[[ban]]
id = "load"
names = ["shop.stock.load"]
message = "Use `shop.api`."
```

```python src/shop/stock.py
def load() -> list[str]: ...
def save() -> None: ...
```

```python src/shop/pages/overview.py
from shop import stock
from ..stock import load, save

load()  #! local/load
save()
stock.load()  #! local/load
```

```python tests/test_stock.py
import shop.stock


def test_load() -> None:
    assert shop.stock.load() == []  #! local/load
```

## Two packages in one repository that share a name

`shop` has a part in each folder and no `__init__.py`. Both parts are found once `src` lists their folders.

```toml
select = []
src = ["packages/core/src", "packages/extra/src"]
[[ban]]
id = "load"
names = ["shop.stock.load", "shop.gifts.wrap"]
message = "Use `shop.api`."
```

```python packages/core/src/shop/stock.py
def load() -> list[str]: ...
```

```python packages/extra/src/shop/gifts.py
from shop.stock import load


def wrap() -> list[str]:
    return load()  #! local/load "shop.stock.load"
```

```python packages/core/tests/test_all.py
from shop import gifts, stock

stock.load()  #! local/load "shop.stock.load"
gifts.wrap()  #! local/load "shop.gifts.wrap"
```

## Scripts that import what lies beside them

Python looks in the folder of the script first. Two folders may each have a `helpers.py`, and only one of them
is banned.

```toml
select = []
[[ban]]
id = "fetch"
names = ["tools.helpers.fetch"]
message = "Use the client."
```

```python tools/helpers.py
def fetch() -> str: ...
```

```python tools/run.py
import helpers
from helpers import fetch as get

if __name__ == "__main__":
    get()  #! local/fetch
    helpers.fetch()  #! local/fetch
```

```python demos/helpers.py
def fetch() -> str: ...
```

```python demos/run.py
from helpers import fetch

fetch()
```

## A command without an extension

What is in `bin` runs Python by its first line, and uses the package under `src`. The shell script and the list beside it
are not Python.

```toml
select = []
[[ban]]
id = "main"
names = ["shop.cli.main"]
message = "Use `python -m shop`."
```

```python src/shop/__init__.py
```

```python src/shop/cli.py
def main() -> int: ...
```

```python src/shop/__main__.py
from .cli import main

raise SystemExit(main())  #! local/main
```

```text bin/shop
#!/usr/bin/env python3
import sys
from shop.cli import main

sys.exit(main())
```

```text bin/deploy
#!/bin/sh
exec python -c 'from shop.cli import main; main()'
```

```text bin/commands
from shop.cli import main
main()
```

```expected
bin/shop:5 local/main
```

## Files and folders whose names can't be imported

Numbered steps, dashes and dots are common for scripts and migrations. Nothing can import them by name, and they are checked.

```python steps/01_clean.py
getattr(1, "a")  #! local/dynamic
```

```python my-tools/re-run.py
getattr(1, "a")  #! local/dynamic
```

```python v1.2/start here.py
getattr(1, "a")  #! local/dynamic
```

## A stub that says what an untyped module returns

The code has no types, and the `.pyi` file beside it does. The stub counts for whoever imports the module.

```toml
select = []
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with connection:`."
```

```python store.py
import sqlite3


def connect(path):
    return CACHE.setdefault(path, sqlite3.connect(path))


CACHE = {}
```

```python store.pyi
import sqlite3

def connect(path: str) -> sqlite3.Connection: ...
```

```python
import store

store.connect("a.db").commit()  #! local/commit
```

## A package that loads its parts when they are needed

The `__init__.py` fills itself in while it runs, so only the stub beside it says where the names come from.

```toml
select = []
[[ban]]
id = "blur"
names = ["pictures.filters._blur.blur"]
message = "Use `pictures.smooth`."
```

```python pictures/__init__.py
```

```python pictures/filters/__init__.py
import lazy_loader

__getattr__, __dir__, __all__ = lazy_loader.attach_stub(__name__, __file__)
```

```python pictures/filters/__init__.pyi
from ._blur import blur
from ._edge import edge

__all__ = ["blur", "edge"]
```

```python pictures/filters/_blur.py
def blur(image: list[int]) -> list[int]: ...
```

```python pictures/filters/_edge.py
def edge(image: list[int]) -> list[int]: ...
```

```python
from pictures import filters
from pictures.filters import blur

blur([1])  #! local/blur
filters.blur([1])  #! local/blur
filters.edge([1])
```

## Copied and generated code that is left out still defines its names

Nothing in `exclude` is reported, but a function in there can be banned everywhere else.

```toml
exclude = ["app/_vendor", "**/*_pb2.py", "**/migrations"]
select = []
[[ban]]
id = "dynamic"
names = ["builtins.getattr"]
message = "Use the attribute."
[[ban]]
id = "raw"
names = ["app._vendor.http.send"]
message = "Use `app.client`."
```

```python app/_vendor/http.py
def send(url: str) -> str:
    return getattr(url, "text")
def ping() -> str:
    return send("/")
```

```python app/orders/order_pb2.py
getattr(1, "a")
```

```python app/orders/migrations/0001_start.py
getattr(1, "a")
```

```python app/orders/migrations_guide.py
getattr(1, "a")  #! local/dynamic
```

```python app/_vendored.py
from app._vendor import http

http.ping()
http.send("/")  #! local/raw
```

## A few files and folders to check, out of many

The rest is not reported, but what it defines is known.

```toml
include = ["app", "setup.py"]
select = []
[[ban]]
id = "commit"
names = ["sqlite3.Connection.commit"]
message = "Use `with connection:`."
```

```python app/save.py
from lib.db import connect

connect().commit()  #! local/commit
```

```python lib/db.py
import sqlite3


def connect() -> sqlite3.Connection:
    connection = sqlite3.connect("a.db")
    connection.commit()
    return connection
```

```python setup.py
from lib import db

db.connect().commit()  #! local/commit
```

```python apps.py
from lib import db

db.connect().commit()
```

## Each layer has names of its own that it may not use

One rule for each folder, and `*` for the packages of a repository. A folder whose name only starts the same is another folder.

```toml
select = []
[[ban]]
id = "model-stays-pure"
names = ["sqlite3", "tkinter"]
message = "Pass the data in."
[[ban]]
id = "view-asks-the-model"
names = ["sqlite3", "shop.store"]
message = "Go through the view model."
[rules."local/model-stays-pure"]
only-in = ["parts/*/shop/model"]
allow-in = ["parts/*/shop/model/files.py"]
[rules."local/view-asks-the-model"]
only-in = ["**/view"]
```

```python parts/main/shop/model/stock.py
import sqlite3  #! local/model-stays-pure
import tkinter.font  #! local/model-stays-pure
```

```python parts/main/shop/model/files.py
import sqlite3
```

```python parts/main/shop/model_tests/test_stock.py
import sqlite3
```

```python parts/main/shop/view/window.py
import sqlite3  #! local/view-asks-the-model
import tkinter
```

```python parts/main/shop/viewmodel/window.py
import sqlite3
import tkinter
```

```python parts/extra/shop/model/deep/gifts.py
from tkinter import ttk  #! local/model-stays-pure
```
