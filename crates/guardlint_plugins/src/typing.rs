//! Ways to switch the type checker off.

use anyhow::Result;
use guardlint_core::ast::token::TokenKind;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Decorator, Expr, Identifier, Stmt, StmtFunctionDef};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Target, TextRange, Use,
    directives,
};

use crate::{describe, off_by_default, statements_around};

pub(crate) struct Typing;

impl Plugin for Typing {
    fn name(&self) -> &'static str {
        "typing"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(AnyType {
                info: off_by_default(describe(
                    "no-any",
                    "Bans typing.Any.",
                    "Write the real type, or a union if there are several. If the code only calls some \
                     methods, describe them with a Protocol. If it gives back what it was given, use a \
                     type parameter. For a dictionary with known keys, use a dataclass or a TypedDict. \
                     `object`, an alias for Any, a `cast`, a `# type: ignore` or leaving the type out \
                     says no more about the value.",
                    &[
                        "from typing import Any\nx: Any = 1",
                        "import typing as t\ndef f(x: dict[str, t.Any]) -> None: ...",
                        "from typing import Any as Whatever\ndef f() -> Whatever: ...",
                        "from typing_extensions import Any\nx: Any = 1",
                        "from typing import Any\nclass Sub(Any): ...",
                        "from typing import Any\ndef f(*args: 'Any', **kwargs: 'list[Any]') -> None: ...",
                    ],
                    &[
                        "x: object = 1",
                        "class Any: ...\nx: Any = Any()",
                        "any([1])",
                    ],
                )),
                targets: vec![Target::new("typing.Any")],
            }),
            Box::new(ObjectType {
                info: off_by_default(describe(
                    "no-object",
                    "Bans object as a type.",
                    "Write what the code needs from the value. If it calls some methods, describe them with \
                     a Protocol. If it tells a few types apart with isinstance, write a union of them. If it \
                     gives back or hands on what it was given, use a type parameter, or a ParamSpec for \
                     `*args` and `**kwargs`. For a dictionary with known keys, use a dataclass or a \
                     TypedDict. `Any`, an alias for `object`, a `cast` or leaving the type out says even \
                     less. If every value really is fine, as in `__contains__` or a function that only \
                     prints it, add an exception with that reason.",
                    &[
                        "def param(x: object) -> None: ...",
                        "def ret() -> object: ...",
                        "def generic(x: dict[str, object]) -> None: ...",
                        "def union(x: int | object) -> None: ...",
                        "def star(*args: object, **kwargs: object) -> None: ...",
                        "def quoted(x: 'object', y: 'list[object]') -> None: ...",
                        "var: object = 1",
                        "Alias = dict[str, object]",
                        "from typing import TypeAlias\nAlias: TypeAlias = object",
                        "type Alias = list[object]",
                        "from typing import TypeVar\nT = TypeVar('T', bound=object)",
                        "from typing import cast\nc = cast(object, 1)",
                        "class Box(list[object]): ...",
                        "from builtins import object as Whatever\nx: Whatever = 1",
                    ],
                    &[
                        "_MISSING = object()",
                        "class Legacy(object): ...",
                        "class P: ...\nnew = object.__new__(P)",
                        "setter = object.__setattr__",
                        "flag = isinstance(1, object)",
                        "class P:\n    def __eq__(self, other: object) -> bool: ...\n    \
                         def __ne__(self, other: object) -> bool: ...",
                        "class object: ...\nx: object = object()",
                    ],
                )),
                targets: vec![Target::new("builtins.object")],
            }),
            Box::new(UnexplainedIgnore {
                info: describe(
                    "no-unexplained-ignore",
                    "Bans switching off a check without saying why.",
                    "Check that the comment is still needed, and delete it if not. To see, run its \
                     checker without it, with the project's settings. Ruff's `RUF100` finds unneeded \
                     `noqa` comments (run it with `--extend-select RUF100`: after `--select`, it \
                     calls needed ones unused too). If the checker finds something, fix that. If \
                     the code is meant to be like this, such as a re-export, or the checker is wrong, name the exact code and add the reason: \
                     `# type: ignore[arg-type]  # the stub is out of date`. The reason for a `# \
                     mypy:` or `# pyright:` setting goes in a comment on the line above, and so does \
                     an exception from this rule. The reason for `@no_type_check` goes there or on \
                     its line.",
                    &[
                        "x = 1  # type: ignore",
                        "x = 1  # type: ignore[arg-type]",
                        "x = 1  # noqa",
                        "x = 1  # noqa: BLE001, E501",
                        "x = 1  # pyright: ignore[reportGeneralTypeIssues]",
                        "x = 1  # pyrefly: ignore",
                        "# ruff: noqa: E501",
                        "# mypy: ignore-errors",
                        "# mypy: Ignore_Errors = \"True\"",
                        "# mypy: ignore",
                        "x = 1  # mypy: ignore[assignment]",
                        "x = 1  # mypy: ignore[assignment] the stub is out of date",
                        "# pylint: disable=no-member",
                        "x = 1  # type: ignore[arg-type]  # noqa: F401",
                        "x = 1  # noqa: ALL",
                        "# mypy: disable-error-code=\"misc\"",
                        "# pyright: reportMissingImports=false",
                        "x = 1  # type: ignore [arg-type]",
                        "x = 1  # pyright: ignore [reportReturnType]",
                        "# mypy: ignore-errors=True",
                        "# pylint: disable = no-member , no-name-in-module",
                        "x = 1  # noqa E501",
                        "# pyright: basic",
                        "# pyright: basic, reportMissingImports=false",
                        "# pyright: strict, reportMissingImports=false",
                        "# pylint: disable=no-member disable=no-name-in-module",
                        "# pyre-ignore-all-errors",
                        "x = 1  # type: ignore[arg-type]  # x",
                        "x = 1  # type: ignore[arg-type] the stub is out of date",
                        "x = 1  # nosec",
                        "x = 1  # nosec B602",
                        "# mypy: allow-untyped-defs",
                        "# mypy: disallow-untyped-defs=False",
                        "# mypy: no-strict-optional",
                        "# mypy: allow-untyped-defs  # the code is older than its types",
                        "# mypy: warn-unused-ignores, disallow_untyped_defs = False",
                        "# Copyright 2026 Somebody\n# mypy: ignore-errors",
                        "# old code\n\n# mypy: ignore-errors",
                        "x = 1  # old code\n# a\n# mypy: ignore-errors",
                        "x = 1  # nosec assert_used",
                        "x = 1  # type: ignore: the stub is out of date",
                        "x = 1  # noqa: E501  # type: ignore[arg-type] the stub is out of date",
                        "from typing import no_type_check\n@no_type_check\ndef f(): ...",
                        "import typing as t\nclass A:\n    @property\n    @t.no_type_check\n    def f(self): ...",
                    ],
                    &[
                        "x = 1  # type: ignore[arg-type]  # the stub is out of date",
                        "x = 1  # noqa: BLE001 - any loader failure is reported",
                        "x = 1  # pyrefly: ignore[bad-return] numpy returns a scalar",
                        "x = 1  # noqa: F401 re-exported",
                        "# pylint: disable = no-member because the module builds it at run time",
                        "# mypy: ignore-errors=False",
                        "# mypy: disallow-untyped-defs, no-implicit-optional",
                        "# mypy: allow-untyped-globals=no",
                        "x = 1  # mypy: ignore[assignment]  # the stub is out of date",
                        "# This module is licensed code that protoc made.\n# mypy: ignore-errors",
                        "# The code is older than its types.\n# mypy: ignore-errors\n# mypy: no-strict-optional",
                        "# The code is older than its types.\n# pyright: basic\n# pyright: reportMissingImports=false",
                        "x = 1  # nosec B602 the command is a constant",
                        "x = 1  # a comment about noqa",
                        "x = '# type: ignore'",
                        "from typing import no_type_check\n@no_type_check  # mypy crashes on this\ndef f(): ...",
                        "from typing import no_type_check\n# mypy crashes on this.\n@no_type_check\ndef f(): ...",
                        "def no_type_check(f): ...\n@no_type_check\ndef f(): ...",
                    ],
                ),
                targets: vec![Target::new("typing.no_type_check")],
            }),
        ])
    }

    fn removed(&self) -> &'static [(&'static str, &'static str)] {
        &[(
            "no-cast",
            "Ruff's `TID251` finds casts: select it, and list `typing.cast` and `typing_extensions.cast` in \
             `lint.flake8-tidy-imports.banned-api`.",
        )]
    }
}

struct AnyType {
    info: RuleInfo,
    targets: Vec<Target>,
}

impl Rule for AnyType {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        report.report(
            found.range,
            "`Any` switches off type checking for everything it touches",
        );
    }
}

struct ObjectType {
    info: RuleInfo,
    targets: Vec<Target>,
}

impl Rule for ObjectType {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn wants_types(&self) -> bool {
        true
    }

    fn on_use(&self, file: &FileContext, found: &Use, report: &mut Reporter) {
        if found.is_type && !is_compared_with(file, found.range) {
            report.report(
                found.range,
                "`object` accepts every value, so it does not say what this one is",
            );
        }
    }
}

/// Whether this is the type of what `__eq__` or `__ne__` compares with. Python's own classes have
/// `object` there, and type checkers want the same in every other class.
fn is_compared_with(file: &FileContext, range: TextRange) -> bool {
    struct Finder<'a> {
        range: TextRange,
        /// The innermost function around the place, if it is a method.
        method: Option<&'a StmtFunctionDef>,
        in_class: bool,
    }
    impl<'a> Visitor<'a> for Finder<'a> {
        fn visit_body(&mut self, body: &'a [Stmt]) {
            let at = body.partition_point(|stmt| stmt.end() < self.range.end());
            if let Some(stmt) = body.get(at) {
                self.visit_stmt(stmt);
            }
        }

        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            if !stmt.range().contains_range(self.range) {
                return;
            }
            match stmt {
                Stmt::ClassDef(_) => {
                    self.in_class = true;
                    self.method = None;
                }
                Stmt::FunctionDef(function) => {
                    self.method = self.in_class.then_some(function);
                    self.in_class = false;
                }
                _ => {}
            }
            walk_stmt(self, stmt);
        }

        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    if !file.mentions("__eq__") && !file.mentions("__ne__") {
        return false;
    }
    let mut finder = Finder {
        range,
        method: None,
        in_class: false,
    };
    finder.visit_body(&file.module().body);
    let Some(method) = finder.method else {
        return false;
    };
    let other = method.parameters.iter_non_variadic_params().nth(1);
    let annotation = other.and_then(|other| other.parameter.annotation.as_deref());
    matches!(method.name.as_str(), "__eq__" | "__ne__")
        && annotation.is_some_and(|annotation| {
            // Only `object` itself, in quotes or not, and not `list[object]` or `object | None`.
            annotation.range().contains_range(range) && !file.text(annotation).contains(['[', '|'])
        })
}

struct UnexplainedIgnore {
    info: RuleInfo,
    targets: Vec<Target>,
}

impl Rule for UnexplainedIgnore {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, file: &FileContext, found: &Use, report: &mut Reporter) {
        let around = statements_around(file, found.range);
        let (decorators, name) = match around.last() {
            Some(Stmt::FunctionDef(function)) => (&function.decorator_list, &function.name),
            Some(Stmt::ClassDef(class)) => (&class.decorator_list, &class.name),
            _ => return,
        };
        let is_decorator = |each: &Decorator| each.expression.range() == found.range;
        if decorators.iter().any(is_decorator)
            && !is_explained_by_comment(file, &decorators[0], name)
        {
            report.report(
                found.range,
                format!("`@{}` gives no reason", file.text(found.range)),
            );
        }
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        // Whether the comment in the line above gives a reason. It counts for all settings for the whole file below it.
        let mut is_explained = false;
        let mut end = None;
        for token in file.tokens() {
            if token.kind() != TokenKind::Comment {
                continue;
            }
            let comment = file.text(token.range());
            let is_next_line = end.is_some_and(|end| {
                let between = file.text(TextRange::new(end, token.start()));
                let lines = between.replace("\r\n", "\n");
                between.trim().is_empty() && lines.matches(['\n', '\r']).count() == 1
            });
            end = Some(token.end());
            is_explained &= is_next_line;
            if let Some(mypy) = directives::mypy_settings(comment) {
                let Some(what) = mypy.loosened else {
                    continue;
                };
                if mypy.has_more {
                    report.report(
                        token,
                        format!("mypy takes the text after `{what}` for a setting. Put it on the line above"),
                    );
                } else if !is_explained {
                    report.report(
                        token,
                        format!("`mypy: {what}` gives no reason on the line above, where mypy does not read it"),
                    );
                }
                continue;
            }
            let what = directives::switched_off(comment);
            if is_explained && what.is_some_and(directives::is_pyright_setting) {
                continue;
            }
            is_explained = directives::is_reason_for_below(comment);
            let Some(what) = what else {
                continue;
            };
            if !directives::gives_reason(comment) {
                report.report(token, format!("`{what}` gives no reason"));
            } else if directives::is_unread_by_mypy(comment) {
                report.report(
                    token,
                    "`ignore` needs a `#` before the reason, or mypy does not read it",
                );
            }
        }
    }
}

/// Whether a comment gives a reason between the first decorator of a function and its `def`, or right above.
fn is_explained_by_comment(file: &FileContext, decorator: &Decorator, name: &Identifier) -> bool {
    let tokens = file.tokens();
    let inside = tokens.in_range(TextRange::new(decorator.start(), name.start()));
    let mut comments = inside
        .iter()
        .filter(|token| token.kind() == TokenKind::Comment);
    if comments.any(|comment| directives::gives_reason(file.text(comment.range()))) {
        return true;
    }
    let above = file.source()[..decorator.start().to_usize()].trim_end_matches([' ', '\t']);
    above
        .lines()
        .rev()
        .map(str::trim_start)
        .take_while(|line| line.starts_with('#'))
        .any(directives::is_reason_for_below)
}
