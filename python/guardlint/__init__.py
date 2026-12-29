"""Write guardlint rules in Python.

A rule is a function with the :func:`rule` decorator, in a file that ``python-plugins`` in
the guardlint configuration names::

    from collections.abc import Iterator
    from guardlint import Use, rule

    @rule(
        uses=["logging.Logger.info"],
        classes=["app.models.Patient"],
        help="Log patient.id, never the record.",
        bad=["..."],
        good=["..."],
    )
    def no_patient_in_logs(use: Use) -> Iterator[str]:
        "Bans logging a patient record."
        for argument in use.arguments:
            if argument.classes:
                yield f"`{argument.text}` is a patient record"

guardlint runs these files in a separate process, with the project's own Python.
"""

from __future__ import annotations

import ast
import gc
import io
import sys
import warnings
from collections.abc import Callable, Iterable, Iterator, Sequence
from dataclasses import dataclass, field
from functools import cached_property
from typing import Union

HAS_ALL_POSITIONS = sys.version_info >= (3, 10)
"""Python 3.9 has none for names in an import, and wrong ones in f-strings."""

__all__ = ["Argument", "File", "Rule", "Use", "file_rule", "rule"]


@dataclass(frozen=True)
class Argument:
    """One argument of a call."""

    text: str
    """The source code of the argument, with its stars in ``*args`` and ``**options``."""
    type: str | None
    """Its type, as a type checker prints it, or ``None`` when it is not known. It is for messages.
    Use :attr:`classes` to compare it.
    """
    keyword: str | None
    """The name it is passed by, or ``None`` for one passed by position and for ``**options``."""
    classes: Sequence[str] = ()
    """Which of the rule's ``classes`` it may be an instance of, also through a class that inherits
    from one, or as a part of a union such as ``Patient | None``. Empty when its type is not known.
    """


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
    """False when this may be something else, because the type of the object is not known, can be
    one of several or is a Protocol, or because it is ``self`` in a class that doesn't have the
    name, but a class that inherits from it may."""
    is_call: bool
    """False when the name is passed around instead of called."""
    arguments: Sequence[Argument]
    end_line: int = 0
    end_column: int = 0


class UnreadableError(SyntaxError):
    """A file is in newer or older Python than the one that runs the rules, or too deeply nested."""

    def __init__(self, file: File, reason: Exception) -> None:
        super().__init__(str(reason))
        self.file = file
        self.reason = reason


@dataclass(frozen=True)
class File:
    """One file, for rules that look at the code around a use or at the whole file."""

    path: str
    """Relative to the project."""
    source: str
    uses: Sequence[Use] = ()
    """Each use of a name in the rule's ``uses``, in no particular order."""
    _whole: File | None = field(default=None, init=False, repr=False, compare=False)
    """The same file as all rules see it. It holds the syntax tree."""
    _unread: UnreadableError | None = field(default=None, init=False, repr=False, compare=False)
    """Why there is no tree. A rule may catch that, and then the file must still not look clean."""
    _code: str | None = field(default=None, init=False, repr=False, compare=False)
    """What `ast` can read of a notebook, with ``...`` for each command such as ``!ls``."""

    @cached_property
    def tree(self) -> ast.Module:
        """The file as Python's own syntax tree. All rules share it, so do not change it.

        In a notebook, a command to IPython or the shell, such as ``!ls``, is ``...`` here,
        and ``size?`` is ``size``.
        """
        if self._whole is not None:
            try:
                return self._whole.tree
            except UnreadableError as error:
                # guardlint: ignore[attributes/no-dict-access] frozen, but only for rules
                object.__setattr__(self, "_unread", error)
                raise
        # Python's garbage collector would look through every node again and again. Trees have no
        # cycles, so it has nothing to find in them.
        was_on = gc.isenabled()
        gc.disable()
        try:
            with warnings.catch_warnings():
                # Python warns about text such as "\\d". No rule asked for that.
                warnings.simplefilter("ignore", SyntaxWarning)
                warnings.simplefilter("ignore", DeprecationWarning)
                return ast.parse(self.source if self._code is None else self._code, self.path)
        except (SyntaxError, ValueError, RecursionError, MemoryError) as error:
            raise UnreadableError(self, error) from error
        finally:
            gc.freeze()
            if was_on:
                gc.enable()

    @cached_property
    def lines(self) -> Sequence[str]:
        """The lines as Python counts them, so that ``lines[0]`` is line 1.

        ``source.splitlines()`` also splits at form feeds and a few other characters.
        """
        if self._whole is not None:
            return self._whole.lines
        return tuple(io.StringIO(self.source, newline=None))

    def node(self, use: Use) -> ast.AST:
        """The node of :attr:`tree` for a use: the call if it is one, and otherwise the name.

        A name inside a string, such as in the annotation ``"Patient"``, has no node of its own.
        This is then the node of the string. Python 3.9 has no right positions for a name in an
        import or an f-string either, so there it is the statement or the string.
        """
        place = (
            (use.line, self._offset(use.line, use.column)),
            (use.end_line, self._offset(use.end_line, use.end_column)),
        )
        found = self._places.get(place)
        if found is None:
            around = [at for at in self._places if at[0] <= place[0] and place[1] <= at[1]]
            if not around:
                return self.tree
            return self._places[max(around, key=lambda at: (at[0], [-part for part in at[1]]))]
        parent = self._parents.get(found)
        if use.is_call and isinstance(parent, ast.Call) and parent.func is found:
            return parent
        return found

    def parents(self, inside: Use | ast.AST) -> Iterator[ast.AST]:
        """The nodes around a use or a node, from the nearest to the module.

        There are none for operators and contexts, such as ``ast.Add`` and ``ast.Load``. Python
        uses the same node for all of them.
        """
        node = self.node(inside) if isinstance(inside, Use) else inside
        while node in self._parents:
            node = self._parents[node]
            yield node

    def _offset(self, line: int, column: int) -> int:
        """Python counts bytes from 0. A use counts characters from 1."""
        return len(self.lines[line - 1][: column - 1].encode())

    @cached_property
    def _parents(self) -> dict[ast.AST, ast.AST]:
        if self._whole is not None:
            _ = self.tree  # Notes that this rule needs it, also when it can't be read.
            return self._whole._parents
        shared = (ast.operator, ast.unaryop, ast.boolop, ast.cmpop, ast.expr_context)
        return {
            child: node
            for node in ast.walk(self.tree)
            for child in ast.iter_child_nodes(node)
            if not isinstance(child, shared)
        }

    @cached_property
    def _places(self) -> dict[tuple[tuple[int, int], tuple[int, int]], ast.AST]:
        if self._whole is not None:
            _ = self.tree  # Notes that this rule needs it, also when it can't be read.
            return self._whole._places
        found: dict[tuple[tuple[int, int], tuple[int, int]], ast.AST] = {}
        kinds = (ast.expr, ast.stmt, ast.alias) if HAS_ALL_POSITIONS else (ast.expr, ast.stmt)
        misplaced: set[ast.AST] = set()
        for node in ast.walk(self.tree):
            if isinstance(node, ast.JoinedStr) and not HAS_ALL_POSITIONS:
                misplaced.update(inside for inside in ast.walk(node) if inside is not node)
            if isinstance(node, kinds) and node not in misplaced:
                start = node.lineno, node.col_offset
                end = node.end_lineno or node.lineno, node.end_col_offset or node.col_offset
                # The outer node comes first, and a statement can be nothing but the name.
                found[start, end] = node
        return found


Where = Union[Use, int, ast.stmt, ast.expr, ast.excepthandler, ast.arg, ast.keyword, ast.alias]  # noqa: UP007  # `|` needs 3.10
"""A use, a line number, or a node of :attr:`File.tree` that has a position."""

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
    classes: Sequence[str] = ()
    unknown: bool = True
    bad: Sequence[str] = ()
    good: Sequence[str] = ()


registered: list[Rule] = []

makers: dict[int, tuple[str, dict[str, object]]] = {}
"""For the `id` of each rule, the file that made it while it was loaded, and what that file defines.

Each time that Python loads a file, it makes a new dictionary for that.
"""


@dataclass(frozen=True)
class _Decorator:
    """Holds the options until the function arrives."""

    help: str
    uses: Sequence[str]
    classes: Sequence[str]
    unknown: bool
    bad: Sequence[str]
    good: Sequence[str]

    def add(self, name: str, doc: str | None, use: UseCheck | None, file: FileCheck | None) -> None:
        if not doc:
            raise ValueError(f"the rule {name} needs a docstring that says what it bans")
        frame = sys._getframe()
        # A function or a text for `exec` may make the rule. Look for the file that is being loaded.
        while frame.f_back is not None and not (
            frame.f_code.co_name == "<module>"
            and frame.f_code.co_filename == frame.f_globals.get("__file__")
        ):
            frame = frame.f_back
        registered.append(
            Rule(
                name=name.replace("_", "-"),
                summary=doc.strip().splitlines()[0],
                help=self.help,
                check_use=use,
                check_file=file,
                uses=self.uses,
                classes=self.classes,
                unknown=self.unknown,
                bad=snippets(self.bad),
                good=snippets(self.good),
            )
        )
        makers[id(registered[-1])] = (frame.f_code.co_filename, frame.f_globals)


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
    classes: Sequence[str] = (),
    unknown: bool = True,
    bad: Sequence[str] = (),
    good: Sequence[str] = (),
) -> UseDecorator:
    """Registers a rule about particular names.

    The function is called once for each use of a name in ``uses``, through any alias. It
    returns or yields a message for each problem. Set ``unknown`` to false to leave out
    method calls on objects whose type is not known. Those that can hardly be the target are left
    out either way, such as ``thing.dumps()`` for ``json.dumps``.

    ``classes`` has the full names of classes that :attr:`Argument.classes` looks for.

    ``bad`` and ``good`` have the examples for ``guardlint test``. A single one needs no list.
    """
    if isinstance(uses, str) or not uses:
        raise ValueError("`uses` must be a list with at least one name")
    return UseDecorator(help, uses, names(classes), unknown, bad, good)


def names(given: Sequence[str]) -> Sequence[str]:
    if isinstance(given, str):
        raise ValueError(f"write a list of names, as in [{given!r}]")
    return given


def snippets(given: Sequence[str]) -> Sequence[str]:
    """One string is one example, and not an example for each of its letters."""
    return [given] if given and isinstance(given, str) else given


def file_rule(
    *,
    help: str,
    uses: Sequence[str] = (),
    classes: Sequence[str] = (),
    unknown: bool = True,
    bad: Sequence[str] = (),
    good: Sequence[str] = (),
) -> FileDecorator:
    """Registers a rule about whole files.

    The function is called with each file, and yields a use, a line number or a node of
    ``file.tree``, with a message. ``file.uses`` has the uses of the names in ``uses``, and is
    empty in a file without any. ``uses``, ``classes``, ``unknown``, ``bad`` and ``good`` mean
    the same as for :func:`rule`. A rule that reads ``file.tree`` is slower than :func:`rule`,
    because the file is parsed again in Python, once for all these rules.
    """
    return FileDecorator(help, names(uses), names(classes), unknown, bad, good)
