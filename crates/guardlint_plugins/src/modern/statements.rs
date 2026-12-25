//! Code that is shaped as older versions of Python needed it.

use guardlint_core::ast::{
    CmpOp, Expr, ExprCall, ExprDict, PythonVersion, Stmt, StmtFunctionDef, UnaryOp,
};
use guardlint_core::{FileContext, Reporter, Rule, RuleInfo};

use super::{Statements, newer, without_docstring};
use crate::last_name;

pub(super) fn rules() -> Vec<Box<dyn Rule>> {
    vec![
        Box::new(Statements {
            info: newer(
                PythonVersion::PY313,
                "no-manual-deprecation",
                "Bans functions that only warn that they are deprecated, which warnings.deprecated replaces.",
                "Put `@warnings.deprecated(\"Use new() instead.\")` on the function, or on the class if \
                 this is its `__init__`, and remove the call. It warns in the same way when the code \
                 runs, and type checkers and editors then also point out every use.",
                &[
                    "import warnings\ndef old() -> None:\n    \"\"\"Old.\"\"\"\n    warnings.warn('use new', DeprecationWarning, stacklevel=2)\n    new()",
                    "from warnings import warn\ndef old() -> None:\n    warn('use new', category=PendingDeprecationWarning)",
                    "import warnings\nclass Old:\n    def __init__(self) -> None:\n        message = 'use New'\n        warnings.warn(message, DeprecationWarning)",
                ],
                &[
                    "import warnings\n@warnings.deprecated('use new')\ndef old() -> None: ...",
                    "import warnings\ndef f(x=None) -> None:\n    if x is not None:\n        warnings.warn('x does nothing', DeprecationWarning)",
                    "import warnings\ndef f(x=None) -> None:\n    if x is None:\n        return\n    warnings.warn('x does nothing', DeprecationWarning)",
                    "import warnings\ndef f() -> None:\n    warnings.warn('slow', RuntimeWarning)",
                    "import warnings\ndef __getattr__(name: str) -> object:\n    warnings.warn(name, DeprecationWarning)\n    return 1",
                ],
            ),
            check: manual_deprecation,
        }),
        Box::new(Statements {
            info: newer(
                PythonVersion::PY315,
                "no-object-sentinel",
                "Bans X = object() as a marker, which sentinel replaces.",
                "Write `MISSING = sentinel(\"MISSING\")`. It says its name when printed, stays the same \
                 when copied or pickled, and is its own type: `def f(x: int | MISSING = MISSING)`.",
                &[
                    "_MISSING = object()",
                    "class Settings:\n    UNSET: object = object()",
                    "from typing import Final\nMISSING: Final = object()",
                ],
                &[
                    "MISSING = sentinel('MISSING')",
                    "x = object",
                    "def object(): ...\nx = object()",
                    "x = [object()]",
                ],
            ),
            check: object_sentinel,
        }),
        Box::new(Statements {
            info: newer(
                PythonVersion::PY311,
                "no-manual-file-digest",
                "Bans hashing a file piece by piece, which hashlib.file_digest does.",
                "Use `with path.open(\"rb\") as file: digest = hashlib.file_digest(file, \"sha256\")`. It \
                 needs a real file, a socket or a BytesIO. Keep the loop for anything else, and when the \
                 pieces are also used for something else.",
                &[
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.sha256()\n    while chunk := file.read(8192):\n        digest.update(chunk)",
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.new('md5')\n    for chunk in iter(lambda: file.read(4096), b''):\n        digest.update(chunk)",
                    "import hashlib\nfrom functools import partial\ndef f(file) -> None:\n    digest = hashlib.md5()\n    for chunk in iter(partial(file.read, 4096), b''):\n        digest.update(chunk)",
                    "def f(file, digest) -> None:\n    while True:\n        chunk = file.read(4096)\n        if not chunk:\n            break\n        digest.update(chunk)",
                ],
                &[
                    "import hashlib\ndef f(file) -> None:\n    hashlib.file_digest(file, 'sha256')",
                    "import hashlib\ndef f(file, to) -> None:\n    digest = hashlib.sha256()\n    while chunk := file.read(8192):\n        digest.update(chunk)\n        to.write(chunk)",
                    "def f(file, bar) -> None:\n    while chunk := file.read(8192):\n        bar.update(len(chunk))",
                    "import hmac\ndef f(file) -> None:\n    code = hmac.new(b'key', digestmod='sha256')\n    while chunk := file.read(8192):\n        code.update(chunk)",
                ],
            ),
            check: manual_file_digest,
        }),
        Box::new(DictMerge {
            info: newer(
                PythonVersion::PY39,
                "no-dict-unpack-merge",
                "Bans {**a, **b}, which a | b replaces.",
                "Write `a | b`. As before, `b` wins where both have a key. Both have to be dictionaries: \
                 a Mapping of another kind may not have `|`.",
                &[
                    "a = {1: 2}\nb = {3: 4}\nc = {**a, **b}",
                    "def f(a: dict[str, int], b: dict[str, int], c: dict[str, int]):\n    return {**a, **b, **c}",
                    "def f(a, b):\n    return {**a, **b}",
                    "def f(a: dict[str, int], b=None):\n    if b:\n        a = {**a, **b}",
                ],
                &[
                    "c = {**a, 'key': 1}",
                    "c = {**a}",
                    "c = a | b",
                    "from collections.abc import Mapping\ndef f(a: Mapping[str, int], b: Mapping[str, int]):\n    return {**a, **b}",
                    "f(**a, **b)",
                ],
            ),
        }),
    ]
}

fn manual_deprecation(file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
    let Stmt::FunctionDef(function) = stmt else {
        return;
    };
    // A module's `__getattr__` warns about the name that was asked for.
    if function.name.as_str() == "__getattr__" {
        return;
    }
    // Once something may have returned or branched, only some calls warn.
    let plain = |stmt: &&Stmt| {
        matches!(
            stmt,
            Stmt::Expr(_)
                | Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::Import(_)
                | Stmt::ImportFrom(_)
        )
    };
    let warning = without_docstring(&function.body)
        .iter()
        .take_while(plain)
        .filter_map(|stmt| stmt.as_expr_stmt()?.value.as_call_expr())
        .find(|call| warns_of_deprecation(file, call));
    if let Some(call) = warning {
        report.report(call, deprecated(function));
    }
}

fn deprecated(function: &StmtFunctionDef) -> String {
    match function.name.as_str() {
        "__init__" | "__new__" | "__post_init__" | "__init_subclass__" => {
            "only running the code shows that this class is deprecated".to_string()
        }
        name => format!("only running the code shows that `{name}` is deprecated"),
    }
}

fn warns_of_deprecation(file: &FileContext, call: &ExprCall) -> bool {
    let category = call.arguments.find_argument_value("category", 1);
    let is_deprecation = matches!(
        category.and_then(last_name),
        Some("DeprecationWarning" | "PendingDeprecationWarning")
    );
    is_deprecation
        && last_name(&call.func).is_some()
        && file
            .full_names(&call.func)
            .iter()
            .any(|name| name == "warnings.warn" || name == "_warnings.warn")
}

fn object_sentinel(file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match &*assign.targets {
            [target] => (target, &assign.value),
            _ => return,
        },
        Stmt::AnnAssign(assign) => match &assign.value {
            Some(value) => (&*assign.target, value),
            None => return,
        },
        _ => return,
    };
    if let (Expr::Name(target), Expr::Call(call)) = (target, &**value)
        && call.arguments.is_empty()
        && call
            .func
            .as_name_expr()
            .is_some_and(|name| name.id == "object")
        && file
            .full_names(&call.func)
            .iter()
            .any(|name| name == "builtins.object")
    {
        report.report(
            call,
            format!(
                "`{}` is marked by a bare `object()`, which has no name and no type of its own",
                target.id
            ),
        );
    }
}

fn manual_file_digest(file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
    let Some((header, call)) = hashed_in_pieces(stmt) else {
        return;
    };
    let Expr::Attribute(method) = &*call.func else {
        return;
    };
    let message = "this reads and hashes a file piece by piece";
    match file.type_name(&method.value).as_deref() {
        Some("HASH" | "blake2b" | "blake2s") => report.report(header, message),
        Some(_) => {}
        None => report.report_possible(
            header,
            format!("{message}, if this is a hash: the object has no known type"),
        ),
    }
}

/// The line that a loop starts with and its call of `update`, when all it does is read and update.
fn hashed_in_pieces(stmt: &Stmt) -> Option<(&Expr, &ExprCall)> {
    match stmt {
        Stmt::While(repeat) if repeat.orelse.is_empty() => {
            match (&*repeat.test, repeat.body.as_slice()) {
                // while chunk := file.read(4096):
                (Expr::Named(named), [last]) if is_read(&named.value) => {
                    Some((&*repeat.test, update_with(&named.target, last)?))
                }
                // while True: chunk = file.read(4096), and a way out
                (test, [Stmt::Assign(assign), Stmt::If(leave), last])
                    if is_read(&assign.value)
                        && leave.elif_else_clauses.is_empty()
                        && matches!(leave.body.as_slice(), [Stmt::Break(_)]) =>
                {
                    let [chunk] = assign.targets.as_slice() else {
                        return None;
                    };
                    is_empty(&leave.test, chunk)
                        .then(|| update_with(chunk, last))
                        .flatten()
                        .map(|call| (test, call))
                }
                _ => None,
            }
        }
        // for chunk in iter(lambda: file.read(4096), b""):
        Stmt::For(repeat) if repeat.orelse.is_empty() => {
            let made = repeat.iter.as_call_expr()?;
            let (Some("iter"), [source, _]) = (last_name(&made.func), &*made.arguments.args) else {
                return None;
            };
            let reads = match source {
                Expr::Lambda(lambda) => is_read(&lambda.body),
                Expr::Call(partial) => {
                    last_name(&partial.func) == Some("partial")
                        && partial.arguments.args.first().and_then(last_name) == Some("read")
                }
                _ => false,
            };
            let [last] = repeat.body.as_slice() else {
                return None;
            };
            reads
                .then(|| update_with(&repeat.target, last))
                .flatten()
                .map(|call| (&*repeat.iter, call))
        }
        _ => None,
    }
}

fn is_read(expr: &Expr) -> bool {
    expr.as_call_expr()
        .and_then(|call| call.func.as_attribute_expr())
        .is_some_and(|method| method.attr.as_str() == "read")
}

/// `not chunk`, `chunk == b""` or `len(chunk) == 0`.
fn is_empty(test: &Expr, chunk: &Expr) -> bool {
    match test {
        Expr::UnaryOp(not) => not.op == UnaryOp::Not && is_same_name(&not.operand, chunk),
        Expr::Compare(compare) => {
            matches!(&*compare.ops, [CmpOp::Eq]) && mentions(&compare.operands[0], chunk)
        }
        _ => false,
    }
}

fn mentions(expr: &Expr, name: &Expr) -> bool {
    match expr {
        Expr::Call(call) => call
            .arguments
            .args
            .first()
            .is_some_and(|it| is_same_name(it, name)),
        _ => is_same_name(expr, name),
    }
}

fn is_same_name(one: &Expr, other: &Expr) -> bool {
    match (one, other) {
        (Expr::Name(one), Expr::Name(other)) => one.id == other.id,
        _ => false,
    }
}

/// The call in `digest.update(chunk)`.
fn update_with<'a>(chunk: &Expr, stmt: &'a Stmt) -> Option<&'a ExprCall> {
    let call = stmt.as_expr_stmt()?.value.as_call_expr()?;
    let updates = call.func.as_attribute_expr()?.attr.as_str() == "update";
    let [only] = &*call.arguments.args else {
        return None;
    };
    (updates && call.arguments.keywords.is_empty() && is_same_name(only, chunk)).then_some(call)
}

struct DictMerge {
    info: RuleInfo,
}

impl Rule for DictMerge {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_exprs(&self) -> bool {
        true
    }

    fn on_expr(&self, file: &FileContext, expr: &Expr, report: &mut Reporter) {
        let Expr::Dict(ExprDict { items, .. }) = expr else {
            return;
        };
        if items.len() < 2 || items.iter().any(|item| item.key.is_some()) {
            return;
        }
        let mut is_sure = true;
        for item in items {
            match file.has_attribute(&item.value, "__or__") {
                _ if file.may_be_unknown(&item.value) => is_sure = false,
                Some(false) => return,
                _ => {}
            }
        }
        let message = "this merges dictionaries by unpacking them";
        if is_sure {
            report.report(expr, message);
        } else {
            report.report_possible(
                expr,
                format!("{message}, if they are all dictionaries: one has no known type"),
            );
        }
    }
}
