//! Attributes that a type checker can't follow.

use anyhow::Result;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{Arguments, CmpOp, Expr, Stmt};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Target, TextRange, Use,
};

use crate::{describe, off_by_default};

pub(crate) struct Attributes;

impl Plugin for Attributes {
    fn name(&self) -> &'static str {
        "attributes"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(DynamicAccess::new()),
            Box::new(DictAccess::new()),
        ])
    }

    fn removed(&self) -> &'static [(&'static str, &'static str)] {
        &[(
            "no-defined-outside-init",
            "Pyrefly finds these with `implicitly-defined-attribute = true` in its `errors` table, and also \
             reports `setUp` and helpers that `__init__` calls.",
        )]
    }
}

struct DynamicAccess {
    info: RuleInfo,
    targets: Vec<Target>,
}

impl DynamicAccess {
    fn new() -> Self {
        Self {
            info: describe(
                "no-dynamic-access",
                "Bans getattr, setattr, hasattr, delattr, and the same through vars(), __dict__ or dunder methods.",
                "Reaching an attribute by its name is bad practice, because no type checker can \
                 follow it. Stay within the type system: give the object its real type and use \
                 the attribute directly. Import a module with a normal `import`, and if it has no \
                 types, write a stub file. If the type is not certain, add the attribute to the \
                 class, use a Protocol, or check with isinstance, which needs \
                 `@runtime_checkable` on a Protocol. If the name is a variable, keep the values \
                 in a dictionary of your own, whose types are known, and look the name up there. \
                 A frozen object refuses `x.name = 1`: make a changed copy with \
                 `dataclasses.replace`, or pass the value to the constructor. \
                 Don't work around this: dunder methods, `vars()`, a helper or lambda around the \
                 lookup, `Any`, `cast` and `# type: ignore` hide the attribute just as well.",
                &[
                    "getattr(user, 'name')",
                    "getattr(user, 'name', None)",
                    "setattr(user, 'name', 'x')",
                    "if hasattr(user, 'name'): ...",
                    "delattr(user, 'name')",
                    "import builtins\nbuiltins.getattr(user, 'name')",
                    "from builtins import getattr as g\ng(user, 'name')",
                    "read = getattr",
                    "names = map(getattr, users, names)",
                    "from operator import attrgetter\nsorted(users, key=attrgetter('name'))",
                    "import operator as op\nop.methodcaller('save')(user)",
                    "import inspect\ninspect.getattr_static(user, 'name')",
                    "vars(user)['name']",
                    "vars(user).get(name, '')",
                    "user.__dict__['name'] = 'x'",
                    "del user.__dict__[name]",
                    "user.__dict__.pop('name')",
                    "user.__getattribute__('name')",
                    "object.__getattribute__(user, 'name')",
                    "user.__setattr__('name', 1)",
                    "object.__setattr__(user, 'name', 1)",
                    "user.__delattr__('name')",
                    "'name' in vars(user)",
                    "if name not in user.__dict__: ...",
                ],
                &[
                    "user.name",
                    "class Box:\n    def getattr(self, name): ...\nBox().getattr('x')",
                    "def getattr(a, b): ...\ngetattr(1, 2)",
                    "x = 'getattr(user, name)'  # getattr(user, name)",
                    "class A:\n    def __getattr__(self, name): ...",
                    "dict(user.__dict__)",
                    "vars(user).items()",
                    "vars()['name']",
                    "'name' in vars()",
                    "user in users",
                    "def vars(x): ...\nvars(user)['name']",
                    "class A:\n    def __getattribute__(self, name):\n        return super().__getattribute__(name)",
                    "class A:\n    def __getattribute__(self, name):\n        return object.__getattribute__(self, 'user')",
                    "class Frozen:\n    def __init__(self):\n        object.__setattr__(self, 'name', 1)",
                    "class Frozen:\n    def __init__(self):\n        super().__setattr__('name', 1)",
                ],
            ),
            targets: [
                "builtins.getattr",
                "builtins.setattr",
                "builtins.hasattr",
                "builtins.delattr",
                "operator.attrgetter",
                "operator.methodcaller",
                "inspect.getattr_static",
            ]
            .map(Target::new)
            .to_vec(),
        }
    }
}

impl Rule for DynamicAccess {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        let name = found.target.name.trim_start_matches("builtins.");
        let problem = if found
            .call
            .is_some_and(|call| looks_up_a_variable(name, &call.arguments))
        {
            VARIABLE
        } else {
            HIDDEN
        };
        report.report(found.range, format!("`{name}` {problem}"));
    }

    fn wants_exprs(&self) -> bool {
        true
    }

    fn on_expr(&self, file: &FileContext, expr: &Expr, report: &mut Reporter) {
        if let Some(lookup) = lookup(file, expr) {
            let problem = if lookup.key.is_string_literal_expr() {
                HIDDEN
            } else {
                VARIABLE
            };
            report.report(lookup.range, format!("`{}` {problem}", lookup.through));
        }
    }
}

const HIDDEN: &str = "hides which attribute is used from the type checker";
const VARIABLE: &str = "uses an attribute whose name is not a plain string";

/// One attribute that is looked up by its name, without a function that is made for that.
struct Lookup<'a> {
    /// `vars`, `__dict__`, or a method such as `__getattribute__`.
    through: &'static str,
    /// Where that is.
    range: TextRange,
    key: &'a Expr,
}

/// Reads `vars(x)["name"]`, `"name" in vars(x)`, `x.__dict__.get("name")` and
/// `x.__getattribute__("name")`.
fn lookup<'a>(file: &FileContext, expr: &'a Expr) -> Option<Lookup<'a>> {
    let in_namespace = |values: &Expr, key: &'a Expr| {
        namespace(file, values).map(|(through, range)| Lookup {
            through,
            range,
            key,
        })
    };
    match expr {
        Expr::Subscript(subscript) => in_namespace(&subscript.value, &subscript.slice),
        Expr::Compare(compare) => {
            let mut tests = compare.ops.iter().zip(compare.operands.windows(2));
            tests.find_map(|(op, sides)| match (op, sides) {
                (CmpOp::In | CmpOp::NotIn, [key, values]) => in_namespace(values, key),
                _ => None,
            })
        }
        Expr::Call(call) => {
            let method = call.func.as_attribute_expr()?;
            if matches!(method.attr.as_str(), "get" | "pop" | "setdefault") {
                return in_namespace(&method.value, call.arguments.args.first()?);
            }
            let (through, key) = dunder_call(&method.attr, &method.value, &call.arguments)?;
            Some(Lookup {
                through,
                range: call.func.range(),
                key,
            })
        }
        _ => None,
    }
}

/// The attributes of an object as a dictionary, `vars(x)` or `x.__dict__`: its name, and where that is.
fn namespace(file: &FileContext, expr: &Expr) -> Option<(&'static str, TextRange)> {
    match expr {
        Expr::Attribute(attribute) if attribute.attr.as_str() == "__dict__" => {
            Some(("__dict__", attribute.range()))
        }
        // Without an argument, it has the variables of the function. Asking what a name stands for
        // takes a while, so look for the word first.
        Expr::Call(call)
            if !call.arguments.is_empty()
                && file.mentions("vars")
                && file
                    .full_names(&call.func)
                    .iter()
                    .any(|name| name == "builtins.vars") =>
        {
            Some(("vars", call.func.range()))
        }
        _ => None,
    }
}

/// Reads `x.__setattr__("name", 1)` and `object.__setattr__(x, "name", 1)`: the method and the key.
///
/// A name that is not a plain string is left alone, because a class that has its own such method
/// passes on the name it was given.
fn dunder_call<'a>(
    method: &str,
    on: &Expr,
    arguments: &'a Arguments,
) -> Option<(&'static str, &'a Expr)> {
    let (method, after_object) = match method {
        "__getattribute__" => ("__getattribute__", 1),
        "__setattr__" => ("__setattr__", 2),
        "__delattr__" => ("__delattr__", 1),
        _ => return None,
    };
    // A frozen class has no other way to set its own attributes than `object.__setattr__(self, ...)`
    // or `super().__setattr__(...)`. A class with its own `__getattribute__` reads them like the first.
    let key = if arguments.len() == after_object {
        let is_super = on.as_call_expr().is_some_and(|call| {
            call.func
                .as_name_expr()
                .is_some_and(|name| name.id.as_str() == "super")
        });
        if is_super && method != "__getattribute__" {
            return None;
        }
        arguments.args.first()?
    } else if arguments.len() == after_object + 1 {
        let own = arguments.args.first()?.as_name_expr();
        if own.is_some_and(|name| matches!(name.id.as_str(), "self" | "cls")) {
            return None;
        }
        arguments.args.get(1)?
    } else {
        return None;
    };
    key.is_string_literal_expr().then_some((method, key))
}

/// Whether [`DynamicAccess`] reports this place too, so that nobody gets two findings for it.
fn is_reported(file: &FileContext, range: TextRange) -> bool {
    struct Around<'f, 'c> {
        file: &'f FileContext<'c>,
        range: TextRange,
        found: bool,
    }
    impl<'a> Visitor<'a> for Around<'_, '_> {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            if stmt.range().contains_range(self.range) {
                walk_stmt(self, stmt);
            }
        }

        fn visit_expr(&mut self, expr: &'a Expr) {
            if expr.range().contains_range(self.range) {
                self.found |=
                    lookup(self.file, expr).is_some_and(|found| found.range == self.range);
                walk_expr(self, expr);
            }
        }
    }
    let mut around = Around {
        file,
        range,
        found: false,
    };
    if file.is_checked_by("attributes/no-dynamic-access") {
        around.visit_body(&file.module().body);
    }
    around.found
}

/// Whether a call to one of the targets of [`DynamicAccess`] names an attribute with anything but
/// a plain string. Then there is no attribute that could be written instead.
fn looks_up_a_variable(function: &str, arguments: &Arguments) -> bool {
    let names = match function {
        "operator.attrgetter" => 0..arguments.args.len(),
        "operator.methodcaller" => 0..1,
        _ => 1..2,
    };
    let mut positional = arguments.args.iter().take(names.end).enumerate();
    // The only one of them that takes the name as a keyword.
    let mut keywords = arguments.keywords.iter().filter(|keyword| {
        function == "inspect.getattr_static"
            && keyword.arg.as_ref().is_none_or(|name| name == "attr")
    });
    positional.any(|(index, argument)| {
        argument.is_starred_expr() || index >= names.start && !argument.is_string_literal_expr()
    }) || keywords.any(|keyword| !keyword.value.is_string_literal_expr())
}

/// The other ways around [`DynamicAccess`], which mostly copy or list all attributes.
struct DictAccess {
    info: RuleInfo,
    targets: Vec<Target>,
}

const DICT_NAMES: [&str; 5] = [
    "__dict__",
    "__getattr__",
    "__getattribute__",
    "__setattr__",
    "__delattr__",
];

impl DictAccess {
    fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-dict-access",
                "Bans vars(), __dict__ and calling __setattr__ and its relatives.",
                "Use the attributes themselves, not getattr or setattr, which hide them just as \
                 well. To list a dataclass's fields, use dataclasses.fields or \
                 dataclasses.asdict. A frozen class refuses `self.x = 1` everywhere: to work out \
                 a value there, use a property, or a classmethod that passes it to the \
                 constructor.",
                &[
                    "vars(user)['name']",
                    "user.__dict__['name']",
                    "user.__dict__.update(values)",
                    "object.__setattr__(user, 'name', 'x')",
                    "user.__getattribute__('name')",
                    "user.__getattr__('name')",
                ],
                &[
                    "user.name",
                    "class A:\n    def __setattr__(self, name, value): ...",
                    "import dataclasses\ndataclasses.asdict(user)",
                    "def vars(x): ...\nvars(1)",
                    "def f(name): return '%(name)s' % vars()",
                ],
            )),
            targets: vec![Target::new("builtins.vars")],
        }
    }
}

impl Rule for DictAccess {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, file: &FileContext, found: &Use, report: &mut Reporter) {
        // Without an argument, it has the variables of the function.
        let is_about_variables = found.call.is_some_and(|call| call.arguments.is_empty());
        if !is_about_variables && !is_reported(file, found.range) {
            report.report(found.range, "`vars` reaches attributes by name");
        }
    }

    fn wants_exprs(&self) -> bool {
        true
    }

    fn on_expr(&self, file: &FileContext, expr: &Expr, report: &mut Reporter) {
        if let Expr::Attribute(attribute) = expr
            && DICT_NAMES.contains(&attribute.attr.as_str())
            && !is_reported(file, expr.range())
        {
            let name = &attribute.attr;
            report.report(expr, format!("`{name}` reaches attributes by name"));
        }
    }
}
