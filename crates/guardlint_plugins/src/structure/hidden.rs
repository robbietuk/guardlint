//! Functions that set a local variable where the module's one was meant.

use std::collections::{HashMap, HashSet};

use guardlint_core::ast::visitor::{
    Visitor, walk_except_handler, walk_expr, walk_parameter, walk_pattern, walk_stmt,
};
use guardlint_core::ast::{
    Alias, AnyParameterRef, ExceptHandler, Expr, ExprName, Identifier, Parameter, Pattern, Stmt,
    StmtClassDef, StmtFunctionDef,
};
use guardlint_core::{FileContext, Reporter, Rule, RuleInfo};

use crate::describe;

pub(super) struct HiddenGlobal {
    info: RuleInfo,
}

impl HiddenGlobal {
    pub(super) fn new() -> Self {
        Self {
            info: describe(
                "no-hidden-global",
                "Bans setting a local variable when the module's one of that name stays None and is read elsewhere.",
                "Let the function return the value, and pass it to the code that needs it, or keep it \
                 in an object that both have. If it has to be the module's variable, name it in a \
                 `global` statement, spelt the same. Renaming the local variable, or a check for \
                 `None` where it is read, is no fix: the value still doesn't get there.",
                &[
                    "_a = None\ndef f(x):\n    _a = x\ndef g():\n    return _a",
                    "_a: int | None = None\ndef f(x):\n    _a = x\n    print(_a)\ndef g():\n    return _a",
                    "a = b = None\nclass A:\n    def f(self):\n        a, c = 1, 2\n        return c\n    def g(self):\n        return a",
                    "_a = None\ndef f():\n    global a\n    _a = 1\ndef g():\n    def h():\n        return _a\n    return h",
                ],
                &[
                    "_a = None\ndef f(x):\n    global _a\n    _a = x\ndef g():\n    return _a",
                    "_a = None\ndef f(x):\n    _a = x\n    print(_a)\ndef g():\n    global _a\n    _a = 1\ndef h():\n    return _a",
                    // The module gives it a value, so reading that makes sense.
                    "a = 3\ndef f(x):\n    a = x\n    print(a)\ndef g():\n    return a",
                    "a = None\nif b:\n    a = 1\ndef f(x):\n    a = x\n    print(a)\ndef g():\n    return a",
                    "try:\n    import a\nexcept ImportError:\n    a = None\ndef f(x):\n    a = x\n    print(a)\ndef g():\n    return a",
                    // Nothing reads the module's variable.
                    "a = None\ndef f(x):\n    a = x\n    print(a)",
                    "a = None\ndef f(x):\n    a = x\n    def g():\n        return a\n    return g",
                    "a = None\ndef f(a):\n    a = a + 1\n    return a\ndef g(a):\n    return a",
                    "a = None\ndef f(x):\n    a = x\n    print(a)\ndef g(x):\n    return [a for a in x]",
                    "from b import *\na = None\ndef f(x):\n    a = x\n    print(a)\ndef g():\n    return a",
                    "a = None\ndef f(x):\n    a = x\n    print(a)\ndef g(x=a):\n    return x",
                    // It is meant to be the function's own.
                    "a = None\ndef f(x):\n    a = None\n    for b in x:\n        a = b\n    print(a)\ndef g():\n    return a",
                    "a = None\ndef f(x):\n    a: int = x\n    print(a)\ndef g():\n    return a",
                    "a = None\ndef f(x):\n    a = x\n    return a, 1\ndef g():\n    return a",
                    "a = None\ndef f(x):\n    a = x\n    yield a\ndef g():\n    return a",
                    "a = None\ndef f(x, a=None):\n    if a is None:\n        a = 30\n    x.get(a)\ndef g():\n    return a",
                    // No assignment.
                    "a = None\ndef f(x):\n    for a in x:\n        print(a)\ndef g():\n    return a",
                    "_a = None\ndef f(x):\n    _a = x\n    globals()['_a'] = _a\ndef g():\n    return _a",
                ],
            ),
        }
    }
}

impl Rule for HiddenGlobal {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let body = &file.module().body;
        let mut empty: HashMap<&str, usize> = HashMap::new();
        for name in body.iter().flat_map(set_to_none) {
            *empty.entry(name).or_default() += 1;
        }
        if empty.is_empty() || file.mentions("globals()") {
            return;
        }
        let mut scopes = Scopes::default();
        scopes.visit_body(body);
        // Nobody knows what a star import sets.
        if scopes.set_by_module.contains_key("*") {
            return;
        }
        empty.retain(|name, count| {
            // Any other line that sets it gives it a value.
            scopes.set_by_module.get(name) == Some(count) && !scopes.declared.contains(name)
        });
        if empty.is_empty() {
            return;
        }
        // The first function that reads each of the module's variables.
        let mut readers: HashMap<&str, &str> = HashMap::new();
        for function in &scopes.functions {
            for name in &function.reads {
                if empty.contains_key(name) && !scopes.is_local(function, name) {
                    readers.entry(name).or_insert(function.name);
                }
            }
        }
        for function in &scopes.functions {
            let mut seen = function.meant_to_be_local();
            for target in &function.assigned {
                let name = target.id.as_str();
                let Some(reader) = readers.get(name) else {
                    continue;
                };
                // In a function inside another one that has it too, it hides that one.
                let hides_module = function
                    .outer
                    .is_none_or(|outer| !scopes.is_local(&scopes.functions[outer], name));
                if hides_module && seen.insert(name) {
                    report.report(
                        *target,
                        format!(
                            "this sets a local variable of `{}`, so the module's `{name}` stays `None`, and `{reader}` reads that one",
                            function.name
                        ),
                    );
                }
            }
        }
    }
}

/// The names in `a = b = None` and `a: int | None = None`.
fn set_to_none(stmt: &Stmt) -> Vec<&str> {
    let (targets, value) = match stmt {
        Stmt::Assign(assign) => (&*assign.targets, &assign.value),
        Stmt::AnnAssign(assign) => match &assign.value {
            Some(value) => (std::slice::from_ref(&*assign.target), value),
            None => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    if !value.is_none_literal_expr() {
        return Vec::new();
    }
    let names = targets.iter().filter_map(Expr::as_name_expr);
    names.map(|name| name.id.as_str()).collect()
}

/// What one function does with names.
#[derive(Default)]
struct Function<'a> {
    name: &'a str,
    /// The function around it, as an index. A class in between doesn't count, as for Python.
    outer: Option<usize>,
    /// Every name that belongs to it, and how many places set it, in whatever way.
    local: HashMap<&'a str, usize>,
    /// Those that a plain assignment sets to something.
    assigned: Vec<&'a ExprName>,
    /// Those that it returns or yields.
    returned: Vec<&'a ExprName>,
    reads: HashSet<&'a str>,
}

impl<'a> Function<'a> {
    /// The names that are surely not missing a `global`: those that it returns, and those that something else than a plain
    /// assignment sets too, such as a parameter, a loop, a type or `= None`.
    fn meant_to_be_local(&self) -> HashSet<&'a str> {
        let mut others = self.local.clone();
        for target in &self.assigned {
            if let Some(count) = others.get_mut(target.id.as_str()) {
                *count -= 1;
            }
        }
        others.retain(|_, count| *count > 0);
        let returned = self.returned.iter().map(|name| name.id.as_str());
        others.into_keys().chain(returned).collect()
    }
}

/// Where a name gets its value.
#[derive(Clone, Copy, Default)]
enum Scope {
    #[default]
    Module,
    Class,
    /// As an index.
    Function(usize),
}

/// The functions of a file. Names in a comprehension or a `lambda` count as names of the function around it, so that
/// one of them is never taken for the module's variable.
#[derive(Default)]
struct Scopes<'a> {
    functions: Vec<Function<'a>>,
    scope: Scope,
    /// The innermost function, also from inside a class in it.
    innermost: Option<usize>,
    /// How many places at the top of the module set a name.
    set_by_module: HashMap<&'a str, usize>,
    /// The names in `global` statements.
    declared: HashSet<&'a str>,
}

impl<'a> Scopes<'a> {
    /// Whether a name in a function is a variable of it or of a function around it.
    fn is_local(&self, function: &Function, name: &str) -> bool {
        let next = |function: &&Function| function.outer.map(|outer| &self.functions[outer]);
        std::iter::successors(Some(function), next)
            .any(|function| function.local.contains_key(name))
    }

    fn set(&mut self, name: &'a str) {
        match self.scope {
            Scope::Module => *self.set_by_module.entry(name).or_default() += 1,
            Scope::Class => {}
            Scope::Function(index) => {
                *self.functions[index].local.entry(name).or_default() += 1;
            }
        }
    }

    fn visit_function(&mut self, function: &'a StmtFunctionDef) {
        for decorator in &function.decorator_list {
            self.visit_decorator(decorator);
        }
        // A default is read once, where the function is defined.
        for default in function
            .parameters
            .iter()
            .filter_map(AnyParameterRef::default)
        {
            self.visit_expr(default);
        }
        let new = self.functions.len();
        self.functions.push(Function {
            name: function.name.as_str(),
            outer: self.innermost,
            ..Function::default()
        });
        let outer = (self.scope, self.innermost);
        (self.scope, self.innermost) = (Scope::Function(new), Some(new));
        for parameter in &*function.parameters {
            self.set(parameter.name());
        }
        self.visit_body(&function.body);
        (self.scope, self.innermost) = outer;
    }

    fn visit_class(&mut self, class: &'a StmtClassDef) {
        for decorator in &class.decorator_list {
            self.visit_decorator(decorator);
        }
        if let Some(arguments) = &class.arguments {
            self.visit_arguments(arguments);
        }
        let outer = std::mem::replace(&mut self.scope, Scope::Class);
        self.visit_body(&class.body);
        self.scope = outer;
    }
}

impl<'a> Visitor<'a> for Scopes<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                self.set(&function.name);
                self.visit_function(function);
            }
            Stmt::ClassDef(class) => {
                self.set(&class.name);
                self.visit_class(class);
            }
            Stmt::Global(outer) => self
                .declared
                .extend(outer.names.iter().map(Identifier::as_str)),
            Stmt::Nonlocal(outer) => {
                for name in &outer.names {
                    self.set(name);
                }
            }
            // `a: int` alone sets nothing at the top of a module.
            Stmt::AnnAssign(assign)
                if assign.value.is_none() && matches!(self.scope, Scope::Module) => {}
            _ => {
                if let Scope::Function(index) = self.scope {
                    let function = &mut self.functions[index];
                    match stmt {
                        Stmt::Assign(assign) if !assign.value.is_none_literal_expr() => {
                            for target in &assign.targets {
                                add_names(target, &mut function.assigned);
                            }
                        }
                        Stmt::Return(end) => {
                            if let Some(value) = &end.value {
                                add_names(value, &mut function.returned);
                            }
                        }
                        _ => {}
                    }
                }
                walk_stmt(self, stmt);
            }
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Name(name) = expr {
            if !name.ctx.is_load() {
                self.set(&name.id);
            } else if let Scope::Function(index) = self.scope {
                self.functions[index].reads.insert(&name.id);
            }
        }
        if let Expr::Yield(given) = expr
            && let Some(value) = &given.value
            && let Scope::Function(index) = self.scope
        {
            add_names(value, &mut self.functions[index].returned);
        }
        walk_expr(self, expr);
    }

    fn visit_parameter(&mut self, parameter: &'a Parameter) {
        self.set(&parameter.name);
        walk_parameter(self, parameter);
    }

    fn visit_alias(&mut self, alias: &'a Alias) {
        let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
        self.set(name.split('.').next().unwrap_or(name));
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        let ExceptHandler::ExceptHandler(caught) = handler;
        if let Some(name) = &caught.name {
            self.set(name);
        }
        walk_except_handler(self, handler);
    }

    fn visit_pattern(&mut self, pattern: &'a Pattern) {
        if let Some(name) = pattern.capture_name() {
            self.set(name);
        }
        walk_pattern(self, pattern);
    }
}

/// The names in `a`, `a, b` and `a, *b`.
fn add_names<'a>(target: &'a Expr, names: &mut Vec<&'a ExprName>) {
    match target {
        Expr::Name(name) => names.push(name),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|it| add_names(it, names)),
        Expr::List(list) => list.elts.iter().for_each(|it| add_names(it, names)),
        Expr::Starred(starred) => add_names(&starred.value, names),
        _ => {}
    }
}
