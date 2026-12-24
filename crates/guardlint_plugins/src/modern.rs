//! Code that a newer Python has a better way to write.
//!
//! These rules are off by default: whether to modernize is the project's choice. Each says which
//! Python its replacement needs, so none asks for something that the project can't run.

use anyhow::Result;
use guardlint_core::ast::{Expr, ExprCall, PythonVersion};
use guardlint_core::{FileContext, Plugin, PluginConfig, Reporter, Rule, RuleInfo, Target, Use};

use crate::{describe, off_by_default};

pub(crate) struct Modern;

impl Plugin for Modern {
    fn name(&self) -> &'static str {
        "modern"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let modules = ["typing", "typing_extensions"];
        let names = ["TypeVar", "ParamSpec", "TypeVarTuple", "AnyStr"];
        Ok(vec![Box::new(OldGenerics {
            info: needs(
                PythonVersion::PY312,
                off_by_default(describe(
                    "no-old-generics",
                    "Bans TypeVar, ParamSpec, TypeVarTuple and AnyStr, which type parameters replace.",
                    "Write the type parameter where it is used: `class Box[T]:`, \
                     `def first[T](items: list[T]) -> T:` or `type Pair[T] = tuple[T, T]`. A bound \
                     is `[T: Shape]`, `AnyStr` is `[T: (str, bytes)]`, a default is `[T = int]`, a \
                     ParamSpec is `[**P]` and a TypeVarTuple is `[*Ts]`. Leave out the variance, \
                     which type checkers work out: a class with a public attribute that can be set \
                     is invariant, so make that `Final` if the class was covariant. An alias made \
                     with `type` can't be a base class or go in `isinstance`. Change everything \
                     that uses the old one, then delete it.",
                    &[
                        "from typing import TypeVar\nT = TypeVar('T')",
                        "import typing as t\nT_co = t.TypeVar('T_co', bound=int, covariant=True)",
                        "from typing_extensions import TypeVar as Var\nT = Var('T', default=int)",
                        "from typing import ParamSpec\nP = ParamSpec('P')",
                        "from typing_extensions import TypeVarTuple\nTs = TypeVarTuple('Ts')",
                        "from typing import AnyStr\ndef join(a: AnyStr, b: AnyStr) -> AnyStr: ...",
                    ],
                    &[
                        "class Box[T]:\n    def get(self) -> T: ...",
                        "def call[**P, T](f: Callable[P, T], *args: P.args, **kw: P.kwargs) -> T: ...",
                        "type Pair[T] = tuple[T, T]",
                        "from typing import TypeVar\ndef name(var: TypeVar) -> str: ...",
                        "from typing import TypeVar\nisinstance(x, TypeVar)",
                        "class TypeVar: ...\nT = TypeVar()",
                    ],
                )),
            ),
            targets: modules
                .iter()
                .flat_map(|module| names.map(|name| Target::new(format!("{module}.{name}"))))
                .collect(),
            python: config.target_version(),
        })])
    }
}

/// Says which Python has the replacement that a rule asks for.
fn needs(python: PythonVersion, info: RuleInfo) -> RuleInfo {
    RuleInfo {
        needs_python: Some(python),
        ..info
    }
}

struct OldGenerics {
    info: RuleInfo,
    targets: Vec<Target>,
    python: Option<PythonVersion>,
}

impl Rule for OldGenerics {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        let name = found.target.name.rsplit('.').next().unwrap_or_default();
        if name == "AnyStr" {
            report.report(
                found.range,
                "`AnyStr` is a type variable from before Python 3.12",
            );
            return;
        }
        // Only a call declares one. `isinstance(x, TypeVar)` has no newer form.
        let Some(call) = found.call else {
            return;
        };
        // Type parameters can have a default from Python 3.13 on.
        let has_default = call.arguments.find_keyword("default").is_some();
        if has_default
            && self
                .python
                .is_some_and(|python| python < PythonVersion::PY313)
        {
            return;
        }
        let what =
            declared(call).map_or_else(|| "this".to_string(), |variable| format!("`{variable}`"));
        report.report(
            found.range,
            format!("{what} is declared with `{name}`, as before Python 3.12"),
        );
    }
}

/// The name that a declaration gives the variable.
fn declared(call: &ExprCall) -> Option<&str> {
    match call.arguments.find_argument_value("name", 0) {
        Some(Expr::StringLiteral(name)) => Some(name.value.to_str()),
        _ => None,
    }
}
