//! Imports that only older versions of Python need.

use guardlint_core::ast::{
    ExceptHandler, Expr, PythonVersion, Stmt, StmtIf, StmtImport, StmtImportFrom,
};
use guardlint_core::{FileContext, Ranged, Reporter, Rule, RuleInfo};

use super::{Statements, newer};
use crate::last_name;

pub(super) fn rules(python: Option<PythonVersion>) -> Vec<Box<dyn Rule>> {
    vec![
        Box::new(Backports::new(python)),
        Box::new(Fallbacks::new(python)),
        Box::new(Statements {
            info: newer(
                PythonVersion::PY314,
                "no-future-annotations",
                "Bans from __future__ import annotations.",
                "Delete it. Python 3.14 reads annotations only when something asks for them, so names \
                 that are defined further down work without it and without quotes. This import turns \
                 them into text instead, and will go away after 2029. First check that libraries which \
                 read your annotations, such as Pydantic, are new enough. Names imported under \
                 `if TYPE_CHECKING:` are missing when the code runs, so code that reads annotations \
                 with them must ask for `annotationlib.Format.FORWARDREF`, as in \
                 `inspect.signature(f, annotation_format=annotationlib.Format.FORWARDREF)`. From \
                 Python 3.15 on, import them with `lazy` instead.",
                &[
                    "from __future__ import annotations",
                    "from __future__ import annotations, generator_stop",
                    "from __future__ import annotations\nfrom typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from app import User",
                ],
                &[
                    "from __future__ import generator_stop",
                    "from .__future__ import annotations",
                ],
            ),
            check: future_annotations,
        }),
        Box::new(TypeOnlyImports {
            info: newer(
                PythonVersion::PY315,
                "no-type-checking-imports",
                "Bans imports under if TYPE_CHECKING, which lazy imports replace.",
                "Write `lazy from shapes import Circle` at the top of the file instead. The module is \
                 only loaded when the name is used, or when something reads the annotations, as \
                 `@dataclass` and `NamedTuple` do at once. Code that reads the annotations finds \
                 the name. This still breaks import cycles, as long as the annotations of a data class \
                 are not in quotes or turned into text by `from __future__ import annotations`. Keep imports \
                 from `_typeshed` as they are: that module does not exist when the code runs.",
                &[
                    "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shapes import Circle",
                    "import typing\nif typing.TYPE_CHECKING:\n    import shapes\n    Circle = shapes.Circle",
                ],
                &[
                    "lazy from shapes import Circle",
                    "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shapes import Circle\nelse:\n    Circle = object",
                    "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shapes import *",
                    "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    Circle = object",
                    "from typing import TYPE_CHECKING\ndef f():\n    if TYPE_CHECKING:\n        import shapes",
                    "from flags import READY\nif READY:\n    import shapes",
                    "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from _typeshed.wsgi import WSGIApplication",
                ],
            ),
        }),
    ]
}

/// A package that brings something from a newer Python to older ones, the first Python that has it,
/// and what to use there. With a name behind the package, only that name has a counterpart.
type Backport = (&'static str, PythonVersion, &'static str);

/// `zoneinfo` reads the time zones of the system, or else those of the package `tzdata`.
const ZONEINFO: &str =
    "zoneinfo, and add the package tzdata for systems without time zones, such as Windows";

const BACKPORTS: &[Backport] = &[
    ("async_timeout", PythonVersion::PY311, "asyncio.timeout"),
    (
        "backports.asyncio.runner",
        PythonVersion::PY311,
        "asyncio.Runner",
    ),
    (
        "backports.cached_property.cached_property",
        PythonVersion::PY38,
        "functools.cached_property",
    ),
    (
        "backports.datetime_fromisoformat",
        PythonVersion::PY311,
        "datetime.fromisoformat",
    ),
    (
        "backports.strenum.StrEnum",
        PythonVersion::PY311,
        "enum.StrEnum",
    ),
    ("backports.tarfile", PythonVersion::PY312, "tarfile"),
    ("backports.zoneinfo", PythonVersion::PY39, ZONEINFO),
    (
        "backports.zstd",
        PythonVersion::PY314,
        "compression.zstd, tarfile or zipfile",
    ),
    (
        "cached_property.cached_property",
        PythonVersion::PY38,
        "functools.cached_property",
    ),
    (
        "exceptiongroup",
        PythonVersion::PY311,
        "the built-in ExceptionGroup",
    ),
    (
        "importlib_metadata",
        PythonVersion::PY310,
        "importlib.metadata",
    ),
    (
        "importlib_resources",
        PythonVersion::PY310,
        "importlib.resources",
    ),
    (
        "pkg_resources",
        PythonVersion::PY310,
        "importlib.metadata, importlib.resources or the package packaging",
    ),
    ("pytz", PythonVersion::PY39, ZONEINFO),
    (
        "strenum.StrEnum",
        PythonVersion::PY311,
        "enum.StrEnum, where auto() gives the name in lower case",
    ),
    ("taskgroup", PythonVersion::PY311, "asyncio.TaskGroup"),
    (
        "toml",
        PythonVersion::PY311,
        "tomllib to read, and the package tomli-w to write",
    ),
    ("tomli", PythonVersion::PY311, "tomllib"),
];

struct Backports {
    info: RuleInfo,
    python: Option<PythonVersion>,
}

impl Backports {
    fn new(python: Option<PythonVersion>) -> Self {
        let mut rule = Self {
            info: newer(
                PythonVersion::PY38,
                "no-backports",
                "Bans packages that the standard library has made unnecessary, such as pytz and tomli.",
                "Use the module of the standard library that the message names, and remove the package from \
                 the dependencies. They are not always the same: `tomllib` only reads, and takes a file \
                 opened with \"rb\", and a `zoneinfo.ZoneInfo` goes straight into `tzinfo=`, without \
                 pytz's `localize`.",
                &[
                    "import tomli as tomllib",
                    "from importlib_metadata import version",
                    "from backports.zoneinfo import ZoneInfo",
                    "def f() -> None:\n    import pkg_resources",
                ],
                &[
                    "import zoneinfo, tomllib",
                    "from importlib.metadata import version",
                    "from .toml import load",
                    "import tomli_w",
                    "import tomlkit",
                    "from cached_property import cached_property_with_ttl",
                    "from backports import something_else",
                ],
            ),
            python,
        };
        // One for each package, so that the tests show what is said about it.
        rule.info.bad.extend(BACKPORTS.iter().map(|(package, ..)| {
            package.rsplit_once('.').map_or_else(
                || format!("import {package}"),
                |(module, name)| format!("from {module} import {name}"),
            )
        }));
        rule
    }

    fn check(&self, imported: &str, at: impl Ranged, report: &mut Reporter) -> bool {
        let found = BACKPORTS.iter().find(|(package, since, _)| {
            let rest = imported.strip_prefix(package);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                && self.python.is_none_or(|python| python >= *since)
        });
        if let Some((package, since, instead)) = found {
            report.report(
                at,
                format!("`{package}` is not needed since Python {since}: use {instead}"),
            );
        }
        found.is_some()
    }
}

impl Rule for Backports {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, _: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        match stmt {
            Stmt::Import(import) => {
                for alias in &import.names {
                    self.check(&alias.name, alias, report);
                }
            }
            Stmt::ImportFrom(import) => {
                let Some(module) = absolute(import) else {
                    return;
                };
                if self.check(module, stmt, report) {
                    return;
                }
                // `from backports import zoneinfo`
                for alias in &import.names {
                    self.check(&format!("{module}.{}", alias.name), alias, report);
                }
            }
            _ => {}
        }
    }
}

/// The module of `from module import name`, unless it is relative.
fn absolute(import: &StmtImportFrom) -> Option<&str> {
    let module = import.module.as_ref()?;
    (import.level == 0).then_some(module.as_str())
}

struct Fallbacks {
    info: RuleInfo,
    /// The oldest Python that the project supports, when that is known.
    python: Option<PythonVersion>,
}

impl Fallbacks {
    fn new(python: Option<PythonVersion>) -> Self {
        Self {
            info: newer(
                // The stubs that say what is where no longer cover older versions.
                PythonVersion::PY310,
                "no-import-fallback",
                "Bans except ImportError around what every supported Python has.",
                "Keep only the import, without `try`. What is in the `except` never runs, so delete \
                 it with everything that only it needs, such as a dependency or a flag. Keep what is in \
                 `else` or `finally`: it always runs.",
                &[
                    "try:\n    import tomllib\nexcept ImportError:\n    import tomli as tomllib",
                    "try:\n    from typing import override\nexcept ImportError:\n    from typing_extensions import override",
                    "try:\n    import zoneinfo\n    HAS_ZONES = True\nexcept ModuleNotFoundError:\n    HAS_ZONES = False",
                    "try:\n    from collections.abc import Mapping, Sequence\nexcept (ImportError, AttributeError):\n    from collections import Mapping, Sequence",
                ],
                &[
                    "import tomllib",
                    "try:\n    import yaml\nexcept ImportError:\n    yaml = None",
                    "try:\n    import readline\nexcept ImportError:\n    readline = None",
                    "try:\n    from tarfile import data_filter\nexcept ImportError:\n    data_filter = None",
                    "try:\n    from os import fork\nexcept ImportError:\n    fork = None",
                    "try:\n    from . import json\nexcept ImportError:\n    json = None",
                    "try:\n    import json\n    load_plugins()\nexcept ImportError:\n    pass",
                    "try:\n    import json\n    import yaml\nexcept ImportError:\n    yaml = None",
                    "try:\n    import json\nexcept ValueError:\n    pass",
                    "try:\n    from typing import NotThere\nexcept ImportError:\n    NotThere = None",
                ],
            ),
            python,
        }
    }

    /// The modules that a statement imports, if none of it can fail.
    fn always_there(&self, file: &FileContext, stmt: &Stmt) -> Option<Vec<String>> {
        // When the project does not say, it chose the rule: go by the newest.
        let python = self
            .python
            .or_else(|| PythonVersion::iter().last())
            .unwrap_or_default();
        let has = |module: &str, name| file.always_in_standard_library(module, name, python);
        match stmt {
            Stmt::Import(StmtImport { names, .. }) => names
                .iter()
                .map(|alias| has(&alias.name, None).then(|| format!("`{}`", alias.name)))
                .collect(),
            Stmt::ImportFrom(import) => {
                let module = absolute(import)?;
                let names = import.names.iter();
                names
                    .map(|alias| {
                        has(module, Some(&alias.name)).then(|| format!("`{module}.{}`", alias.name))
                    })
                    .collect()
            }
            // A flag, as in `HAS_TOML = True`.
            Stmt::Assign(assign) if assign.value.is_literal_expr() => Some(Vec::new()),
            Stmt::Pass(_) => Some(Vec::new()),
            _ => None,
        }
    }
}

impl Rule for Fallbacks {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::Try(attempt) = stmt else {
            return;
        };
        let catches = |ExceptHandler::ExceptHandler(handler): &ExceptHandler| {
            handler.type_.as_deref().is_some_and(catches_import_error)
        };
        if !attempt.handlers.iter().any(catches) {
            return;
        }
        let imported: Option<Vec<_>> = attempt
            .body
            .iter()
            .map(|stmt| self.always_there(file, stmt))
            .collect();
        let names = imported.unwrap_or_default().concat();
        let first = attempt
            .body
            .iter()
            .find(|stmt| stmt.is_import_stmt() || stmt.is_import_from_stmt());
        if let Some(first) = first
            && !names.is_empty()
        {
            let (verb, they) = if names.len() == 1 {
                ("is", "it")
            } else {
                ("are", "they")
            };
            let since = self.python.map_or_else(String::new, |python| {
                format!(" since Python {python} at the latest")
            });
            report.report(
                first,
                format!(
                    "{} {verb} in the standard library{since}, so {they} can be imported without a \
                     fallback",
                    names.join(", ")
                ),
            );
        }
    }
}

fn catches_import_error(caught: &Expr) -> bool {
    match caught {
        Expr::Tuple(errors) => errors.iter().any(catches_import_error),
        _ => matches!(
            last_name(caught),
            Some("ImportError" | "ModuleNotFoundError")
        ),
    }
}

fn future_annotations(file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
    if let Stmt::ImportFrom(import) = stmt
        && absolute(import) == Some("__future__")
        && let Some(alias) = import.names.iter().find(|it| &it.name == "annotations")
    {
        let is_import = |stmt: &Stmt| stmt.is_import_stmt() || stmt.is_import_from_stmt();
        let mut type_only = file.module().body.iter().filter_map(only_for_types);
        let message = if type_only.any(|choice| choice.body.iter().any(is_import)) {
            "Python 3.14 no longer needs this import, but without it, reading an annotation fails \
             if it has a name that is only imported under `if TYPE_CHECKING:`"
        } else {
            "Python 3.14 no longer needs this import"
        };
        report.report(alias, message);
    }
}

/// An `if TYPE_CHECKING:`, whose names are missing when the code runs. With an `else`, they are
/// something else then.
fn only_for_types(stmt: &Stmt) -> Option<&StmtIf> {
    let choice = stmt.as_if_stmt()?;
    (last_name(&choice.test) == Some("TYPE_CHECKING") && choice.elif_else_clauses.is_empty())
        .then_some(choice)
}

struct TypeOnlyImports {
    info: RuleInfo,
}

impl Rule for TypeOnlyImports {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    // Only the top of a module can have lazy imports, so nothing in a function or class counts.
    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for choice in file.module().body.iter().filter_map(only_for_types) {
            let can_be_lazy = |stmt: &&Stmt| match stmt {
                Stmt::Import(import) => !import.names.iter().all(|it| is_only_in_stubs(&it.name)),
                Stmt::ImportFrom(import) => {
                    import.names.iter().all(|it| &it.name != "*")
                        && !absolute(import).is_some_and(is_only_in_stubs)
                }
                _ => false,
            };
            if choice.body.iter().any(|stmt| can_be_lazy(&stmt)) {
                report.report(
                    &*choice.test,
                    "these imports are missing when the code runs, which `lazy` imports are not",
                );
            }
        }
    }
}

/// `_typeshed` is there for type checkers only, so a lazy import of it fails when the name is used.
fn is_only_in_stubs(module: &str) -> bool {
    module == "_typeshed" || module.starts_with("_typeshed.")
}
