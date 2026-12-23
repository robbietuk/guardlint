"""The getattr ban as a Pylint checker, to compare speed on the same job."""

from typing import ClassVar

from astroid import exceptions, nodes
from pylint.checkers import BaseChecker
from pylint.lint import PyLinter

BANNED = {"getattr", "setattr", "hasattr", "delattr"}


class DynamicAccess(BaseChecker):
    name = "dynamic-access"
    msgs: ClassVar = {
        "W9901": ("%s is banned", "no-dynamic-access", "Bans dynamic attribute access.")
    }

    def visit_call(self, node: nodes.Call) -> None:
        try:
            found = next(node.func.infer(), None)
        except exceptions.InferenceError:
            return
        if (
            isinstance(found, nodes.FunctionDef)
            and found.qname().removeprefix("builtins.") in BANNED
        ):
            self.add_message("no-dynamic-access", node=node, args=(found.name,))


def register(linter: PyLinter) -> None:
    linter.register_checker(DynamicAccess(linter))
