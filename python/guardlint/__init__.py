"""Write guardlint rules in Python.

A rule is a function with the :func:`rule` decorator, in a file that ``python-plugins`` in
the guardlint configuration names::

    from collections.abc import Iterator
    from guardlint import Use, rule

    @rule(
        uses=["logging.Logger.info"],
        help="Log patient.id, never the record.",
        bad=["..."],
        good=["..."],
    )
    def no_patient_in_logs(use: Use) -> Iterator[str]:
        "Bans logging a patient record."
        for argument in use.arguments:
            if argument.type == "Patient":
                yield f"`{argument.text}` is a patient record"

guardlint runs these files in a separate process, with the project's own Python.
"""

from __future__ import annotations

import ast
import gc
import io
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from functools import cached_property
from typing import Union

__all__ = ["Argument", "File", "Rule", "Use", "file_rule", "rule"]


@dataclass(frozen=True)
class Argument:
    """One argument of a call."""

    text: str
    """The source code of the argument, with its stars in ``*args`` and ``**options``."""
    type: str | None
    """Its type, as a type checker prints it, or ``None`` when it is not known."""
    keyword: str | None
    """The name it is passed by, or ``None`` for one passed by position and for ``**options``."""


@dataclass(frozen=True)
class Use:  # guardlint: ignore[structure/max-instance-attributes] all that a plugin may read
    """One use of a name that the rule asked for."""

    path: str
    """The file, relative to the project."""
    line: int
    column: int
    name: str
    """The name the rule asked for, such as ``builtins.getattr``."""
    text: str
    """What the code says, such as ``getattr`` or an alias of it."""
    certain: bool
    """False when the object has no known type, so this may be something else."""
    is_call: bool
    """False when the name is passed around instead of called."""
    arguments: Sequence[Argument]


@dataclass(frozen=True)
class File:
    """One file, for rules that do not ask for a name."""

    path: str
    """Relative to the project."""
    source: str

    @cached_property
    def tree(self) -> ast.Module:
        """The file as Python's own syntax tree. All rules share it, so do not change it."""
        # Python's garbage collector would look through every node again and again. Trees have no
        # cycles, so it has nothing to find in them.
        was_on = gc.isenabled()
        gc.disable()
        try:
            return ast.parse(self.source, self.path)
        finally:
            gc.freeze()
            if was_on:
                gc.enable()

    @cached_property
    def lines(self) -> Sequence[str]:
        """The lines as Python counts them, so that ``lines[0]`` is line 1.

        ``source.splitlines()`` also splits at form feeds and a few other characters.
        """
        return tuple(io.StringIO(self.source, newline=None))


Where = Union[int, ast.stmt, ast.expr, ast.excepthandler, ast.arg, ast.keyword, ast.alias]  # noqa: UP007  # `|` needs 3.10
"""A line number, or a node of :attr:`File.tree` that has a position."""

UseCheck = Callable[[Use], "Iterable[str] | str | None"]
FileCheck = Callable[[File], "Iterable[tuple[Where, str]] | None"]


@dataclass(frozen=True)
class Rule:  # guardlint: ignore[structure/max-instance-attributes] one per decorator option
    """A rule as guardlint sees it. Made by :func:`rule`."""

    name: str
    summary: str
    help: str
    check_use: UseCheck | None = None
    check_file: FileCheck | None = None
    uses: Sequence[str] = ()
    unknown: bool = True
    bad: Sequence[str] = ()
    good: Sequence[str] = ()


registered: list[Rule] = []


@dataclass(frozen=True)
class _Decorator:
    """Holds the options until the function arrives."""

    help: str
    uses: Sequence[str]
    unknown: bool
    bad: Sequence[str]
    good: Sequence[str]

    def add(self, name: str, doc: str | None, use: UseCheck | None, file: FileCheck | None) -> None:
        if not doc:
            raise ValueError(f"the rule {name} needs a docstring that says what it bans")
        registered.append(
            Rule(
                name=name.replace("_", "-"),
                summary=doc.strip().splitlines()[0],
                help=self.help,
                check_use=use,
                check_file=file,
                uses=self.uses,
                unknown=self.unknown,
                bad=self.bad,
                good=self.good,
            )
        )


class UseDecorator(_Decorator):
    def __call__(self, check: UseCheck) -> UseCheck:
        self.add(check.__name__, check.__doc__, check, None)
        return check


class FileDecorator(_Decorator):
    def __call__(self, check: FileCheck) -> FileCheck:
        self.add(check.__name__, check.__doc__, None, check)
        return check


def rule(
    *,
    uses: Sequence[str],
    help: str,
    unknown: bool = True,
    bad: Sequence[str] = (),
    good: Sequence[str] = (),
) -> UseDecorator:
    """Registers a rule about particular names.

    The function is called once for each use of a name in ``uses``, through any alias. It
    returns or yields a message for each problem. Set ``unknown`` to false to leave out
    method calls on objects whose type is not known. Those that can hardly be the target are left
    out either way, such as ``thing.dumps()`` for ``json.dumps``.
    """
    if isinstance(uses, str) or not uses:
        raise ValueError("`uses` must be a list with at least one name")
    return UseDecorator(help, uses, unknown, bad, good)


def file_rule(*, help: str, bad: Sequence[str] = (), good: Sequence[str] = ()) -> FileDecorator:
    """Registers a rule about whole files.

    The function is called with each file, and yields a line number or a node of
    ``file.tree``, with a message. This is slower than :func:`rule`, because every file is
    parsed again in Python, once for all these rules.
    """
    return FileDecorator(help, (), True, bad, good)
