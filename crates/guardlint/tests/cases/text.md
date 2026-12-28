# Text rules

```toml
select = []
```

## A banner of dashes above a section

`^` is where the comment starts, so a comment after code counts too. A string is not a comment.

```toml
select = []

[[text]]
id = "no-banner"
regex = '''^#\s*[-=]{5,}'''
in = "comments"
message = "Remove it."
```

```python
# ----------------------------  #! local/no-banner
# Reading
# ----------------------------  #! local/no-banner
LINE = "# ------------"
size = 1  # ===== sizes =====  #! local/no-banner "`# =====` is banned text"
rate = 2  # from ----- to
#: ------
    # =======  #! local/no-banner
```

## The end of a comment

`$` is the end of the comment. A reason after it makes the comment fine.

```toml
select = []

[[text]]
id = "no-bare-pragma"
regex = '''pragma: no cover$'''
in = "comments"
message = "Say why it is not covered."
```

```python
def leave():  # pragma: no cover  #! local/no-bare-pragma
    raise SystemExit


def stop():  # pragma: no cover, needs a screen
    raise SystemExit  # see "pragma: no cover" above


text = "pragma: no cover"
```

## A comment is one line

A comment that goes on in the next line is another comment, so words on two lines are not found together. In the whole file they are.

```toml
select = []

[[text]]
id = "no-old-name"
regex = '''\bold\s*#?\s*scanner\b'''
in = "comments"
message = "Use its new name."

[[text]]
id = "no-old-name-anywhere"
regex = '''(?s)\bold.{1,4}scanner\b'''
message = "Use its new name."
```

```python
# This is the old scanner.  #! local/no-old-name #! local/no-old-name-anywhere
size = 1
# This is about the old  #! local/no-old-name-anywhere
# scanner.
rate = 2  # the scanner is old
```

## Words in strings of every kind

Bytes, raw strings, a type in quotes, and the parts of an f-string around and inside its brackets are strings. Names and comments are not.

```toml
select = []

[[text]]
id = "no-master"
regex = '''master'''
in = "strings"
message = "Say `main`."
```

```python
branch = "master"  #! local/no-master
raw = r"\master" + str(b"master")  #! local/no-master #! local/no-master
shown = f"to master {branch['master']} {branch}"  #! local/no-master #! local/no-master
kind: "master.Branch" = branch  #! local/no-master
master = branch  # master
wide = f"{master:>4}"
```

## A line inside a docstring

The finding is on the line that holds the words, not on the line where the string starts.

```toml
select = []

[[text]]
id = "no-param-style"
regex = '''^ *:param \w+:'''
in = "strings"
message = "Use the Google style."
```

```python
def turn(angle, axis):
    """Turn the picture.

    :param angle: in degrees  #! local/no-param-style
    See :param angle: above.
    :param axis: zero for the first  #! local/no-param-style
    """
    return angle, axis  # :param angle: no
```

## Quotes and spaces that are not ASCII

Word processors and chat windows put them into code. The line and the column are right after wide letters.

```toml
select = []

[[text]]
id = "no-smart-quotes"
regex = '''[‘’“”]'''
message = "Use straight quotes."

[[text]]
id = "no-hidden-space"
regex = '''[\x{00A0}\x{200B}\x{FEFF}]'''
in = "strings"
message = "Use a plain space."
```

```python
# It’s the café’s menu  #! local/no-smart-quotes #! local/no-smart-quotes
PRICE = "5 €"  #! local/no-hidden-space
NAME = "naïve 🧪 “quoted”"  #! local/no-smart-quotes #! local/no-smart-quotes
JOINED = "a​b"  #! local/no-hidden-space
PLAIN = "it's fine"
```

## Upper and lower case letters of other scripts

`(?i)` and `\b` know letters that are not ASCII.

```toml
select = []

[[text]]
id = "no-strasse"
regex = '''(?i)\bÜbung\b'''
message = "Say `exercise`."
```

```python
übung = 1  #! local/no-strasse
ÜBUNG = 2  #! local/no-strasse
übungen = 3
vorübung = 4
note = "Eine Übung."  #! local/no-strasse
```

## A form feed between two parts of a module

Old modules have them. It is not the end of a line, so the lines after it keep their numbers.

```toml
select = []

[[text]]
id = "no-form-feed"
regex = '''\f'''
message = "Remove the form feed."

[[text]]
id = "no-print"
regex = '''^print\('''
message = "Use the log."
```

```python
import sys

size = 1  #! local/no-form-feed
print(sys.path)  #! local/no-print
print(sys.argv)  #! local/no-form-feed
print(sys.flags)  #! local/no-print
```

## Long lines are counted in letters, not in bytes

`.` is one letter, whatever it takes in the file.

```toml
select = []

[[text]]
id = "max-line"
regex = '''^.{31,}$'''
message = "Break the line."
```

```python
a = "ééééééééééééééééééééééé"
b = "eeeeeeeeeeeeeeeeeeeeeeeeeeeee"  #! local/max-line
c = "ééééééééééééééééééééééééééééé"  #! local/max-line
d = "🧪🧪🧪🧪🧪🧪🧪🧪"
```

## A query in an f-string, looked for in the file

In strings, an f-string is searched in the parts between its brackets. The file has it whole, with the call around it.

```toml
select = []

[[text]]
id = "no-f-query"
regex = '''\bexecute\(\s*f["']'''
message = "Pass the values as parameters."

[[text]]
id = "no-select-all"
regex = '''(?i)\bselect \*'''
in = "strings"
message = "Name the columns."
```

```python
def find(cursor, table, key):
    cursor.execute(f"SELECT name FROM {table}")  #! local/no-f-query
    cursor.execute(  #! local/no-f-query
        f"select * from {table}"  #! local/no-select-all
    )
    cursor.execute("SELECT name FROM t WHERE k = ?", (key,))
    cursor.execute(query(f"{table}"))
    return """
        Select * from t  #! local/no-select-all
    """
```

## A match over several lines is reported where it starts

A long comment is one finding, on its first line, and a match can't start again inside another.

```toml
select = []

[[text]]
id = "no-long-comment"
regex = '''^#.*(\n#.*){3,}'''
message = "Say it in fewer lines."
```

```python
size = 1
# One  #! local/no-long-comment
# two
# three
# four
# five
rate = 2
# One
# two
# three
count = 3
```

## Each match in a line is a finding of its own

Two on one line are two findings, and one that spans both is only one.

```toml
select = []

[[text]]
id = "no-localhost"
regex = '''\blocalhost:\d+'''
message = "Read it from the settings."
```

```python
HOSTS = ["localhost:80", "localhost:81"]  #! local/no-localhost #! local/no-localhost
PLACE = "localhost"
URL = "http://localhost:8080/a"  # not localhost:80  #! local/no-localhost #! local/no-localhost
MINE = "mylocalhost:80"
```

## The reason of an exception may hold the words it is about

The exception covers its own comment, so a reason can say what the word means here.

```toml
select = []

[[text]]
id = "no-todo"
regex = '''\bTODO\b'''
in = "comments"
message = "Do it, or open an issue."
```

```python
# guardlint: ignore[local/no-todo] the app is called TODO
name = "x"  # Shown in TODO
other = name  # guardlint: ignore[local/no-todo] TODO is a kind of note here
last = name  # TODO: rename  #! local/no-todo
```

## A comment inside the brackets of an f-string

From Python 3.12 on, an f-string over several lines can hold comments. They are comments, not text.

```toml
select = []

[[text]]
id = "no-todo"
regex = '''\bTODO\b'''
in = "comments"
message = "Do it, or open an issue."

[[text]]
id = "no-todo-text"
regex = '''\bTODO\b'''
in = "strings"
message = "Finish the text."
```

```python
def show(total):
    return f'''
    TODO  #! local/no-todo-text
    {
        total  # TODO: round it  #! local/no-todo
    }
    '''
```

## The mark of a shebang and an encoding are comments

They are in the first two lines, and `^#!` finds only the first.

```toml
select = []

[[text]]
id = "no-shebang"
regex = '''^#!'''
in = "comments"
message = "Use an entry point."

[[text]]
id = "no-coding"
regex = '''^#.*\bcoding[:=]'''
in = "comments"
message = "UTF-8 is the default."
```

```python
#!/usr/bin/env python3  #! local/no-shebang
# -*- coding: utf-8 -*-  #! local/no-coding
import sys

print(sys.argv, "# coding: latin-1")
```

## A regex that takes the empty lines above

`^\s*` starts at the first empty line, but the finding is where the text is.

```toml
select = []

[[text]]
id = "no-print"
regex = '^\s*print\('
message = "Use the log."
```

```python
size = 1


print(size)  #! local/no-print
```

## White space is shown in the message

The message would be empty without the escapes.

```toml
select = []

[[text]]
id = "no-form-feed"
regex = '\f'
message = "Remove it."
```

```python
size = 1  #! local/no-form-feed "`\u{c}`"
```

## A long run of empty lines, and a match without any text

The message shows only the first 60 letters of white space. A regex can also name a place and take nothing.

```toml
select = []

[[text]]
id = "no-gap"
regex = '\n{4,}'
message = "Leave two lines."

[[text]]
id = "no-name"
regex = '^\b{start}'
message = "Indent it."
```

```python
first = 1  #! local/no-gap "\n\n …` is banned" #! local/no-name "without taking any text"






































































(second) = 2
```

## Text at the start of a string, with and without an f

A string is searched with its quotes and prefix, and an f-string in the parts between its brackets, which have none.

```toml
select = []

[[text]]
id = "no-inline-query"
regex = '''^([A-Za-z]*["']+)?SELECT\b'''
in = "strings"
message = "Put the query in a file."

[[text]]
id = "no-split-query"
regex = '''\bf"SELECT[^"\n]*FROM'''
message = "Put the query in a file."
```

```python
def queries(table, column):
    first = "SELECT name FROM lamp"  #! local/no-inline-query
    second = r"""SELECT name FROM lamp"""  #! local/no-inline-query
    third = f"SELECT {column} FROM {table}"  #! local/no-inline-query #! local/no-split-query
    return first, second, third, "Please SELECT one"
```
