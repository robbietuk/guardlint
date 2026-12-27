# Cases from real code

Each file here holds examples for one part of guardlint. They are small versions of code found in
real projects, and `cargo test --test check cases::` runs guardlint on every one.

A case is a heading of the second level, a sentence about where such code comes up, and blocks:

- `toml` holds the settings. Without one, a case uses the settings above the first case of its file.
- `python` holds `a.py`. For another file, write its path after the language: `python app/views.py`, or
  `json notes.ipynb`.
- `expected` holds findings that can't be marked in the code, such as those in a notebook, one
  `path:line rule` on each line.

The only other kind is `text`, for a file that is not Python. Blocks start at the left of the page.

In Python code, `#! plugin/rule` at the end of a line says that this rule reports the line. It is
taken out before guardlint sees the code, so the line may also end in a comment. Add `possible` when guardlint
says that it may be something else, and a part of the message in double quotes when that matters:

```text
getattr(row, "name")  #! attributes/no-dynamic-access "hides which attribute"
x = row.get()  #! local/no-get possible
old = cast(int, x)  # type: ignore  #! typing/no-cast #! typing/no-unexplained-ignore
```

guardlint must report exactly the marked lines, so a case also says what is left alone.
