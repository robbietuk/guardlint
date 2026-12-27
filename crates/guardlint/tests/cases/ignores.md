# Exceptions in comments

```toml
select = ["attributes/no-dynamic-access"]
```

## Exceptions among the comments of other tools

A line can carry instructions for several tools, in any order.

```python
def read(row, name):
    a = getattr(row, name)  # noqa: B009  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    b = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access] name is a column  # noqa: B009
    c = getattr(row, name)  # type: ignore[attr-defined] # pragma: no cover #guardlint:ignore[attributes/no-dynamic-access] name is a column
    # fmt: off
    # guardlint: ignore[attributes/no-dynamic-access] name is a column
    # pylint: disable-next=not-callable
    d = getattr(row, name)()
    return a, b, c, d
```

## A reason in the wrong place

What stands in front of the exception, or only tells another tool something, is not its reason.

```python
def read(row, name):
    a = getattr(row, name)  # name is a column  # guardlint: ignore[attributes/no-dynamic-access]  #! guardlint/bad-ignore "gives no reason"
    # name is a column
    # guardlint: ignore[attributes/no-dynamic-access]  #! guardlint/bad-ignore "gives no reason"
    b = getattr(row, name)
    c = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # noqa: B009  # pragma: no cover  #! guardlint/bad-ignore "gives no reason"
    return a, b, c
```

## Exceptions written as another tool would want them

A whole group, no brackets, or the word of another tool: the finding stays each time. All but the last also say what is wrong with the comment.

```python
def read(row, name):
    a = getattr(row, name)  # guardlint: ignore[attributes] name is a column  #! attributes/no-dynamic-access #! guardlint/bad-ignore "there is no rule `attributes`"
    b = getattr(row, name)  # guardlint: ignore name is a column  #! attributes/no-dynamic-access #! guardlint/bad-ignore "names no rule"
    c = getattr(row, name)  # guardlint: ignore[no-dynamic-access] name is a column  #! attributes/no-dynamic-access #! guardlint/bad-ignore "there is no rule `no-dynamic-access`"
    d = getattr(row, name)  # guardlint: noqa name is a column  #! attributes/no-dynamic-access
    return a, b, c, d
```

## Text that looks like an exception

In a string it is only text, on the same line and above.

```python
def read(row, name):
    note = "# guardlint: ignore[attributes/no-dynamic-access] name is a column"; a = getattr(row, name)  #! attributes/no-dynamic-access
    """
    # guardlint: ignore[attributes/no-dynamic-access] name is a column
    """
    return note, a, getattr(row, name)  #! attributes/no-dynamic-access
```

## An exception behind the bracket that opens a call

It is about its own line. The arguments below it have lines of their own.

```python
def read(row, name):
    getattr(row, name)(  # guardlint: ignore[attributes/no-dynamic-access] name is a column
        getattr(row, "id"),  #! attributes/no-dynamic-access
    )
    return (  # guardlint: ignore[attributes/no-dynamic-access] name is a column  #! guardlint/unused-ignore
        getattr(row, name)  #! attributes/no-dynamic-access
    )
```

## One link of a long chain

Queries are written with a link on each line, and an exception is about one of them.

```python
def search(query, table, name):
    return (
        query.select(getattr(table, "id"))  #! attributes/no-dynamic-access
        .where(getattr(table, name) == 1)  # guardlint: ignore[attributes/no-dynamic-access] name is a column
        # guardlint: ignore[attributes/no-dynamic-access] name is a column
        .order_by(getattr(table, name))
        .group_by(getattr(table, name))  #! attributes/no-dynamic-access
        .all()
    )
```

## Links that span lines

Behind the last bracket, an exception covers each link that this line closes, back to where the first one opened.

```python
def search(query, table, name):
    first = query.where(
        getattr(table, name)
    ).order_by(
        getattr(table, name)
    )  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    second = join(
        getattr(table, name),  #! attributes/no-dynamic-access
        query.where(
            getattr(table, name)
        ).all(),  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    )
    return first, second
```

## Entries of a dict

An entry that takes several lines is covered from the line where its bracket opened. Its neighbours are not.

```python
def describe(row, name):
    return {
        "a": getattr(row, name),  #! attributes/no-dynamic-access
        "b": getattr(row, name),  # guardlint: ignore[attributes/no-dynamic-access] name is a column
        "c": str(
            getattr(row, name),
        ),  # guardlint: ignore[attributes/no-dynamic-access] name is a column
        # guardlint: ignore[attributes/no-dynamic-access] name is a column
        "d": getattr(row, name),
        "e": getattr(row, name),  #! attributes/no-dynamic-access
    }
```

## The parts of a comprehension

Each line of it has its own exception.

```python
def pick(row, names):
    return [
        getattr(row, name)  #! attributes/no-dynamic-access
        for name in names
        if hasattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    ]
```

## Conditions joined by backslashes

Only the last line can end in a comment. The first line needs the exception above.

```python
def same(a, b, name):
    # guardlint: ignore[attributes/no-dynamic-access] name is a column
    if getattr(a, name) \
            and getattr(b, name) \
            and hasattr(b, name):
        return True
    return getattr(a, name) \
        or getattr(b, name) \
        or hasattr(b, name)  # guardlint: ignore[attributes/no-dynamic-access] name is a column
```

The lines after the first are covered from the end, and the first is not:

```expected
a.py:7 attributes/no-dynamic-access
```

## Headers in the middle of a statement

An `elif`, `except` or `case` has a header of its own, and the exception goes right above it.

```python
def read(row, name, kind):
    if kind == 1:
        a = 1
    # guardlint: ignore[attributes/no-dynamic-access] name is a column
    elif getattr(
        row, name
    ):
        a = getattr(row, name)  #! attributes/no-dynamic-access
    try:
        a = 2
    # guardlint: ignore[attributes/no-dynamic-access] the driver has its own errors
    except getattr(row, "Error"):
        a = getattr(row, name)  #! attributes/no-dynamic-access
    match kind:
        # guardlint: ignore[attributes/no-dynamic-access] name is a column
        case 2 if hasattr(row, name):
            a = 3
        case 3 if hasattr(row, name):  #! attributes/no-dynamic-access
            a = 4
    return a
```

## A function inside a decorated function

Wrappers look like this. An exception on the line of a decorator is about that line, and one above a function stops at its header.

```python
def keep(source):
    @wraps(getattr(source, "run"))  # guardlint: ignore[attributes/no-dynamic-access] source may be a partial
    def inner(row, name, default=getattr(source, "x")):  #! attributes/no-dynamic-access
        return getattr(row, name)  #! attributes/no-dynamic-access

    # guardlint: ignore[attributes/no-dynamic-access] source may be a partial
    @wraps(getattr(source, "run"))
    async def other(
        row,
        default=getattr(source, "x"),
    ) -> None:
        def innermost():
            return getattr(row, "y")  #! attributes/no-dynamic-access

    return inner, other
```

## The end of a long signature

A formatter puts the comment behind the return type, on the line that starts with the bracket.

```python
import settings


def open_shop(
    name: str,
    size: int = getattr(settings, "size"),
) -> dict[str, int]:  # guardlint: ignore[attributes/no-dynamic-access] settings are made at run time
    return getattr(settings, name)  #! attributes/no-dynamic-access
```

## Two statements on one line

There is only one place for a comment, so it covers both.

```python
def swap(row, a, b):
    x = getattr(row, a); y = getattr(row, b)  # guardlint: ignore[attributes/no-dynamic-access] both are columns
    if x: return getattr(row, b)  # guardlint: ignore[attributes/no-dynamic-access] b is a column
    return y
```

## A reason that goes on in the next comment

Only its first line is kept as the reason, but it still covers the statement below, also after an empty line.

```python
def read(row, name):
    # guardlint: ignore[attributes/no-dynamic-access] the name is a column, which
    # the caller has compared with the header of the table

    value = getattr(row, name)
    return value or getattr(row, name)  #! attributes/no-dynamic-access
```

## One of two rules is no longer needed

An exception for two rules has to shrink when one of them has nothing left to except.

```toml
select = ["attributes/no-dynamic-access", "typing/no-unexplained-ignore"]
```

```python
def read(row, name):
    a = getattr(row, name)  # type: ignore  # guardlint: ignore[attributes/no-dynamic-access, typing/no-unexplained-ignore] name is a column
    b = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access, typing/no-unexplained-ignore] name is a column  #! guardlint/unused-ignore "`typing/no-unexplained-ignore` no longer matches"
    c = getattr(row, name)  # type: ignore  # guardlint: ignore[attributes/no-dynamic-access] name is a column  #! typing/no-unexplained-ignore
    return a, b, c
```

## An exception at the top of a file for a rule about lines

Above the first code, it covers a whole file only for findings about the whole file. For others, it is about one statement.

```toml
select = ["attributes/no-dynamic-access", "structure/max-file-lines"]
[rules."structure/max-file-lines"]
max = 4
```

```python
#!/usr/bin/env python
# SPDX-License-Identifier: MIT
"""Reads rows."""  # guardlint: ignore[structure/max-file-lines] the table of columns is long

# guardlint: ignore[attributes/no-dynamic-access] the names are columns
import rows

a = getattr(rows, "a")  #! attributes/no-dynamic-access
```

The one for the attributes has nothing to cover:

```expected
a.py:5 guardlint/unused-ignore
```

## An error that is ignored on purpose

The finding is the line with `except`. An exception behind `pass` is on another line.

```toml
select = ["exceptions/no-swallowed-errors"]
```

```python
def clean(path):
    try:
        path.unlink()
    except FileNotFoundError:  # guardlint: ignore[exceptions/no-swallowed-errors] it may be gone already
        pass
    try:
        path.unlink()
    # guardlint: ignore[exceptions/no-swallowed-errors] it may be gone already
    except (
        FileNotFoundError,
        PermissionError,
    ):
        pass
    try:
        path.unlink()
    except FileNotFoundError:  #! exceptions/no-swallowed-errors
        pass  # guardlint: ignore[exceptions/no-swallowed-errors] it may be gone already  #! guardlint/unused-ignore
```

## Text in one part of a long query

Strings next to each other each have a line, and with it a place for an exception.

```toml
select = []
[[text]]
id = "no-star"
regex = "SELECT \\*"
in = "strings"
message = "Name the columns."
```

```python
def load(db):
    return db.run(
        "WITH a AS (SELECT * FROM rows) "  # guardlint: ignore[local/no-star] the view has two columns
        "SELECT * FROM a "  #! local/no-star
        "ORDER BY id"
    ) + db.run(
        """
        SELECT * FROM rows
        """,  # guardlint: ignore[local/no-star] the table has two columns
        """
        SELECT * FROM shops
        """,
    )
```

The last string has no exception of its own:

```expected
a.py:11 local/no-star
```

## A to-do that points to its issue

The exception can stand behind the comment that it is about, or above it, and covers no other.

```toml
select = ["comments/no-unfinished"]
```

```python
def ship(order):
    send(
        order,
        2,  # TODO: add the weight  # guardlint: ignore[comments/no-unfinished] https://example.org/issues/12
        # TODO: add the size  #! comments/no-unfinished
        fast=True,  # TODO: ask  # guardlint: ignore[comments/no-unfinished] planned in issue 13
    )
    # guardlint: ignore[comments/no-unfinished] planned in issue 14
    # TODO: print the label
    # TODO: print the bill  #! comments/no-unfinished
```

## A list of to-dos, each on a line of its own

An exception at the end of a comment is about that comment. The next to-do, and the code below, need their own.

```toml
select = ["comments/no-unfinished", "comments/no-compat"]
```

```python
# TODO: weigh the box  # guardlint: ignore[comments/no-unfinished] planned in issue 12
# TODO: print the bill  #! comments/no-unfinished
box = 1

# A legacy box  # guardlint: ignore[comments/no-compat] the name of a product
lid = 1  # legacy  #! comments/no-compat

# noqa: ERA001  # guardlint: ignore[comments/no-compat] the name of a product
tape = 1  # legacy
```

## A loop that ends with another loop

Both end on the same line, and the exception gives a reason for the inner one only.

```toml
select = []
[[pattern]]
id = "no-loop"
match = "for $X in $Y:\n    $$$_"
message = "Use an array."
```

```python
def paint(board):
    for row in board:  #! local/no-loop
        # guardlint: ignore[local/no-loop] a row has three cells
        for cell in row: cell.fill()


def wipe(board):
    for row in board:  #! local/no-loop
        for cell in row: cell.wipe()  # guardlint: ignore[local/no-loop] a row has three cells


def frame(board):
    for row in board:  #! local/no-loop
        for cell in row:
            cell.frame()  # guardlint: ignore[local/no-loop] a row has three cells


def clear(row):
    for cell in row:
        cell.clear()  # guardlint: ignore[local/no-loop] a row has three cells
```

## A call around another call

They are parts of one statement, so one exception at its end covers both.

```toml
select = []
[[pattern]]
id = "no-round"
match = "round($$$_)"
message = "Keep the digits."
```

```python
total = round(
    1 + round(2.5))  # guardlint: ignore[local/no-round] the till has no cents
```

## Instructions to other tools in place of a reason

What only a tool reads says nothing to a person. A reason can still stand behind it.

```python
def read(row, name):
    a = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # type: int  #! guardlint/bad-ignore
    b = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # pragma: allowlist secret  #! guardlint/bad-ignore
    c = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # cspell:ignore getattr  #! guardlint/bad-ignore
    d = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # noinspection PyBroadException,PyPep8  #! guardlint/bad-ignore
    e = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # NOSONAR  #! guardlint/bad-ignore
    f = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # type: dict[str, int] | None  #! guardlint/bad-ignore
    g = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # type: int  # name is a column
    h = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # NOSONAR name is a column
    return a, b, c, d, e, f, g, h
```

## A space in front of the rules

Other tools allow `# type: ignore [code]`, so people write it here too.

```python
def read(row, name):
    return getattr(row, name)  # guardlint: ignore [attributes/no-dynamic-access] name is a column
```

## Words in front of an exception that has a line to itself

It covers the statement below, whatever stands in front, as long as its rule finds nothing in the comment itself.

```toml
select = ["attributes/no-dynamic-access", "comments/no-compat"]
```

```python
def read(row, name):
    # pragma: no mutate  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    a = getattr(row, name)
    # mypy: disable-error-code="attr-defined"  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    b = getattr(row, name)
    # region read  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    c = getattr(row, name)
    # The name is a column.  # guardlint: ignore[attributes/no-dynamic-access] name is a column
    d = getattr(row, name)
    # A legacy row  # guardlint: ignore[attributes/no-dynamic-access, comments/no-compat] the name of a product
    return a, b, c, d, getattr(row, name)  # legacy  #! comments/no-compat
```

## Instructions with more than a word, and reasons that name a tool

```python
def read(row, name):
    a = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # type: "Row"  #! guardlint/bad-ignore
    b = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # pragma: no mutate  #! guardlint/bad-ignore
    c = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access]  # NOSONAR python:S100  #! guardlint/bad-ignore
    d = getattr(row, name)  # guardlint: ignore[attributes/no-dynamic-access] codespell: the word list needs it
    return a, b, c, d
```

## The same text in a line of code and in the comment behind it

One exception at the end of the line covers both.

```toml
select = []
[[text]]
id = "no-old-till"
regex = "old_till"
message = "Use the new one."
```

```python
import tills

till = tills.old_till  # old_till is slow  # guardlint: ignore[local/no-old-till] the new one is not here yet
```

## The banned word in the exception itself

The name of the rule and the reason are part of the exception, so they don't make it an exception for its own comment.

```toml
select = []
[[text]]
id = "no-print"
regex = '\bprint\b'
message = "Use the log."
```

```python
# noqa: T201  # guardlint: ignore[local/no-print] the output of the command
print("a")
# é pragma: no cover  # guardlint: ignore[local/no-print] this must print
print("b")
# Don't print twice  # guardlint: ignore[local/no-print] the word in a note
print("c")  #! local/no-print
```
