# Comments

```toml
select = ["comments"]
```

## The many ways to write a to-do

Old scripts write it without a space, with a name, with two signs, or in lower case.

```python
#TODO check the units  #! comments/no-unfinished "“TODO”"
## TODO check them twice  #! comments/no-unfinished
# todo(ann) ask about the units  #! comments/no-unfinished "“todo”"
# @todo ask again  #! comments/no-unfinished
rows = 3  #FIXME: count them  #! comments/no-unfinished "“FIXME”"
# See the TODOs in the manual  #! comments/no-unfinished "“TODOs”"
# Todo: ask who wrote this  #! comments/no-unfinished "“Todo”"
# fixme later  #! comments/no-unfinished "“fixme”"
# FixMe: broken  #! comments/no-unfinished "“FixMe”"
# todo: for now  #! comments/no-unfinished "“todo”" #! comments/no-unfinished "“for now”"
# todo (ann): ask again  #! comments/no-unfinished "“todo”"
# todo -- ask again  #! comments/no-unfinished "“todo”"
# todo—ask again  #! comments/no-unfinished "“todo”"
# Todo - ask again  #! comments/no-unfinished "“Todo”"
# todo : ask again  #! comments/no-unfinished "“todo”"
size = 4  # noqa: E501  # todo: ask  #! comments/no-unfinished "“todo”"
size = 5  # noqa: E501  # todo  #! comments/no-unfinished "“todo”"
# The FIXMEs, HACKS and temporary fixes  #! comments/no-unfinished "“FIXMEs”" #! comments/no-unfinished "“HACKS”" #! comments/no-unfinished "“temporary fixes”"
```

## A section with to-dos in a docstring

Google's style and Sphinx have one. In lower case, the same line describes a parameter.

```python
def show(todo):
    """Show it.

    Args:
        todo: What to show.
        #todo and #done: Tags.

    Todo:  #! comments/no-unfinished "“Todo”"
        * Colours

    .. todo:: Sizes  #! comments/no-unfinished "“todo”"
    """


def hide():
    """Todo: hide it."""  #! comments/no-unfinished "“Todo”"


def close():
    r"""Todo: close it."""  #! comments/no-unfinished "“Todo”"
```

## A program about to-do lists

Names that only hold the word, and text that the program uses, are not comments about the code.

```python
# TodoList keeps todo_items in the order of my_todo
# Todo list, with every todo: done or not
# todo-list and todo.txt are names of files
# todo items are sorted by date
# See https://example.org/#todo
# todo el texto means "all the text" in Spanish
class TodoList:
    title = "TODO"
    hint: str = """TODO: buy milk"""

    def show(self) -> str:
        print(f"TODO {self.title}")
        return "todo"
```

## Three words for the same thing in one comment

Each one is a finding, so that none is left when the first is gone.

```python
# XXX TODO FIXME choose another key  #! comments/no-unfinished "XXX" #! comments/no-unfinished "TODO" #! comments/no-unfinished "FIXME"
key = "a"
```

## Comments between the parts of a statement

Notes stand beside an argument, an entry, a decorator or a link of a chain, not only above a statement.

```python
order = place(
    "tea",
    2,  # TODO: read the number from the form  #! comments/no-unfinished
    # legacy shops need the name  #! comments/no-compat
    shop="corner",
)
prices = {
    "tea": 3,  # previously 2  #! comments/no-change-notes
}


@register  # for now  #! comments/no-unfinished
def total(
    order,  # no longer a list  #! comments/no-change-notes
):
    return (
        order.lines
        # HACK: the first line is a title  #! comments/no-unfinished
        .skip(1)
    )
```

## Code that was commented out

The wording in it counts, also behind a second sign.

```python
# price = legacy.price(order)  #! comments/no-compat
# price = 3  # TODO: ask the shop  #! comments/no-unfinished
price = 4
```

## Strings that stand alone, wherever they are

A string below an attribute documents it, and one in the middle of a function is a comment in all but name.

```python
class Shop:
    size = 3
    """Number of shelves, under its legacy name."""  #! comments/no-compat

    async def open(self):
        r"""Always open for now."""  #! comments/no-unfinished
        if self.size:
            '''
            for shelf in self.shelves:
                shelf.fill()  # TODO  #! comments/no-unfinished
            '''
```

## Text that is not a docstring

An f-string and bytes are never a docstring, and a string that is passed on or returned is data.

```python
def label(shop):
    f"""TODO {shop}"""
    b"TODO"
    shop.rename("""
        # TODO
        legacy
    """)
    return "no longer open"
```

## The line of the wording in a long docstring

The finding is where the words are, not where the docstring starts.

```python
def price(order):
    """Add up the lines.

    Args:
        order: What was ordered. A plain list is
            accepted for backwards compatibility.  #! comments/no-compat

    Returns:
        The sum. Tax is not implemented yet.  #! comments/no-unfinished
    """
```

## Words for keeping the old way

All of these say that something old stays.

```python
# Backward-compatible name  #! comments/no-compat "“Backward-compatible”"
Shelf = object
# An alias, kept for compatibility with the first shop  #! comments/no-compat "“kept for compatibility”"
Board = Shelf
# Needed for older versions of the till  #! comments/no-compat "“for older versions”"
Plank = Shelf
# This is a backwards-compat shim  #! comments/no-compat "“backwards-compat”"
Ledge = Shelf
```

## Words that only look like the old way

A change that breaks something is the opposite, and a name with an underscore is one word.

```python
# This is backwards incompatible, and compatible with nothing
# legacy_rows and LegacyShelf come from the till
# Goes backwards through the compat table
# Reads the older version first
legacy_rows = LegacyShelf().rows
```

## A legacy address in a link

A path is no excuse by itself. The help says to explain it in an exception.

```python
# See https://example.org/legacy/till.html  #! comments/no-compat
till = 1
# guardlint: ignore[comments/no-compat] the address of the manual
# See https://example.org/legacy/till.html
till = 2
```

## A log of changes at the top of a script

Old scripts record dates there. Who wrote it and when it began is not a change.

```python
#!/usr/bin/env python
# Author: Ann
# Created: 2019-03-01
# Updated: 2020-04-02  #! comments/no-change-notes "“Updated”"
# Changed: 2021-05-03, two tills  #! comments/no-change-notes "“Changed”"
import sys
```

## Verbs of change that do not start the comment

Only at the start do they tell about an edit. Elsewhere they mostly tell what the program does.

```python
# Rows are added and removed by the till
rows = []
# The till moved: tell the shop
moved = True
# changed_rows holds what the till sent
changed_rows = []
# Added-by is a column of the table
column = "Added-by"
# Removed the shelf that is full  #! comments/no-change-notes
rows.pop()
```

## A label for an edit

With a colon and a capital letter, "Fixed" and "New" announce one. In lower case, they mostly label a value.

```python
# Fixed: an empty order is free  #! comments/no-change-notes "“Fixed” may"
price = 0
# NEW: tea  #! comments/no-change-notes "“NEW” may"
kinds = ["tea"]
shelves = 3  # FIXED: was one too few  #! comments/no-change-notes "“FIXED” may"
# Fixed width of a column
width = 12
# New: a customer who has not ordered yet  #! comments/no-change-notes "“New” may"
# Old: /tea
# New: /drinks/tea
# new: the till counted again
# fixed: nothing changes
# New customers pay first
state = "new"  # A state: New: or Fixed:
```

## What the code did at first

At the start of a comment, "formerly" is about the past. So is "originally" with a comma, "I", "this", "there" or "we" behind it.
Without those, it often says where the code is from.

```python
size = 3  # formerly shelf_size  #! comments/no-change-notes "“formerly” may"
# Formerly, tea was free  #! comments/no-change-notes "“Formerly” may"
# Originally, this was a list  #! comments/no-change-notes "“Originally” may"
shelves = {}
# Originally we sorted by price  #! comments/no-change-notes "“Originally” may"
# Originally written by Ann
# Originally from the first shop
# Formerly-rented rooms
# The shop that was originally here
rooms = []
```

## What this now does

"This now returns" compares with an earlier version, wherever it stands. "We now use" is as often a step of a calculation.

```python
def order(tea):
    """Order tea.

    This now returns a number.  #! comments/no-change-notes "“This now returns”"
    Of all the shops, this now  #! comments/no-change-notes "“this now accepts”"
    accepts milk. This now
    and then closes.
    """
    # An order, but this now handles milk too  #! comments/no-change-notes "“this now handles”"
    # We now use the sum from above
    # The row that it now takes
    # This now is the last row
    return tea
```

## Notes on versions in the middle of a docstring

Sphinx puts them below a parameter or in a list. Only what is indented below the note belongs to it.

```python
def order(tea, milk=None):
    """Order tea.

    :param tea: How many cups.

        .. versionchanged:: 2.1
           A word is no longer accepted.

           Previously, that meant one cup.

        Zero cups no longer fail.  #! comments/no-change-notes
    :param milk: Whether to add milk.

        .. deprecated:: 2.2 It was replaced by sugar.

    The till is no longer used.  #! comments/no-change-notes
    """
```

## A note on a version whose text is not indented

Sphinx does not take such text as a part of the note, and neither does the rule.

```python
def order(tea):
    """Order tea.

    .. versionchanged:: 2.1

    A word is no longer accepted.  #! comments/no-change-notes
    """
```

## A note on a version does not excuse other rules

The block says what changed. Work that is not finished and old ways that stay are still reported there.

```python
def order(tea):
    """Order tea.

    .. versionchanged:: 2.1
       A word is no longer accepted, except for legacy tills.  #! comments/no-compat
       Milk is not yet implemented.  #! comments/no-unfinished
    """
```

## Phrases that say the work is not finished

They count in any case. In place of "for now", some write "for the time being".

```python
# In a real implementation this would ask the till  #! comments/no-unfinished "“In a real implementation”"
price = 3
# A real implementation would add tax  #! comments/no-unfinished "“real implementation would”"
total = price
# Temporary workaround until the till is fixed  #! comments/no-unfinished "“Temporary workaround”"
total += 1
# One shop for the time being  #! comments/no-unfinished "“for the time being”"
shops = 1
# Discounts are Not Yet Implemented  #! comments/no-unfinished "“Not Yet Implemented”"
discount = 0
```

## Words that only sometimes mean unfinished work

They describe files, tests, templates and other people's mistakes at least as often, so the rule leaves them alone.

```python
def test_order(shop):
    """Order through a stubbed till, in a temporary directory."""
    # The {name} placeholder is filled in by the till
    # A dummy value, because the till is temporarily shut
    # Workaround for a mistake in the till
    # Refunds are not implemented in the base class
    # The address is https://example.org/xxx/till, and nobody can hack it
    shop.order("{name}", 0)
```

## A project where a phrase means something else

Two ordinary phrases are allowed, and the same words elsewhere are still found.

```toml
select = ["comments/no-unfinished"]
[rules."comments/no-unfinished"]
allow = ["open for now", "for now, the shop"]
```

```python
def unpack(box):
    """Unpack where the shop is open
    for now, or Open  For now.

    The name is made up for now.  #! comments/no-unfinished
    """
    # Good enough for now, as long as it is open for now  #! comments/no-unfinished
    # Lists who is reopen for now  #! comments/no-unfinished
```

## Wording behind the comment of another tool

The reason for leaving code out of the coverage is written for people, so it counts.

```python
def open_till():
    return None  # pragma: no cover - legacy tills only  #! comments/no-compat


def close_till():
    return None  # noqa: RET501  # returns nothing for now  #! comments/no-unfinished
```

## Wording that goes on in the next line of a docstring

Where an editor broke the line makes no difference. An empty line ends the sentence.

```python
def price(order):
    """Add up the lines.

    A plain list is still accepted, for backwards  #! comments/no-compat "“backwards compatibility”"
    compatibility with the first till, which is no  #! comments/no-change-notes "“no longer”"
    longer sold.

    Tax is not  #! comments/no-unfinished
    implemented yet.

    Returned if the answer is no

    longer texts are cut.
    """
```
