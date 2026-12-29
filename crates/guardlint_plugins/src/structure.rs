//! How files, classes and functions are put together.

mod copies;
mod cycles;
mod empty;
mod hidden;
mod unused;

use std::collections::BTreeSet;

use anyhow::Result;
use guardlint_core::ast::helpers::{map_callable, map_subscript};
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{Expr, ExprName, Identifier, Stmt, StmtClassDef, StmtFunctionDef};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize,
    TokenKind,
};
use serde::Deserialize;

use crate::comments::standalone_strings;
use crate::{describe, last_name, off_by_default};

pub(crate) struct Structure;

impl Plugin for Structure {
    fn name(&self) -> &'static str {
        "structure"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        // Pylint's limits, so that moving over changes nothing.
        let lines = config.option("max-file-lines", "max")?.unwrap_or(1000);
        let count = config.option("max-file-lines", "count")?;
        let attributes = config
            .option("max-instance-attributes", "max")?
            .unwrap_or(7);
        Ok(vec![
            Box::new(MaxFileLines::new(lines, count.unwrap_or_default())),
            Box::new(empty::EmptyFunction::new()),
            Box::new(hidden::HiddenGlobal::new()),
            Box::new(MaxInstanceAttributes::new(attributes)),
            Box::new(DiscardedArgument::new()),
            Box::new(copies::CopiedFunction::new()),
            Box::new(copies::CopiedFields::new()),
            Box::new(cycles::ImportCycles::new()),
            Box::new(unused::UnusedPrivateFunction::new()),
        ])
    }
}

/// Which lines [`MaxFileLines`] counts.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Count {
    /// Every line, as Pylint does.
    #[default]
    All,
    /// Not blank lines, comments and docstrings.
    Code,
}

struct MaxFileLines {
    info: RuleInfo,
    max: usize,
    count: Count,
}

impl MaxFileLines {
    fn new(max: usize, count: Count) -> Self {
        let lines = count.unit();
        let info = describe(
            "max-file-lines",
            &format!("Bans files longer than {max} {lines}."),
            "Split the file by responsibility into modules with names that say what they hold, \
             not into numbered parts. Squeezing the code into fewer lines does not help the \
             reader.",
            &[&"x = 1\n".repeat(max + 1)],
            &["x = 1", &"x = 1\n".repeat(max)],
        );
        Self { info, max, count }
    }
}

impl Count {
    fn unit(self) -> &'static str {
        match self {
            Self::All => "lines",
            Self::Code => "lines of code",
        }
    }

    fn lines(self, file: &FileContext) -> usize {
        match self {
            Self::All => file.line_count(),
            Self::Code => lines_of_code(file),
        }
    }
}

/// Lines that hold more than a comment or a string that stands alone.
fn lines_of_code(file: &FileContext) -> usize {
    let strings = standalone_strings(file);
    let mut strings = strings.iter().peekable();
    let (mut count, mut last) = (0, 0);
    for token in file.tokens() {
        while strings
            .next_if(|string| string.end() <= token.start())
            .is_some()
        {}
        let is_code = !matches!(
            token.kind(),
            TokenKind::Comment
                | TokenKind::Newline
                | TokenKind::NonLogicalNewline
                | TokenKind::Indent
                | TokenKind::Dedent
                | TokenKind::EndOfFile
        ) && !strings
            .peek()
            .is_some_and(|string| string.contains_range(token.range()));
        if is_code {
            let span = file.span(token.range());
            count += (span.line.max(last + 1)..=span.end_line).count();
            last = last.max(span.end_line);
        }
    }
    count
}

impl Rule for MaxFileLines {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let count = self.count.lines(file);
        if count > self.max {
            report.report(
                TextRange::empty(TextSize::default()),
                format!(
                    "this file has {count} {}, and the limit is {}",
                    self.count.unit(),
                    self.max
                ),
            );
        }
    }
}

struct DiscardedArgument {
    info: RuleInfo,
}

impl DiscardedArgument {
    fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-discarded-argument",
                "Bans del x or _ = x for an argument that the function never uses.",
                "Remove the parameter, and what callers pass for it. If the argument should have \
                 an effect, use it. If something else fixes the signature, say so instead of this \
                 line: mark a method with `@override`, which Ruff accepts, and for a callback \
                 switch off the linter's check with the reason. A test that only needs a fixture \
                 to run can name it in `@pytest.mark.usefixtures`. Another line that only \
                 mentions the name is no fix.",
                &[
                    "def f(a, b):\n    del b\n    return a",
                    "def f(a, b):\n    _ = b\n    return a",
                    "def f(a, b, *, c):\n    del b, c\n    return a",
                    "def f(a, b, c):\n    \"\"\"Text.\"\"\"\n    _ = (b, c)\n    return a",
                    "class A:\n    async def f(self, *args, **kwargs):\n        del args, kwargs\n        return 1",
                    "def f(a, b):\n    _ = a, b",
                    "def f(a):\n    _: int = a",
                    "def f(a, b):\n    _unused_b = b\n    return a",
                ],
                &[
                    "def f(a, b):\n    x = g(b)\n    del b\n    return x",
                    "def f(a):\n    x = a\n    del x",
                    "def f(a):\n    _ = g(a)",
                    "def f(a, b):\n    _unused_b = b\n    return a + _unused_b",
                    "def f(a):\n    _unused: int = a\n    return _unused + 1",
                    "def f(a):\n    global _unused_a\n    _unused_a = a",
                    "def f(a):\n    global _cache\n    _cache = a",
                    "def f(a):\n    del a.b",
                    "def f(a):\n    del a[0]",
                    "def f(a):\n    b = a\n    _ = a",
                    "def f(a):\n    return a",
                ],
            )),
        }
    }
}

impl Rule for DiscardedArgument {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, _: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::FunctionDef(function) = stmt else {
            return;
        };
        let mut names = None;
        for stmt in &function.body {
            for name in discarded(stmt) {
                if !function.parameters.includes(&name.id)
                    || matches!(name.id.as_str(), "self" | "cls")
                {
                    continue;
                }
                let names = names.get_or_insert_with(|| {
                    let mut names = Names(Vec::new());
                    names.visit_body(&function.body);
                    names.0
                });
                let count = |name: &str| names.iter().filter(|other| **other == name).count();
                // `_unused = x` keeps `x` when something reads `_unused` later.
                let target = match stmt {
                    Stmt::Assign(assign) => assign.targets.first(),
                    Stmt::AnnAssign(assign) => Some(&*assign.target),
                    _ => None,
                };
                let is_kept = target
                    .and_then(Expr::as_name_expr)
                    .is_some_and(|target| target.id != "_" && count(&target.id) > 1);
                if count(&name.id) == 1 && !is_kept {
                    report.report(
                        name,
                        format!("`{}` is thrown away, so passing it has no effect", name.id),
                    );
                }
            }
        }
    }
}

/// The names in `del a, b`, `_ = a, b`, `_: int = a` and `_unused = a`.
fn discarded(stmt: &Stmt) -> Vec<&ExprName> {
    fn names<'a>(values: impl IntoIterator<Item = &'a Expr>) -> Vec<&'a ExprName> {
        let values = values.into_iter().flat_map(|value| match value {
            Expr::Tuple(tuple) => tuple.elts.iter().collect(),
            _ => vec![value],
        });
        values.filter_map(Expr::as_name_expr).collect()
    }
    let is_ignored = |target: &Expr| {
        target
            .as_name_expr()
            .is_some_and(|name| name.id == "_" || name.id.starts_with("_unused"))
    };
    match stmt {
        Stmt::Delete(delete) => names(&delete.targets),
        Stmt::Assign(assign) if matches!(&*assign.targets, [target] if is_ignored(target)) => {
            names([&*assign.value])
        }
        Stmt::AnnAssign(assign) if is_ignored(&assign.target) => names(assign.value.as_deref()),
        _ => Vec::new(),
    }
}

/// Every mention of a name.
struct Names<'a>(Vec<&'a str>);

impl<'a> Visitor<'a> for Names<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Global(outer) => self.0.extend(outer.names.iter().map(Identifier::as_str)),
            Stmt::Nonlocal(outer) => self.0.extend(outer.names.iter().map(Identifier::as_str)),
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.0
            .extend(expr.as_name_expr().map(|name| name.id.as_str()));
        walk_expr(self, expr);
    }
}

struct MaxInstanceAttributes {
    info: RuleInfo,
    max: usize,
}

impl MaxInstanceAttributes {
    fn new(max: usize) -> Self {
        let class = |count: usize| {
            let sets: String = (0..count)
                .map(|n| format!("        self.a{n} = 1\n"))
                .collect();
            format!("class A:\n    def __init__(self):\n{sets}        self.a0 = 2\n")
        };
        let fields = |count: usize| {
            let fields: String = (0..count).map(|n| format!("    a{n}: int\n")).collect();
            format!(
                "from dataclasses import dataclass\nfrom typing import ClassVar\n@dataclass\nclass A:\n{fields}    shared: ClassVar[int] = 1\n"
            )
        };
        let other = |from: &str, to: &str| fields(max + 1).replace(from, to);
        let alias = other("dataclass\nfrom", "dataclass as dc\nfrom").replace("@dataclass", "@dc");
        let attrs = other("from dataclasses import dataclass", "import attrs")
            .replace("@dataclass", "@attrs.define");
        let auto = other("from dataclasses import dataclass", "import attr")
            .replace("@dataclass", "@attr.s(auto_attribs=True)");
        let marked = other("from dataclasses import dataclass", "import attr")
            .replace("@dataclass", "@attr.s")
            .replace(": int\n", " = attr.ib()\n");
        let in_branch =
            class(max + 1)
                .replace('\n', "\n    ")
                .replacen("\n    ", "\n    if True:\n    ", 1);
        // Neither of these is kept as an attribute.
        let not_kept = fields(max)
            .replace("import dataclass\n", "import KW_ONLY, InitVar, dataclass\n")
            .replace(
                "class A:\n",
                "class A:\n    given: InitVar[int]\n    _: KW_ONLY\n",
            );
        let not_marked = auto.replace("(auto_attribs=True)", "");
        // The keys of a dictionary, which are not attributes.
        let keys = fields(max + 1)
            .replace("@dataclass\n", "")
            .replace("class A:", "class A(TypedDict):")
            .replace("import ClassVar", "import ClassVar, TypedDict");
        let tuple = keys.replace("TypedDict", "NamedTuple");
        let info = off_by_default(describe(
            "max-instance-attributes",
            &format!("Bans classes with more than {max} attributes."),
            "Group attributes that change together into their own class, and hold one of those. \
             Don't move them into a dictionary or a tuple, where a type checker can't tell them \
             apart.",
            &[
                &class(max + 1),
                &fields(max + 1),
                &alias,
                &attrs,
                &auto,
                &marked,
                &tuple,
                &in_branch,
            ],
            &[&class(max), &fields(max), &keys, &not_kept, &not_marked],
        ));
        Self { info, max }
    }
}

impl Rule for MaxInstanceAttributes {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::ClassDef(class) = stmt else {
            return;
        };
        let body = statements(&class.body);
        let mut names: BTreeSet<&str> = body
            .iter()
            .filter_map(|stmt| stmt.as_function_def_stmt())
            .flat_map(set_by)
            .collect();
        // Setting a property runs its setter, which sets what the object really holds.
        for method in body.iter().filter_map(|stmt| stmt.as_function_def_stmt()) {
            if is_setter(method) {
                names.remove(method.name.as_str());
            }
        }
        if let Some(fields) = fields_of(file, class) {
            names.extend(body.iter().filter_map(|stmt| declared(file, fields, stmt)));
        }
        if names.len() > self.max {
            report.report(
                &class.name,
                format!(
                    "`{}` has {} attributes, and the limit is {}",
                    class.name,
                    names.len(),
                    self.max
                ),
            );
        }
    }
}

/// The statements of a class, also those inside an `if` or a `try`.
fn statements(body: &[Stmt]) -> Vec<&Stmt> {
    struct Statements<'a>(Vec<&'a Stmt>);
    impl<'a> Visitor<'a> for Statements<'a> {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            self.0.push(stmt);
            if !stmt.is_function_def_stmt() && !stmt.is_class_def_stmt() {
                walk_stmt(self, stmt);
            }
        }

        // There are no statements in an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut found = Statements(Vec::new());
    found.visit_body(body);
    found.0
}

/// The attributes that a method sets on its own object.
fn set_by(function: &StmtFunctionDef) -> Vec<&str> {
    let has_no_self = function.decorator_list.iter().any(|decorator| {
        matches!(&decorator.expression, Expr::Name(name)
            if matches!(name.id.as_str(), "staticmethod" | "classmethod"))
    });
    // Python makes these class methods without a decorator.
    let on_class = matches!(
        function.name.as_str(),
        "__init_subclass__" | "__class_getitem__"
    );
    if has_no_self || on_class {
        return Vec::new();
    }
    let this = if function.name.as_str() == "__new__" {
        made_object(&function.body)
    } else {
        let first = function.parameters.iter().next();
        first.map(|parameter| parameter.name().as_str())
    };
    let Some(this) = this else {
        return Vec::new();
    };
    let mut found = SetOn {
        this,
        names: Vec::new(),
    };
    found.visit_body(&function.body);
    found.names
}

/// Whether a method is the setter of a property.
fn is_setter(function: &StmtFunctionDef) -> bool {
    function.decorator_list.iter().any(|decorator| {
        matches!(&decorator.expression, Expr::Attribute(attribute)
            if attribute.attr.as_str() == "setter")
    })
}

/// The variable that `__new__` keeps the new object in, as in `made = super().__new__(cls)`.
fn made_object(body: &[Stmt]) -> Option<&str> {
    body.iter().find_map(|stmt| {
        let assign = stmt.as_assign_stmt()?;
        let made_by = assign.value.as_call_expr()?.func.as_attribute_expr()?;
        let name = assign.targets.first()?.as_name_expr()?;
        (made_by.attr.as_str() == "__new__").then_some(name.id.as_str())
    })
}

/// The attributes that are set on the variable `this`.
struct SetOn<'a> {
    this: &'a str,
    names: Vec<&'a str>,
}

impl<'a> Visitor<'a> for SetOn<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            // In a class inside the method, `self` is another object.
            Stmt::ClassDef(_) => {}
            // And so it is in a function that has a `self` of its own.
            Stmt::FunctionDef(function) if function.parameters.includes(self.this) => {
                for decorator in &function.decorator_list {
                    self.visit_decorator(decorator);
                }
                self.visit_parameters(&function.parameters);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Attribute(attribute) = expr
            && attribute.ctx.is_store()
            && let Expr::Name(name) = &*attribute.value
            && name.id.as_str() == self.this
        {
            self.names.push(attribute.attr.as_str());
        }
        walk_expr(self, expr);
    }
}

/// What makes a class turn the names in its body into attributes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fields {
    /// Those with an annotation, as `@dataclass`, `@attrs.define` and `NamedTuple` do.
    Annotated,
    /// Only those set to `attr.ib()`, as `@attr.s` does.
    Marked,
}

fn fields_of(file: &FileContext, class: &StmtClassDef) -> Option<Fields> {
    let is_named_tuple = class.bases().iter().any(|base| {
        file.full_names(base).iter().any(|name| {
            matches!(
                name.as_str(),
                "typing.NamedTuple" | "typing_extensions.NamedTuple"
            )
        })
    });
    if is_named_tuple {
        return Some(Fields::Annotated);
    }
    class.decorator_list.iter().find_map(|decorator| {
        let maker = map_callable(&decorator.expression);
        // Other libraries have a `dataclass` too, and a project may wrap it in one of its own.
        if last_name(maker) == Some("dataclass") {
            return Some(Fields::Annotated);
        }
        file.full_names(maker).iter().find_map(|name| {
            let (package, _) = name.split_once('.')?;
            let (_, function) = name.rsplit_once('.')?;
            match (package, function) {
                (_, "dataclass") | ("attr" | "attrs", "define" | "mutable" | "frozen") => {
                    Some(Fields::Annotated)
                }
                ("attr" | "attrs", "s" | "attrs" | "attributes") => {
                    Some(if sets_auto_attribs(&decorator.expression) {
                        Fields::Annotated
                    } else {
                        Fields::Marked
                    })
                }
                _ => None,
            }
        })
    })
}

/// Whether this is a call such as `attr.s(auto_attribs=True)`.
fn sets_auto_attribs(decorator: &Expr) -> bool {
    decorator.as_call_expr().is_some_and(|call| {
        call.arguments
            .find_keyword("auto_attribs")
            .and_then(|keyword| keyword.value.as_boolean_literal_expr())
            .is_some_and(|given| given.value)
    })
}

/// The attribute that a statement in the body of such a class declares.
fn declared<'a>(file: &FileContext, fields: Fields, stmt: &'a Stmt) -> Option<&'a str> {
    let (target, annotation, value) = match stmt {
        Stmt::AnnAssign(stmt) => (
            &*stmt.target,
            Some(&*stmt.annotation),
            stmt.value.as_deref(),
        ),
        Stmt::Assign(stmt) => (stmt.targets.first()?, None, Some(&*stmt.value)),
        _ => return None,
    };
    let name = target.as_name_expr()?.id.as_str();
    let is_field = if fields == Fields::Annotated
        && let Some(annotation) = annotation
    {
        !is_not_a_field(file, map_subscript(annotation))
    } else {
        value
            .and_then(Expr::as_call_expr)
            .is_some_and(|call| makes_field(file, &call.func))
    };
    is_field.then_some(name)
}

/// Annotations that mean something else: a name that belongs to the class, an argument of
/// `__init__` that is not kept, and a mark between fields.
const NOT_FIELDS: [&str; 3] = ["ClassVar", "InitVar", "KW_ONLY"];

fn is_not_a_field(file: &FileContext, annotation: &Expr) -> bool {
    last_name(annotation).is_some_and(|name| NOT_FIELDS.contains(&name))
        || file.full_names(annotation).iter().any(|name| {
            let last = name.rsplit('.').next();
            last.is_some_and(|last| NOT_FIELDS.contains(&last))
        })
}

/// Whether a function is `attrs.field` or one of its older names.
fn makes_field(file: &FileContext, function: &Expr) -> bool {
    file.full_names(function).iter().any(|name| {
        let mut parts = name.split('.');
        matches!(parts.next(), Some("attr" | "attrs"))
            && matches!(parts.next_back(), Some("field" | "ib" | "attrib" | "attr"))
    })
}
