"""Prototypes of rules for mistakes that coding agents made in a trial. See README.md."""
import ast
import re
from collections.abc import Iterator

from guardlint import File, file_rule

FUNCTIONS = (ast.FunctionDef, ast.AsyncFunctionDef)
ERROR_CLASS = re.compile(r"(Exception|Error|Warning)\b")


def _functions(tree: ast.Module):
    return [n for n in ast.walk(tree) if isinstance(n, FUNCTIONS)]


def _arguments(function):
    a = function.args
    return [*a.posonlyargs, *a.args, *a.kwonlyargs]


def _own_nodes(function):
    """The nodes of a function without those of the functions in it."""
    todo = list(function.body)
    while todo:
        node = todo.pop()
        yield node
        if not isinstance(node, FUNCTIONS):
            todo.extend(ast.iter_child_nodes(node))


def _error_names(function, nodes) -> set[str]:
    names = {n.name for n in nodes if isinstance(n, ast.ExceptHandler) and n.name}
    names |= {a.arg for a in _arguments(function) if a.annotation and ERROR_CLASS.search(ast.unparse(a.annotation))}
    changed = True
    while changed:
        changed = False
        for n in nodes:
            if isinstance(n, ast.Assign):
                targets, value = n.targets, n.value
            elif isinstance(n, (ast.AnnAssign, ast.NamedExpr)) and n.value is not None:
                targets, value = [n.target], n.value
            else:
                continue
            if _is_error_text(value, names):
                for t in targets:
                    if isinstance(t, ast.Name) and t.id not in names:
                        names.add(t.id)
                        changed = True
    return names


def _is_error_text(node, names) -> bool:
    """The text of an error: made from a caught error, or a program's error output."""
    for n in ast.walk(node):
        if isinstance(n, ast.Name) and (n.id in names or n.id in ("stderr", "output")):
            return True
        if isinstance(n, ast.Attribute) and n.attr in ("stderr", "error"):
            return True
    return False


SEARCHES = {"search", "match", "fullmatch", "findall", "finditer"}


@file_rule(
    help="Decide by the error's type or an attribute such as `errno`, `name` or `returncode`, or test the cause "
    "directly. If only the text tells, show it to the user as it is and don't name a cause. "
    "Longer lists of words are no fix.",
    bad=[
        "try:\n    f()\nexcept Exception as e:\n    if 'numpy' in str(e): g()",
        "HINTS = ('a',)\ndef f(exc: BaseException):\n    text = str(exc).lower()\n    return any(h in text for h in HINTS)",
        "import re\ndef f(p):\n    line = p.stderr.splitlines()[-1]\n    return re.search('x', line)",
    ],
    good=[
        "try:\n    f()\nexcept ImportError as e:\n    if e.name == 'numpy': g()",
        "def f(text: str):\n    return 'a' in text",
    ],
)
def no_guessing_from_error_text(file: File) -> Iterator[tuple[ast.AST, str]]:
    """Bans deciding what went wrong by looking for words in an error message."""
    if "xcept" not in file.source and "rror" not in file.source and "stderr" not in file.source:
        return
    seen = set()
    scopes = [(f, list(_own_nodes(f))) for f in _functions(file.tree)]
    module = ast.FunctionDef(name="", args=ast.arguments([], [], None, [], [], None, []), body=file.tree.body, decorator_list=[])
    scopes.append((module, list(_own_nodes(module))))
    for function, nodes in scopes:
        names = _error_names(function, nodes)
        for n in nodes:
            hit = None
            if isinstance(n, ast.Compare) and isinstance(n.ops[0], (ast.In, ast.NotIn)):
                right = n.comparators[0]
                if isinstance(right, (ast.Tuple, ast.List, ast.Set)):
                    continue
                if _is_error_text(right, names):
                    hit = n
            elif isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute) and n.func.attr in SEARCHES | {"startswith", "endswith"}:
                where = [n.func.value] if n.func.attr.endswith("with") else n.args
                if any(_is_error_text(a, names) for a in where):
                    hit = n
            if hit is not None and hit.lineno not in seen:
                seen.add(hit.lineno)
                yield hit, "this guesses the cause from the words of an error"


def _none_tested(test) -> bool:
    return isinstance(test, ast.Compare) and isinstance(test.ops[0], ast.Is) and isinstance(test.comparators[0], ast.Constant) and test.comparators[0].value is None


def _made_up(node) -> bool:
    if isinstance(node, ast.IfExp):
        return _made_up(node.body) or _made_up(node.orelse)
    if isinstance(node, ast.UnaryOp):
        node = node.operand
    return isinstance(node, ast.Constant) and isinstance(node.value, (int, float)) and not isinstance(node.value, bool)


@file_rule(
    help="Keep `None` and let whoever shows or uses the value say that it is unknown. "
    "If the number is truly right for a missing value, name it as a constant that says why.",
    bad=[
        "def f(x: int | None) -> int:\n    return x or 0",
        "def f(n):\n    factor = g()\n    if factor is None or factor < 0:\n        return 1 if n > 1 else 0\n    return factor",
    ],
    good=["def f(x: int | None):\n    if x is None:\n        return None\n    return x + 1"],
)
def no_number_for_unknown(file: File) -> Iterator[tuple[ast.AST, str]]:
    """Bans putting a made-up number where a value is missing."""
    for n in ast.walk(file.tree):
        if isinstance(n, ast.BoolOp) and isinstance(n.op, ast.Or) and _made_up(n.values[-1]) and not (
            isinstance(n.values[0], ast.Call) and isinstance(n.values[0].func, ast.Attribute) and n.values[0].func.attr in ("append", "update")
        ):
            yield n, "a missing value becomes a number that looks real"
        elif isinstance(n, ast.If) and any(_none_tested(t) for t in ast.walk(n.test)):
            for s in n.body:
                if isinstance(s, (ast.Return, ast.Assign)) and s.value is not None and _made_up(s.value):
                    yield s, "a missing value becomes a number that looks real"


@file_rule(
    help="Check for a name that the module must have before you call the import a success, and treat None here as a "
    "failed import: an empty folder imports without an error. Showing '(not found)' beside a success is no fix.",
    bad=["import importlib\nm = importlib.import_module('x')\nprint(m.__file__)", "f = getattr(m, '__file__', None)"],
    good=["from pathlib import Path\nROOT = Path(__file__).parent"],
)
def no_unproven_import(file: File) -> Iterator[tuple[ast.AST, str]]:
    """Bans reading a module's `__file__` without treating None as a failed import."""
    if "__file__" not in file.source:
        return
    for n in ast.walk(file.tree):
        if isinstance(n, ast.Attribute) and n.attr == "__file__" or isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id == "getattr" and len(n.args) > 1 and isinstance(n.args[1], ast.Constant) and n.args[1].value == "__file__":
            yield n, "`__file__` is None when only an empty folder was imported"


def _hides_errors(function) -> bool:
    """Takes a function, calls it, and turns every error into a constant."""
    if not any(a.annotation and "Callable" in ast.unparse(a.annotation) for a in _arguments(function)):
        return False
    for n in _own_nodes(function):
        if isinstance(n, ast.ExceptHandler) and (n.type is None or ast.unparse(n.type) in ("Exception", "BaseException")):
            if all(isinstance(s, (ast.Pass, ast.Return)) and (isinstance(s, ast.Pass) or s.value is None or isinstance(s.value, ast.Constant)) for s in n.body):
                return True
    return False


@file_rule(
    help="Catch the one error you expect, at this call, and say what a failure means here. If a missing method is "
    "expected, check for AttributeError around that call only. Another helper of the same kind is no fix.",
    bad=["from typing import Callable\ndef _try(fn: Callable[[], int]):\n    try:\n        return fn()\n    except Exception:\n        return None\nx = _try(lambda: 1)"],
    good=["from typing import Callable\ndef _try(fn: Callable[[], int]):\n    try:\n        return fn()\n    except KeyError:\n        return None\nx = _try(lambda: 1)"],
)
def no_error_hiding_helper(file: File) -> Iterator[tuple[ast.AST, str]]:
    """Bans calling a helper that turns every error into None."""
    if "Callable" not in file.source:
        return
    helpers = {f.name for f in _functions(file.tree) if _hides_errors(f)}
    for n in ast.walk(file.tree):
        if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id in helpers:
            yield n, f"`{n.func.id}` hides every error in here, a typing mistake included"
