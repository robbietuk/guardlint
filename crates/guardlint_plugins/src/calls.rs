//! Which functions of a file its calls run, going by the scopes in the file.

use std::collections::HashMap;

use guardlint_core::FileContext;
use guardlint_core::ast::helpers::map_subscript;
use guardlint_core::ast::visitor::{
    Visitor, walk_except_handler, walk_expr, walk_pattern, walk_stmt,
};
use guardlint_core::ast::{
    Comprehension, ExceptHandler, Expr, Identifier, Parameters, Pattern, Stmt, StmtFunctionDef,
};

/// The scope of the module is always the first.
const MODULE: usize = 0;

/// What a place in the file gives a name.
#[derive(Clone, Copy)]
enum Bound<'a> {
    Function(&'a StmtFunctionDef),
    /// The class with this scope, or an instance of it in `self`.
    Class(usize),
    /// An import, a parameter or any other value.
    Other,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Class,
    /// The body of a function or a lambda.
    Function,
    /// A comprehension, in which `:=` sets a name of the scope around it.
    Comprehension,
}

struct Scope<'a> {
    /// `None` for the module.
    inside: Option<(usize, Kind)>,
    /// What a class inherits from.
    bases: &'a [Expr],
    names: HashMap<&'a str, Vec<Bound<'a>>>,
    /// The names that `global` says are the module's.
    globals: Vec<&'a str>,
}

pub(crate) struct Call<'a> {
    pub expr: &'a Expr,
    pub name: &'a str,
    /// The name before the dot: `self` in `self.quiet(run)`.
    owner: Option<&'a str>,
    scope: usize,
}

/// The calls in a file, and what its scopes say about the names in them.
pub(crate) struct Calls<'a> {
    pub all: Vec<Call<'a>>,
    scopes: Vec<Scope<'a>>,
    /// Values that replace an attribute, as in `self.run = run`: the scope, the owner and the name.
    replaced: Vec<(usize, &'a str, &'a str)>,
    current: usize,
}

impl<'a> Calls<'a> {
    pub(crate) fn of(body: &'a [Stmt]) -> Self {
        let mut found = Self {
            all: Vec::new(),
            scopes: vec![Scope {
                inside: None,
                bases: &[],
                names: HashMap::new(),
                globals: Vec::new(),
            }],
            replaced: Vec::new(),
            current: MODULE,
        };
        found.visit_body(body);
        for (scope, owner, name) in std::mem::take(&mut found.replaced) {
            if let Some(class) = found.class(owner, scope) {
                found.bind_in(class, name, Bound::Other);
            }
        }
        found
    }

    /// The functions that a call may run, with `None` for something else. Empty when nothing in the
    /// file says what it runs.
    pub(crate) fn functions(
        &self,
        file: &FileContext,
        call: &Call,
    ) -> Vec<Option<&'a StmtFunctionDef>> {
        let mut found = Vec::new();
        if let Some(owner) = call.owner {
            if let Some(class) = self.class(owner, call.scope) {
                self.add_methods(file, class, call.name, &mut found, &mut Vec::new());
            }
        } else {
            found.extend(self.look_up(call.name, call.scope).iter().map(function));
        }
        found
    }

    /// Everything that a name may stand for in a scope.
    fn look_up(&self, name: &str, from: usize) -> &[Bound<'a>] {
        let mut at = from;
        loop {
            let scope = &self.scopes[at];
            if scope.globals.contains(&name) {
                at = MODULE;
                continue;
            }
            // Only the body of a class itself sees its names.
            let is_seen = at == from || !matches!(scope.inside, Some((_, Kind::Class)));
            if let Some(found) = scope.names.get(name).filter(|_| is_seen) {
                return found;
            }
            match scope.inside {
                Some((around, _)) => at = around,
                None => return &[],
            }
        }
    }

    /// The one class that a name stands for.
    fn class(&self, name: &str, scope: usize) -> Option<usize> {
        match self.look_up(name, scope) {
            [Bound::Class(class)] => Some(*class),
            _ => None,
        }
    }

    /// Adds what a method may be in a class, or else in what the class inherits from.
    fn add_methods(
        &self,
        file: &FileContext,
        class: usize,
        name: &str,
        found: &mut Vec<Option<&'a StmtFunctionDef>>,
        seen: &mut Vec<usize>,
    ) {
        if seen.contains(&class) {
            return;
        }
        seen.push(class);
        let scope = &self.scopes[class];
        if let Some(bound) = scope.names.get(name) {
            found.extend(bound.iter().map(function));
            return;
        }
        let around = scope.inside.map_or(MODULE, |(around, _)| around);
        for base in scope.bases {
            let base = map_subscript(base);
            let known = base
                .as_name_expr()
                .and_then(|base| self.class(base.id.as_str(), around));
            if let Some(known) = known {
                self.add_methods(file, known, name, found, seen);
            } else if found.is_empty() && file.has_attribute(base, name) != Some(false) {
                // This class is from elsewhere, and its method would go before those of later ones.
                found.push(None);
            }
        }
    }

    fn bind_in(&mut self, scope: usize, name: &'a str, bound: Bound<'a>) {
        let is_global = self.scopes[scope].globals.contains(&name);
        let scope = if is_global { MODULE } else { scope };
        self.scopes[scope]
            .names
            .entry(name)
            .or_default()
            .push(bound);
    }

    fn bind(&mut self, name: &'a str, bound: Bound<'a>) {
        self.bind_in(self.current, name, bound);
    }

    /// Starts a scope, and gives the one around it, to go back to.
    fn enter(&mut self, kind: Kind, bases: &'a [Expr]) -> usize {
        self.scopes.push(Scope {
            inside: Some((self.current, kind)),
            bases,
            names: HashMap::new(),
            globals: Vec::new(),
        });
        std::mem::replace(&mut self.current, self.scopes.len() - 1)
    }

    fn bind_parameters(&mut self, parameters: &'a Parameters) {
        for parameter in parameters {
            self.bind(parameter.name().as_str(), Bound::Other);
        }
    }

    fn function(&mut self, def: &'a StmtFunctionDef) {
        for decorator in &def.decorator_list {
            self.visit_decorator(decorator);
        }
        self.visit_parameters(&def.parameters);
        if let Some(returns) = &def.returns {
            self.visit_annotation(returns);
        }
        self.bind(def.name.as_str(), Bound::Function(def));
        let is_method = matches!(self.scopes[self.current].inside, Some((_, Kind::Class)));
        let class = self.current;
        let around = self.enter(Kind::Function, &[]);
        self.bind_parameters(&def.parameters);
        let first = def.parameters.iter_non_variadic_params().next();
        if let Some(first) = first.map(|first| first.name().as_str())
            && is_method
            && matches!(first, "self" | "cls")
        {
            let names = &mut self.scopes[self.current].names;
            names.insert(first, vec![Bound::Class(class)]);
        }
        self.visit_body(&def.body);
        self.current = around;
    }

    fn comprehension(&mut self, generators: &'a [Comprehension], results: &[&'a Expr]) {
        // The first part is read in the scope around it.
        if let Some(first) = generators.first() {
            self.visit_expr(&first.iter);
        }
        let around = self.enter(Kind::Comprehension, &[]);
        for (index, generator) in generators.iter().enumerate() {
            if index > 0 {
                self.visit_expr(&generator.iter);
            }
            self.visit_expr(&generator.target);
            for test in &generator.ifs {
                self.visit_expr(test);
            }
        }
        for result in results {
            self.visit_expr(result);
        }
        self.current = around;
    }
}

fn function<'a>(bound: &Bound<'a>) -> Option<&'a StmtFunctionDef> {
    match bound {
        Bound::Function(def) => Some(def),
        Bound::Class(_) | Bound::Other => None,
    }
}

impl<'a> Visitor<'a> for Calls<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(def) => return self.function(def),
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(arguments) = &class.arguments {
                    self.visit_arguments(arguments);
                }
                let around = self.enter(Kind::Class, class.bases());
                let scope = self.current;
                self.visit_body(&class.body);
                self.current = around;
                self.bind(class.name.as_str(), Bound::Class(scope));
                return;
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    // `import a.b` binds `a`.
                    let first = alias.name.split('.').next().unwrap_or(&alias.name);
                    let name = alias.asname.as_ref().map_or(first, |name| name.as_str());
                    self.bind(name, Bound::Other);
                }
            }
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    let name = alias.asname.as_ref().unwrap_or(&alias.name);
                    self.bind(name.as_str(), Bound::Other);
                }
            }
            Stmt::Global(global) => {
                let names = global.names.iter().map(Identifier::as_str);
                self.scopes[self.current].globals.extend(names);
            }
            // The name may be of any function around this one, and is set to something else here.
            Stmt::Nonlocal(nonlocal) => {
                let mut at = self.current;
                while let Some((around, kind)) = self.scopes[at].inside {
                    if at != self.current && kind == Kind::Function {
                        for name in &nonlocal.names {
                            self.bind_in(at, name.as_str(), Bound::Other);
                        }
                    }
                    at = around;
                }
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        let ExceptHandler::ExceptHandler(inner) = handler;
        if let Some(name) = &inner.name {
            self.bind(name.as_str(), Bound::Other);
        }
        walk_except_handler(self, handler);
    }

    fn visit_pattern(&mut self, pattern: &'a Pattern) {
        let name = match pattern {
            Pattern::MatchAs(named) => named.name.as_ref(),
            Pattern::MatchStar(star) => star.name.as_ref(),
            Pattern::MatchMapping(mapping) => mapping.rest(),
            _ => None,
        };
        if let Some(name) = name {
            self.bind(name.as_str(), Bound::Other);
        }
        walk_pattern(self, pattern);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) if name.ctx.is_store() => self.bind(name.id.as_str(), Bound::Other),
            Expr::Attribute(target) if target.ctx.is_store() => {
                if let Some(owner) = target.value.as_name_expr() {
                    let set = (self.current, owner.id.as_str(), target.attr.as_str());
                    self.replaced.push(set);
                }
            }
            Expr::Named(named) => {
                self.visit_expr(&named.value);
                let inner = self.current;
                while let Some((around, Kind::Comprehension)) = self.scopes[self.current].inside {
                    self.current = around;
                }
                self.visit_expr(&named.target);
                self.current = inner;
                return;
            }
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    self.visit_parameters(parameters);
                }
                let around = self.enter(Kind::Function, &[]);
                if let Some(parameters) = &lambda.parameters {
                    self.bind_parameters(parameters);
                }
                self.visit_expr(&lambda.body);
                self.current = around;
                return;
            }
            Expr::ListComp(all) => return self.comprehension(&all.generators, &[&all.elt]),
            Expr::SetComp(all) => return self.comprehension(&all.generators, &[&all.elt]),
            Expr::Generator(all) => return self.comprehension(&all.generators, &[&all.elt]),
            Expr::DictComp(all) => {
                let results: Vec<&Expr> = all
                    .key
                    .iter()
                    .chain([&all.value])
                    .map(|part| &**part)
                    .collect();
                return self.comprehension(&all.generators, &results);
            }
            Expr::Call(call) => {
                let called = match &*call.func {
                    Expr::Name(name) => Some((None, name.id.as_str())),
                    Expr::Attribute(method) => method
                        .value
                        .as_name_expr()
                        .map(|owner| (Some(owner.id.as_str()), method.attr.as_str())),
                    _ => None,
                };
                if let Some((owner, name)) = called {
                    self.all.push(Call {
                        expr,
                        name,
                        owner,
                        scope: self.current,
                    });
                }
            }
            _ => {}
        }
        walk_expr(self, expr);
    }
}
