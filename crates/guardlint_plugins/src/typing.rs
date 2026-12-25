//! Ways to switch the type checker off.

use anyhow::Result;
use guardlint_core::ast::token::TokenKind;
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Target, Use, directives,
};

use crate::{describe, off_by_default};

pub(crate) struct Typing;

impl Plugin for Typing {
    fn name(&self) -> &'static str {
        "typing"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(BannedName {
                info: off_by_default(describe(
                    "no-any",
                    "Bans typing.Any.",
                    "Write the real type. If it is not known here, use `object` and check it with \
                     isinstance, or describe what you need with a Protocol or a TypeVar.",
                    &[
                        "from typing import Any\nx: Any = 1",
                        "import typing as t\ndef f(x: dict[str, t.Any]) -> None: ...",
                        "from typing import Any as Whatever\ndef f() -> Whatever: ...",
                        "from typing_extensions import Any\nx: Any = 1",
                    ],
                    &[
                        "x: object = 1",
                        "class Any: ...\nx: Any = Any()",
                        "any([1])",
                    ],
                )),
                message: "`Any` switches off type checking for everything it touches",
                targets: vec![Target::new("typing.Any")],
            }),
            Box::new(BannedName {
                info: off_by_default(describe(
                    "no-cast",
                    "Bans typing.cast.",
                    "Narrow the type with isinstance or an assert, which are checked when the code \
                     runs, or fix the type where the value comes from.",
                    &[
                        "from typing import cast\nx = cast(int, y)",
                        "import typing\nx = typing.cast('int', y)",
                    ],
                    &["def cast(a, b): ...\ncast(1, 2)", "int(y)"],
                )),
                message: "`cast` tells the type checker something that nothing verifies",
                targets: vec![Target::new("typing.cast")],
            }),
            Box::new(UnexplainedIgnore {
                info: describe(
                    "no-unexplained-ignore",
                    "Bans switching off a check without saying why.",
                    "Fix what the checker found. If it is wrong, name the exact code and add the \
                     reason: `# type: ignore[arg-type]  # the stub is out of date`.",
                    &[
                        "x = 1  # type: ignore",
                        "x = 1  # type: ignore[arg-type]",
                        "x = 1  # noqa",
                        "x = 1  # noqa: BLE001, E501",
                        "x = 1  # pyright: ignore[reportGeneralTypeIssues]",
                        "x = 1  # pyrefly: ignore",
                        "# ruff: noqa: E501",
                        "# mypy: ignore-errors",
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
                        "# pyre-ignore-all-errors",
                        "x = 1  # type: ignore[arg-type]  # x",
                        "x = 1  # type: ignore[arg-type] the stub is out of date",
                        "x = 1  # nosec",
                        "x = 1  # nosec B602",
                        "# mypy: allow-untyped-defs",
                        "# mypy: disallow-untyped-defs=False",
                        "# mypy: no-strict-optional",
                    ],
                    &[
                        "x = 1  # type: ignore[arg-type]  # the stub is out of date",
                        "x = 1  # noqa: BLE001 - any loader failure is reported",
                        "x = 1  # pyrefly: ignore[bad-return] numpy returns a scalar",
                        "x = 1  # noqa: F401 re-exported",
                        "# pylint: disable = no-member because the module builds it at run time",
                        "# mypy: ignore-errors=False",
                        "# mypy: disallow-untyped-defs, no-implicit-optional",
                        "x = 1  # nosec B602 the command is a constant",
                        "x = 1  # a comment about noqa",
                        "x = '# type: ignore'",
                    ],
                ),
            }),
        ])
    }
}

struct BannedName {
    info: RuleInfo,
    message: &'static str,
    targets: Vec<Target>,
}

impl Rule for BannedName {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        report.report(found.range, self.message);
    }
}

struct UnexplainedIgnore {
    info: RuleInfo,
}

impl Rule for UnexplainedIgnore {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for token in file.tokens() {
            if token.kind() != TokenKind::Comment {
                continue;
            }
            let comment = file.text(token.range());
            let Some(what) = directives::switched_off(comment) else {
                continue;
            };
            if !directives::gives_reason(comment) {
                report.report(token, format!("`{what}` gives no reason"));
            } else if directives::is_unread_by_mypy(comment) {
                report.report(
                    token,
                    format!("`{what}` needs a `#` before its reason, or mypy does not read it"),
                );
            }
        }
    }
}
