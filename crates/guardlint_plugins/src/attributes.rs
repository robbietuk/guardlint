//! Attributes that a type checker can't follow.

use std::collections::BTreeSet;

use anyhow::Result;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{
    Arguments, CmpOp, Expr, ExprContext, Stmt, StmtClassDef, StmtFunctionDef,
};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, Target, TextRange, Use,
};

use crate::{describe, last_name, off_by_default};

pub(crate) struct Attributes;

impl Plugin for Attributes {
    fn name(&self) -> &'static str {
        "attributes"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(DynamicAccess::new()),
            Box::new(DictAccess::new()),
            Box::new(OutsideInit::new()),
        ])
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

/// Pylint's `attribute-defined-outside-init`, which Ruff does not have.
struct OutsideInit {
    info: RuleInfo,
}

/// Methods that run before anyone can use the object.
const SETUP: [&str; 10] = [
    "__init__",
    "__new__",
    "__post_init__",
    "__attrs_post_init__",
    "model_post_init",
    "__setstate__",
    "__set_name__",
    "setUp",
    "asyncSetUp",
    "setup_method",
];

impl OutsideInit {
    fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-defined-outside-init",
                "Bans creating an attribute outside __init__.",
                "Set the attribute in __init__, so that every object always has it. In a \
                 dataclass, use a field with a default, or `field(init=False)` and set it in \
                 __post_init__. If the value comes later, return it from the method, or make the \
                 object once the value is there. Declaring only its type in the class body does \
                 not set it. Use None only if having no value is a real state.",
                &[
                    "class A:\n    def load(self):\n        self.data = 1",
                    "class A:\n    def __init__(self):\n        self.a = 1\n    def load(self):\n        self.a = self.b = 2",
                    "class A:\n    def load(self):\n        self.a, (self.b, *self.c) = 1, (2, 3)",
                    "class A:\n    def load(self):\n        with open('x') as self.file: ...",
                    "class A:\n    def load(this):\n        if this:\n            this.data: int = 1",
                    "class Base: ...\nclass A(Base):\n    def load(self):\n        self.data = 1",
                ],
                &[
                    "class A:\n    def __init__(self):\n        self.data = 1\n    def load(self):\n        self.data = 2",
                    "class A:\n    data: int\n    def load(self):\n        self.data = 2",
                    "class A:\n    def __init__(self):\n        self.reset()\n    def reset(self):\n        self.data = 0",
                    "class A:\n    @property\n    def x(self): ...\n    @x.setter\n    def x(self, value): ...\n    def load(self):\n        self.x = 1",
                    "class Base:\n    def __init__(self):\n        self.data = 1\nclass A(Base):\n    def load(self):\n        self.data = 2",
                    "class A:\n    @staticmethod\n    def f(other):\n        other.data = 1",
                    "class A:\n    @classmethod\n    def f(cls):\n        cls.data = 1",
                    "class A:\n    def f(self, other):\n        other.data = 1\n        self.x.y = 1",
                ],
            )),
        }
    }
}

impl Rule for OutsideInit {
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
        let methods: Vec<Method> = methods(class);
        let mut known = class_level_names(class);
        // Names of methods, and whether each is the setter of a property.
        let mut ready: Vec<(&str, bool)> = SETUP.map(|name| (name, false)).to_vec();
        ready.extend(
            methods
                .iter()
                .filter(|method| method.runs_before_each_test)
                .map(|method| (method.name, false)),
        );
        let setters: BTreeSet<&str> = methods
            .iter()
            .filter(|method| method.is_setter)
            .map(|method| method.name)
            .collect();
        let mut index = 0;
        // Methods called while the object is being set up count as part of it, and so do the
        // setters of the properties that are set there.
        while let Some(next) = ready.get(index).copied() {
            for method in methods.iter().filter(|method| method.key() == next) {
                let sets = method.sets.iter().map(|(name, _)| *name);
                known.extend(sets.clone().chain(method.mentions.iter().copied()));
                let calls = method.calls.iter().map(|name| (*name, false));
                let set_properties = sets
                    .filter(|name| setters.contains(name))
                    .map(|name| (name, true));
                for called in calls.chain(set_properties) {
                    if !ready.contains(&called) {
                        ready.push(called);
                    }
                }
            }
            index += 1;
        }
        for method in methods.iter().filter(|m| !ready.contains(&m.key())) {
            for (name, range) in &method.sets {
                let inherited: Vec<Option<bool>> = class
                    .bases()
                    .iter()
                    .map(|base| file.has_attribute(base, name))
                    .collect();
                if inherited.contains(&Some(true)) || !known.insert(name) {
                    continue;
                }
                let message = format!(
                    "`{name}` is created in `{}`, not in `__init__`",
                    method.name
                );
                // A base from a package that is not installed may set it.
                if inherited.contains(&None) {
                    report.report_possible(*range, message);
                } else {
                    report.report(*range, message);
                }
            }
        }
    }
}

/// What one method does to its own object.
pub(crate) struct Method<'a> {
    pub name: &'a str,
    /// Whether it is the setter of a property.
    pub is_setter: bool,
    /// The attributes it sets, in order.
    pub sets: Vec<(&'a str, TextRange)>,
    /// Those it counts up, as in `self.x += 1`, or only gives a type, as in `self.x: int`. Neither
    /// creates one.
    pub mentions: Vec<&'a str>,
    /// The methods of the same object it calls.
    calls: Vec<&'a str>,
    /// Whether it is a pytest fixture with `autouse=True`.
    runs_before_each_test: bool,
}

impl<'a> Method<'a> {
    /// Tells a method apart from the others in its class. A property and its setter share a name.
    fn key(&self) -> (&'a str, bool) {
        (self.name, self.is_setter)
    }
}

/// The statements of a class, also those inside an `if` or a `try`.
pub(crate) fn statements(body: &[Stmt]) -> Vec<&Stmt> {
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

pub(crate) fn methods(class: &StmtClassDef) -> Vec<Method<'_>> {
    statements(&class.body)
        .into_iter()
        .filter_map(Stmt::as_function_def_stmt)
        .filter_map(method)
        .collect()
}

fn method(function: &StmtFunctionDef) -> Option<Method<'_>> {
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
        return None;
    }
    let this = if function.name.as_str() == "__new__" {
        made_object(&function.body)?
    } else {
        function.parameters.iter().next()?.name().as_str()
    };
    let mut reader = SelfReader {
        this,
        sets: Vec::new(),
        mentions: Vec::new(),
        calls: Vec::new(),
    };
    reader.visit_body(&function.body);
    Some(Method {
        name: function.name.as_str(),
        is_setter: function.decorator_list.iter().any(|decorator| {
            matches!(&decorator.expression, Expr::Attribute(attribute)
                if attribute.attr.as_str() == "setter")
        }),
        sets: reader.sets,
        mentions: reader.mentions,
        calls: reader.calls,
        runs_before_each_test: function
            .decorator_list
            .iter()
            .any(|decorator| is_automatic_fixture(&decorator.expression)),
    })
}

/// Whether this is `pytest.fixture(autouse=True)`.
fn is_automatic_fixture(decorator: &Expr) -> bool {
    decorator.as_call_expr().is_some_and(|call| {
        last_name(&call.func) == Some("fixture")
            && call
                .arguments
                .find_keyword("autouse")
                .and_then(|keyword| keyword.value.as_boolean_literal_expr())
                .is_some_and(|given| given.value)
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

struct SelfReader<'a> {
    this: &'a str,
    sets: Vec<(&'a str, TextRange)>,
    mentions: Vec<&'a str>,
    calls: Vec<&'a str>,
}

impl<'a> SelfReader<'a> {
    fn own(&self, expr: &'a Expr) -> Option<(&'a str, ExprContext)> {
        let attribute = expr.as_attribute_expr()?;
        let name = attribute.value.as_name_expr()?;
        (name.id.as_str() == self.this).then_some((attribute.attr.as_str(), attribute.ctx))
    }
}

impl<'a> Visitor<'a> for SelfReader<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            // In a class inside the method, `self` is another object.
            Stmt::ClassDef(_) => return,
            // And so it is in a function that has a `self` of its own.
            Stmt::FunctionDef(function) if function.parameters.includes(self.this) => {
                for decorator in &function.decorator_list {
                    self.visit_decorator(decorator);
                }
                self.visit_parameters(&function.parameters);
                return;
            }
            Stmt::AugAssign(assign) => {
                if let Some((name, _)) = self.own(&assign.target) {
                    self.mentions.push(name);
                    self.visit_expr(&assign.value);
                    return;
                }
            }
            Stmt::AnnAssign(assign) if assign.value.is_none() => {
                if let Some((name, _)) = self.own(&assign.target) {
                    self.mentions.push(name);
                    return;
                }
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Some((name, ExprContext::Store)) = self.own(expr) {
            self.sets.push((name, expr.range()));
        }
        if let Expr::Call(call) = expr
            && let Some((name, _)) = self.own(&call.func)
        {
            self.calls.push(name);
        }
        walk_expr(self, expr);
    }
}

fn class_level_names(class: &StmtClassDef) -> BTreeSet<&str> {
    struct Names<'a>(BTreeSet<&'a str>);
    impl<'a> Visitor<'a> for Names<'a> {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            match stmt {
                Stmt::FunctionDef(function) => {
                    self.0.insert(function.name.as_str());
                }
                Stmt::ClassDef(class) => {
                    self.0.insert(class.name.as_str());
                }
                _ => walk_stmt(self, stmt),
            }
        }

        fn visit_expr(&mut self, expr: &'a Expr) {
            if let Expr::Name(name) = expr
                && name.ctx.is_store()
            {
                self.0.insert(name.id.as_str());
            }
            walk_expr(self, expr);
        }
    }
    let mut names = Names(BTreeSet::new());
    names.visit_body(&class.body);
    names.0
}
