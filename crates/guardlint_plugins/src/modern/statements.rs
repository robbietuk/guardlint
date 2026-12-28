//! Code that is shaped as older versions of Python needed it.

use std::collections::HashSet;

use guardlint_core::ast::visitor::{Visitor, walk_body, walk_expr, walk_stmt};
use guardlint_core::ast::{
    CmpOp, Decorator, Expr, ExprCall, ExprDict, Number, PythonVersion, Stmt, StmtClassDef,
    StmtFunctionDef, UnaryOp,
};
use guardlint_core::{FileContext, Ranged, Reporter, Rule, RuleInfo};

use super::{Statements, newer, without_docstring};
use crate::last_name;

pub(super) fn rules() -> Vec<Box<dyn Rule>> {
    vec![
        Box::new(Statements {
            info: newer(
                PythonVersion::PY313,
                "no-manual-deprecation",
                "Bans functions that only warn that they are deprecated, which warnings.deprecated replaces.",
                "Put `@warnings.deprecated(\"Use new() instead.\")` on the function, under \
                 `@property` or `@classmethod` if it has that, or on the class if this is its `__init__`, and remove the call. Type checkers and editors then point out \
                 every use, and it still warns when the code runs. Add `category=` when that is not \
                 DeprecationWarning. On a class it also warns when someone inherits from it, and on a \
                 generator it warns at the call.",
                &[
                    "import warnings\ndef old() -> None:\n    \"\"\"Old.\"\"\"\n    warnings.warn('use new', DeprecationWarning, stacklevel=2)\n    new()",
                    "from warnings import warn\ndef old() -> None:\n    warn('use new', category=PendingDeprecationWarning)",
                    "import warnings\nclass Old:\n    def __init__(self) -> None:\n        message = 'use New'\n        warnings.warn(message, DeprecationWarning)",
                    "import warnings\ndef old() -> None:\n    message: str = f'{__name__}.old does nothing'\n    warnings.warn(message, DeprecationWarning, stacklevel=2)",
                    "import warnings\n@warnings.deprecated('use new', category=None)\ndef old() -> None:\n    warnings.warn('use new', DeprecationWarning, stacklevel=2)",
                    "import warnings\n@warnings.deprecated('use new')\ndef old() -> None:\n    warnings.warn('use new', DeprecationWarning, stacklevel=2)",
                ],
                &[
                    "import warnings\n@warnings.deprecated('use new')\ndef old() -> None: ...",
                    "import warnings\ndef f(x=None) -> None:\n    if x is not None:\n        warnings.warn('x does nothing', DeprecationWarning)",
                    "import warnings\ndef f(x=None) -> None:\n    if x is None:\n        return\n    warnings.warn('x does nothing', DeprecationWarning)",
                    "import warnings\ndef f() -> None:\n    warnings.warn('slow', RuntimeWarning)",
                    "import warnings\ndef warn_deprecated(message: str) -> None:\n    warnings.warn(message, DeprecationWarning, stacklevel=3)",
                    // It blames the caller of its caller.
                    "import warnings\ndef _warn_old_keys() -> None:\n    warnings.warn('keys are deprecated', DeprecationWarning, stacklevel=3)",
                    // It warns about an argument.
                    "import warnings\ndef _warn_about_color() -> None:\n    warnings.warn('color is deprecated', DeprecationWarning, stacklevel=2)",
                    "import warnings\ndef test_warning() -> None:\n    warnings.warn('old', DeprecationWarning)",
                    "import warnings\ndef f(name: str) -> None:\n    message = 'old'\n    message = f'{message} {name}'\n    warnings.warn(message, DeprecationWarning)",
                    "import warnings\ndef deprecated(f):\n    def wrapper(*args):\n        warnings.warn(f'{f.__name__} is deprecated', DeprecationWarning)\n        return f(*args)\n    return wrapper",
                    "import warnings\nclass Session:\n    def __init_subclass__(cls) -> None:\n        warnings.warn('do not inherit', DeprecationWarning)",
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
                 when copied, or pickled if it is at the top of a module, and is its own type: `def f(x: int | MISSING = MISSING)`.",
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
        Box::new(FileDigest {
            info: newer(
                PythonVersion::PY311,
                "no-manual-file-digest",
                "Bans hashing a file piece by piece, which hashlib.file_digest does.",
                "Use `with path.open(\"rb\") as file: digest = hashlib.file_digest(file, \"sha256\")`. It \
                 needs a real file, a socket or a BytesIO. It hashes a file from where it is, but a BytesIO from the start. For a hash that has settings, \
                 such as `digest_size=8` or `usedforsecurity=False`, or other data in it, pass \
                 `lambda: digest` instead of the name, which leaves them out. Keep the loop for anything else.",
                &[
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.sha256()\n    while chunk := file.read(8192):\n        digest.update(chunk)",
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.new('md5')\n    for chunk in iter(lambda: file.read(4096), b''):\n        digest.update(chunk)",
                    "import hashlib\nfrom functools import partial\ndef f(file) -> None:\n    digest = hashlib.md5()\n    for chunk in iter(partial(file.read, 4096), b''):\n        digest.update(chunk)",
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.md5()\n    chunk = file.read(4096)\n    while chunk:\n        digest.update(chunk)\n        chunk = file.read(4096)",
                    "import hashlib\ndef f(file) -> str:\n    digest = hashlib.md5()\n    while True:\n        chunk = file.read(4096)\n        if not chunk:\n            return digest.hexdigest()\n        digest.update(chunk)",
                    "def f(file, digest) -> None:\n    while True:\n        chunk = file.read(4096)\n        if not chunk:\n            break\n        digest.update(chunk)",
                ],
                &[
                    "import hashlib\ndef f(file) -> None:\n    hashlib.file_digest(file, 'sha256')",
                    "import hashlib\ndef f(file, to) -> None:\n    digest = hashlib.sha256()\n    while chunk := file.read(8192):\n        digest.update(chunk)\n        to.write(chunk)",
                    // What comes first is not from the file.
                    "import hashlib\ndef f(file, chunk) -> None:\n    digest = hashlib.sha256()\n    while chunk:\n        digest.update(chunk)\n        chunk = file.read(8192)",
                    "def f(file, bar) -> None:\n    while chunk := file.read(8192):\n        bar.update(len(chunk))",
                    "import hashlib\ndef f(file, stop) -> None:\n    digest = hashlib.sha256()\n    while not stop.is_set():\n        chunk = file.read(4096)\n        if not chunk:\n            break\n        digest.update(chunk)",
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.sha256()\n    while True:\n        chunk = file.read(3)\n        if chunk == b'END':\n            break\n        digest.update(chunk)",
                    "import hashlib\ndef f(file) -> None:\n    digest = hashlib.sha256()\n    for chunk in iter(lambda: file.read(3), b'END'):\n        digest.update(chunk)",
                    "import hmac\ndef f(file) -> None:\n    code = hmac.new(b'key', digestmod='sha256')\n    while chunk := file.read(8192):\n        code.update(chunk)",
                ],
            ),
        }),
        Box::new(DictMerge {
            info: newer(
                PythonVersion::PY39,
                "no-dict-unpack-merge",
                "Bans {**a, **b}, which a | b replaces.",
                "Write `a | b`. As before, `b` wins where both have a key. Both have to be dictionaries: \
                 a Mapping of another kind may not have `|`, and `|` on a Counter does something else.",
                &[
                    "a = {1: 2}\nb = {3: 4}\nc = {**a, **b}",
                    "def f(a: dict[str, int], b: dict[str, int], c: dict[str, int]):\n    return {**a, **b, **c}",
                    "def f(a, b):\n    return {**a, **b}",
                    "def f(a: dict[str, int], b=None):\n    if b:\n        a = {**a, **b}",
                ],
                &[
                    "c = {**a, 'key': 1}",
                    "c = {**a}",
                    "from collections import Counter\na = Counter('aa')\nb = Counter('a')\nc = {**a, **b}",
                    "from collections import defaultdict\na = defaultdict(int)\nb = {1: 2}\nc = {**a, **b}",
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
    // A module's `__getattr__` warns about the name that was asked for, and `__init_subclass__` only
    // about inheriting.
    if matches!(function.name.as_str(), "__getattr__" | "__init_subclass__") {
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
    let mut fixed = HashSet::new();
    let body = without_docstring(&function.body);
    for stmt in body.iter().take_while(plain) {
        match stmt {
            Stmt::Assign(assign) => note(file, &assign.targets, &assign.value, &mut fixed),
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    note(
                        file,
                        std::slice::from_ref(&assign.target),
                        value,
                        &mut fixed,
                    );
                }
            }
            Stmt::Expr(expr) => {
                if let Expr::Call(call) = &*expr.value
                    && warns_of_deprecation(file, call)
                {
                    let message = call.arguments.find_argument_value("message", 0);
                    if message.is_some_and(|message| is_fixed(file, message, &fixed))
                        && !(only_warns(body) && is_about_others(function, call))
                    {
                        report.report(call, deprecated(file, function));
                    }
                    return;
                }
            }
            _ => {}
        }
    }
}

/// Remembers which names hold a text that is the same for every call.
fn note<'a>(file: &FileContext, targets: &'a [Expr], value: &Expr, fixed: &mut HashSet<&'a str>) {
    let is_fixed = is_fixed(file, value, fixed);
    for name in targets.iter().filter_map(Expr::as_name_expr) {
        if is_fixed {
            fixed.insert(name.id.as_str());
        } else {
            fixed.remove(name.id.as_str());
        }
    }
}

/// Whether a function that warns does nothing else.
fn only_warns(body: &[Stmt]) -> bool {
    let does_more = |stmt: &&Stmt| {
        !matches!(
            stmt,
            Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::Import(_) | Stmt::ImportFrom(_)
        )
    };
    body.iter().filter(does_more).count() == 1
}

/// Whether a function that only warns is a helper that does so about something else, such as an
/// old argument. `stacklevel=3` points at the caller of the caller, and `_warn_old_color` says it.
/// A test warns to see what happens then.
fn is_about_others(function: &StmtFunctionDef, call: &ExprCall) -> bool {
    let name = &function.name;
    if name.starts_with("test_") || name.split('_').any(|word| word.starts_with("warn")) {
        return true;
    }
    let level = call.arguments.find_argument_value("stacklevel", 2);
    level.and_then(Expr::as_number_literal_expr).is_some_and(
        |level| matches!(&level.value, Number::Int(value) if value.as_u8().is_some_and(|it| it > 2)),
    )
}

/// Whether a message is the same for every call: a decorator can't say anything else. A text that
/// comes from a parameter or from the function around it belongs to a helper that warns about others.
fn is_fixed(file: &FileContext, message: &Expr, fixed: &HashSet<&str>) -> bool {
    struct Finder<'n, 'f> {
        file: &'n FileContext<'f>,
        fixed: &'n HashSet<&'n str>,
        varies: bool,
    }
    impl<'a> Visitor<'a> for Finder<'_, '_> {
        fn visit_expr(&mut self, expr: &'a Expr) {
            // A constant of a class, going by the names too: `Messages.OLD`.
            if let Expr::Attribute(constant) = expr
                && !constant.attr.contains(char::is_lowercase)
                && let Expr::Name(class) = &*constant.value
                && class.id.starts_with(char::is_uppercase)
                && !is_defined_inside(self.file, &constant.value)
            {
                return;
            }
            if let Expr::Name(name) = expr {
                let name = name.id.as_str();
                // A constant of the module, going by its name.
                let is_constant = name == "__name__" || !name.contains(char::is_lowercase);
                self.varies |= !is_constant && !self.fixed.contains(name);
            }
            walk_expr(self, expr);
        }
    }
    let mut finder = Finder {
        file,
        fixed,
        varies: false,
    };
    finder.visit_expr(message);
    !finder.varies
}

/// Whether a name may be a parameter, or anything else that belongs to a function or class.
fn is_defined_inside(file: &FileContext, name: &Expr) -> bool {
    let defined = file.defined_at(name);
    defined.iter().flatten().any(|place| {
        file.module().body.iter().any(|stmt| {
            let head = match stmt {
                Stmt::FunctionDef(function) => &function.name,
                Stmt::ClassDef(class) => &class.name,
                _ => return false,
            };
            // `class Messages:` starts before its name.
            head.end() <= place.start() && place.end() <= stmt.end()
        })
    })
}

fn deprecated(file: &FileContext, function: &StmtFunctionDef) -> String {
    let is_constructor = matches!(
        function.name.as_str(),
        "__init__" | "__new__" | "__post_init__"
    );
    let own = format!("`{}`", function.name);
    let (what, mark) = if let Some(mark) = marked_deprecated(file, &function.decorator_list) {
        (own, Some(mark))
    } else if is_constructor {
        let around = class_around(file, function);
        let mark = around.and_then(|around| marked_deprecated(file, &around.decorator_list));
        ("this class".to_string(), mark)
    } else {
        (own, None)
    };
    match mark {
        None => format!("only running the code shows that {what} is deprecated"),
        Some(mark) if is_silent(mark) => format!(
            "{what} has `@deprecated` and warns by hand too: remove `category=None` and this call"
        ),
        Some(_) => format!("{what} has `@deprecated`, which warns already: remove this call"),
    }
}

/// The call in `@warnings.deprecated("Use new() instead.")`.
fn marked_deprecated<'a>(file: &FileContext, decorators: &'a [Decorator]) -> Option<&'a ExprCall> {
    let mut calls = decorators
        .iter()
        .filter_map(|decorator| decorator.expression.as_call_expr());
    calls.find(|call| {
        file.full_names(&call.func).iter().any(|name| {
            matches!(
                name.as_str(),
                "warnings.deprecated" | "_warnings.deprecated" | "typing_extensions.deprecated"
            )
        })
    })
}

/// With `category=None`, `@deprecated` only tells type checkers and doesn't warn.
fn is_silent(mark: &ExprCall) -> bool {
    let category = mark.arguments.find_keyword("category");
    category.is_some_and(|category| category.value.is_none_literal_expr())
}

/// The class that a method is in.
fn class_around<'a>(file: &FileContext<'a>, method: &StmtFunctionDef) -> Option<&'a StmtClassDef> {
    struct Finder<'a, 'm> {
        method: &'m StmtFunctionDef,
        class: Option<&'a StmtClassDef>,
    }
    impl<'a> Visitor<'a> for Finder<'a, '_> {
        fn visit_body(&mut self, body: &'a [Stmt]) {
            let at = body.partition_point(|stmt| stmt.end() < self.method.end());
            if let Some(stmt) = body.get(at) {
                self.visit_stmt(stmt);
            }
        }

        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            if !stmt.range().contains_range(self.method.range) {
                return;
            }
            match stmt {
                Stmt::ClassDef(class) => self.class = Some(class),
                Stmt::FunctionDef(function) if function.range == self.method.range => return,
                Stmt::FunctionDef(_) => self.class = None,
                _ => {}
            }
            walk_stmt(self, stmt);
        }

        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut finder = Finder {
        method,
        class: None,
    };
    finder.visit_body(&file.module().body);
    finder.class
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
        // In a function, `sentinel = sentinel("sentinel")` reads the name before it has a value.
        // Elsewhere it hides the builtin from the code after it.
        let rename = if target.id == "sentinel" {
            ". Give it another name too: `sentinel` is now the builtin that makes one"
        } else {
            ""
        };
        report.report(
            call,
            format!(
                "`{}` is a bare `object()`, which no type can name and whose copy is another object{rename}",
                target.id
            ),
        );
    }
}

struct FileDigest {
    info: RuleInfo,
}

impl Rule for FileDigest {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    // What a loop starts with may be read just before it, so this looks at whole blocks.
    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if file.mentions("update") && file.mentions("read") {
            Blocks { file, report }.visit_body(&file.module().body);
        }
    }
}

struct Blocks<'r, 'f> {
    file: &'r FileContext<'f>,
    report: &'r mut Reporter,
}

impl<'a> Visitor<'a> for Blocks<'_, '_> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        for (at, stmt) in body.iter().enumerate() {
            let before = at.checked_sub(1).and_then(|at| body.get(at));
            manual_file_digest(self.file, before, stmt, self.report);
        }
        walk_body(self, body);
    }

    // There are no statements in an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

fn manual_file_digest(
    file: &FileContext,
    before: Option<&Stmt>,
    stmt: &Stmt,
    report: &mut Reporter,
) {
    let Some((header, call)) =
        hashed_in_pieces(stmt).or_else(|| hashed_after_a_read(file, before?, stmt))
    else {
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

/// `chunk = file.read(4096)`, and then `while chunk:` with the same line at the end.
fn hashed_after_a_read<'a>(
    file: &FileContext,
    before: &Stmt,
    stmt: &'a Stmt,
) -> Option<(&'a Expr, &'a ExprCall)> {
    let (Stmt::Assign(first), Stmt::While(repeat)) = (before, stmt) else {
        return None;
    };
    let [update, Stmt::Assign(again)] = repeat.body.as_slice() else {
        return None;
    };
    let [chunk] = first.targets.as_slice() else {
        return None;
    };
    (repeat.orelse.is_empty()
        && is_read(&first.value)
        && is_same_name(&repeat.test, chunk)
        && file.text(first) == file.text(again))
    .then(|| update_with(chunk, update))
    .flatten()
    .map(|call| (&*repeat.test, call))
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
                    if is_always_true(test)
                        && is_read(&assign.value)
                        && leave.elif_else_clauses.is_empty()
                        && matches!(leave.body.as_slice(), [Stmt::Break(_) | Stmt::Return(_)]) =>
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
            let (Some("iter"), [source, Expr::BytesLiteral(end)]) =
                (last_name(&made.func), &*made.arguments.args)
            else {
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
            (reads && end.value.is_empty())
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
            let ([CmpOp::Eq], [left, right]) = (&*compare.ops, &*compare.operands) else {
                return false;
            };
            match (left, right) {
                (Expr::Name(_), Expr::BytesLiteral(bytes)) => {
                    is_same_name(left, chunk) && bytes.value.is_empty()
                }
                (Expr::Call(call), Expr::NumberLiteral(number)) => {
                    last_name(&call.func) == Some("len")
                        && matches!(&*call.arguments.args, [only] if is_same_name(only, chunk))
                        && matches!(&number.value, Number::Int(value) if *value == 0)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_always_true(test: &Expr) -> bool {
    match test {
        Expr::BooleanLiteral(literal) => literal.value,
        Expr::NumberLiteral(number) => {
            matches!(&number.value, Number::Int(value) if *value == 1)
        }
        _ => false,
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
                _ => match file.type_name(&item.value) {
                    Some(kind) if is_plain_dict(&kind) => {}
                    // There `|` counts, looks in both, or keeps making up values.
                    Some(kind)
                        if ["ChainMap[", "Counter[", "defaultdict["]
                            .iter()
                            .any(|special| kind.contains(special)) =>
                    {
                        return;
                    }
                    _ => is_sure = false,
                },
            }
        }
        let message = "this merges dictionaries by unpacking them";
        if is_sure {
            report.report(expr, message);
        } else {
            report.report_possible(
                expr,
                format!("{message}, if they are all plain dictionaries: the types do not say so"),
            );
        }
    }
}

/// `dict[str, int | None]`, but not `dict[str, int] | None`.
fn is_plain_dict(kind: &str) -> bool {
    let Some(inside) = kind.strip_prefix("dict[") else {
        return false;
    };
    let mut open = 1;
    for (at, letter) in inside.char_indices() {
        match letter {
            '[' => open += 1,
            ']' => open -= 1,
            _ => {}
        }
        if open == 0 {
            return at + 1 == inside.len();
        }
    }
    false
}
