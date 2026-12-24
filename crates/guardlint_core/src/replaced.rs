//! Finds where a name may still hold what a star import gave it.
//!
//! ty can't read `from package import *` when the package is not installed, so it does not know
//! that a name may come from there. This follows the code in the order in which it runs, and
//! keeps track of whether the import has run and nothing has surely replaced the name since.

use std::collections::HashSet;

use crate::ast::visitor::{Visitor, walk_expr, walk_stmt};
use crate::ast::{
    BoolOp, Comprehension, ExceptHandler, Expr, Stmt, StmtMatch, StmtTry, StmtWith, UnaryOp,
};
use crate::{Ranged, TextRange, TextSize};

/// Context managers that go on after an exception, and so may skip the end of their block.
const SWALLOW: [&str; 4] = ["suppress", "raises", "assertRaises", "assertRaisesRegex"];

/// Where the code in `module` reads `name` while it may hold what the import at `star` gave it.
///
/// `bindings` are the places that bind the name, in the order of the file. `never_ends` tells
/// whether an expression never gives a value, such as `sys.exit()`.
pub(crate) fn reads_from_star(
    module: &[Stmt],
    name: &str,
    star: TextRange,
    bindings: &[TextSize],
    never_ends: &dyn Fn(&Expr) -> bool,
) -> HashSet<TextSize> {
    let mut walk = Walk {
        name,
        star,
        bindings,
        never_ends,
        held: false,
        held_at_break: false,
        in_own_class: false,
        other_branches: Vec::new(),
        found: HashSet::new(),
    };
    walk.visit_body(module);
    walk.found
}

struct Walk<'a> {
    name: &'a str,
    star: TextRange,
    bindings: &'a [TextSize],
    never_ends: &'a dyn Fn(&Expr) -> bool,
    /// Whether the name may hold the star's value here. Also false where code can't get to.
    held: bool,
    /// The same, for any `break` so far in the innermost loop.
    held_at_break: bool,
    /// Whether this is in a class that replaces the name. Its methods run after that, but maybe
    /// also after a star import further down.
    in_own_class: bool,
    /// Code that does not run when the star import does, such as the `if` for an import in `else`.
    other_branches: Vec<TextRange>,
    found: HashSet<TextSize>,
}

/// Whether the name may hold the star's value after a condition, for each result.
#[derive(Clone, Copy)]
struct After {
    truthy: bool,
    falsy: bool,
}

impl Walk<'_> {
    fn is_bound_in(&self, range: TextRange) -> bool {
        let next = self.bindings.partition_point(|&at| at < range.start());
        self.bindings.get(next).is_some_and(|&at| at < range.end())
    }

    fn bind(&mut self, range: TextRange) {
        self.held &= !self.is_bound_in(range);
    }

    /// Follows a block that starts with the name `held` or not, and gives how it ends.
    fn block(&mut self, held: bool, body: &[Stmt]) -> bool {
        self.held = held;
        self.visit_body(body);
        self.held
    }

    fn condition(&mut self, test: &Expr) -> After {
        match test {
            Expr::BoolOp(both) => {
                let mut left_early = false;
                let is_and = both.op == BoolOp::And;
                for value in &both.values {
                    let after = self.condition(value);
                    let (go_on, stop) = if is_and {
                        (after.truthy, after.falsy)
                    } else {
                        (after.falsy, after.truthy)
                    };
                    left_early |= stop;
                    self.held = go_on;
                }
                if is_and {
                    After {
                        truthy: self.held,
                        falsy: left_early,
                    }
                } else {
                    After {
                        truthy: left_early,
                        falsy: self.held,
                    }
                }
            }
            Expr::UnaryOp(not) if not.op == UnaryOp::Not => {
                let after = self.condition(&not.operand);
                After {
                    truthy: after.falsy,
                    falsy: after.truthy,
                }
            }
            _ => {
                self.visit_expr(test);
                let constant = match test {
                    Expr::BooleanLiteral(literal) => Some(literal.value),
                    Expr::NumberLiteral(literal) => literal.value.as_int().map(|int| *int != 0),
                    _ => None,
                };
                After {
                    truthy: self.held && constant != Some(false),
                    falsy: self.held && constant != Some(true),
                }
            }
        }
    }

    /// Follows code that runs when it is called.
    fn later(&mut self, start: TextSize, run: impl FnOnce(&mut Self)) {
        let (held, held_at_break) = (self.held, self.held_at_break);
        let star_may_follow = start < self.star.start()
            && !self
                .other_branches
                .iter()
                .any(|branch| branch.contains(start));
        self.held = held && !self.in_own_class || star_may_follow;
        run(self);
        (self.held, self.held_at_break) = (held, held_at_break);
    }

    /// Follows the body of a loop. Gives whether the name may be held after a `break`.
    fn repeat(&mut self, held: bool, body: &[Stmt]) -> bool {
        let outer = std::mem::replace(&mut self.held_at_break, false);
        self.block(held, body);
        std::mem::replace(&mut self.held_at_break, outer)
    }

    fn comprehension(&mut self, generators: &[Comprehension], results: &[&Expr]) {
        let mut after = None;
        for generator in generators {
            self.visit_expr(&generator.iter);
            // The first part always runs, and the rest may never do.
            after.get_or_insert(self.held);
            for test in &generator.ifs {
                self.held = self.condition(test).truthy;
            }
        }
        for result in results {
            self.visit_expr(result);
        }
        self.held = after.unwrap_or(self.held);
    }

    fn attempt(&mut self, attempt: &StmtTry) {
        // When the import itself fails, it brings in nothing.
        let raised = self.held
            || attempt.body.split_last().is_some_and(|(last, rest)| {
                self.star_is_in(rest)
                    || !last.is_import_from_stmt() && self.star_is_in(&attempt.body)
            });
        let outer_break = self.held_at_break;
        // The start of the body does run before a handler, but what a handler replaces is seldom
        // there. All of the body runs before `else`.
        let handlers = attempt.handlers.iter().map(|handler| {
            let ExceptHandler::ExceptHandler(handler) = handler;
            &*handler.body
        });
        self.choose_one(std::iter::once(&*attempt.body).chain(handlers.clone()));
        self.choose_one(std::iter::once(&*attempt.orelse).chain(handlers));
        self.visit_body(&attempt.body);
        self.visit_body(&attempt.orelse);
        let mut held = self.held;
        for handler in &attempt.handlers {
            let ExceptHandler::ExceptHandler(handler) = handler;
            self.held = raised;
            if let Some(caught) = &handler.type_ {
                self.visit_expr(caught);
            }
            if let Some(name) = &handler.name {
                self.bind(name.range());
            }
            self.visit_body(&handler.body);
            held |= self.held;
        }
        // The last block runs after an exception too, but then the code after it does not.
        let raised = raised || self.star_is_in(&attempt.body);
        let inner_break = std::mem::replace(&mut self.held_at_break, outer_break);
        let kept = self.block(raised || held, &attempt.finalbody);
        self.held_at_break |= inner_break && kept;
        self.held = held && kept || self.star_is_in(&attempt.finalbody);
    }

    fn star_is_in(&self, body: &[Stmt]) -> bool {
        body.iter()
            .any(|stmt| stmt.range().contains_range(self.star))
    }

    /// Remembers which of the `branches` of a statement exclude the star import.
    fn choose_one<'b>(&mut self, branches: impl Iterator<Item = &'b [Stmt]> + Clone) {
        if branches.clone().any(|body| self.star_is_in(body)) {
            for body in branches {
                if let (false, [first, ..], Some(last)) = (self.star_is_in(body), body, body.last())
                {
                    self.other_branches.push(first.range().cover(last.range()));
                }
            }
        }
    }

    fn with(&mut self, with: &StmtWith) {
        let mut swallows = false;
        for item in &with.items {
            self.visit_expr(&item.context_expr);
            if let Some(target) = &item.optional_vars {
                self.visit_expr(target);
                self.bind(target.range());
            }
            swallows |= match &item.context_expr {
                Expr::Call(call) => match &*call.func {
                    Expr::Name(name) => SWALLOW.contains(&name.id.as_str()),
                    Expr::Attribute(attribute) => SWALLOW.contains(&attribute.attr.as_str()),
                    _ => false,
                },
                _ => false,
            };
        }
        let skipped = swallows && (self.held || self.star_is_in(&with.body));
        self.visit_body(&with.body);
        self.held |= skipped;
    }

    fn choose(&mut self, choice: &StmtMatch) {
        self.choose_one(choice.cases.iter().map(|case| &*case.body));
        self.visit_expr(&choice.subject);
        let mut unmatched = self.held;
        let mut held = false;
        for case in &choice.cases {
            self.held = unmatched;
            self.visit_pattern(&case.pattern);
            self.bind(case.pattern.range());
            if let Some(guard) = &case.guard {
                self.held = self.condition(guard).truthy;
            } else if case.pattern.is_irrefutable() {
                unmatched = false;
            }
            self.visit_body(&case.body);
            held |= self.held;
        }
        self.held = held || unmatched;
    }
}

impl<'a> Visitor<'a> for Walk<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Return(_) | Stmt::Raise(_) | Stmt::Continue(_) => {
                walk_stmt(self, stmt);
                self.held = false;
            }
            Stmt::Break(_) => {
                self.held_at_break |= self.held;
                self.held = false;
            }
            Stmt::Expr(expr) => {
                self.visit_expr(&expr.value);
                self.held &= !(self.never_ends)(&expr.value);
            }
            Stmt::Assert(assert) => {
                let after = self.condition(&assert.test);
                if let Some(message) = &assert.msg {
                    self.held = after.falsy;
                    self.visit_expr(message);
                }
                self.held = after.truthy;
            }
            Stmt::FunctionDef(def) => {
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(params) = &def.type_params {
                    self.visit_type_params(params);
                }
                self.visit_parameters(&def.parameters);
                if let Some(returns) = &def.returns {
                    self.visit_annotation(returns);
                }
                self.bind(def.name.range());
                self.later(stmt.start(), |walk| walk.visit_body(&def.body));
            }
            Stmt::ClassDef(def) => {
                for decorator in &def.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(params) = &def.type_params {
                    self.visit_type_params(params);
                }
                if let Some(arguments) = &def.arguments {
                    self.visit_arguments(arguments);
                }
                // What the body binds are attributes, so the name outside keeps its value.
                let held = self.held;
                let outer = self.in_own_class;
                self.in_own_class |= self.is_bound_in(def.name.range());
                self.visit_body(&def.body);
                self.in_own_class = outer;
                self.held = held || self.star_is_in(&def.body);
                self.bind(def.name.range());
            }
            Stmt::For(each) => {
                self.visit_expr(&each.iter);
                let held = self.held;
                self.visit_expr(&each.target);
                self.bind(each.target.range());
                let at_break = self.repeat(self.held, &each.body);
                // The loop may run zero times.
                let held = held || self.star_is_in(&each.body);
                self.held = self.block(held, &each.orelse) || at_break;
            }
            Stmt::While(each) => {
                self.held |= self.star_is_in(&each.body);
                let after = self.condition(&each.test);
                let at_break = self.repeat(after.truthy, &each.body);
                self.held = self.block(after.falsy, &each.orelse) || at_break;
            }
            Stmt::If(branch) => {
                let clauses = branch.elif_else_clauses.iter().map(|clause| &*clause.body);
                self.choose_one(std::iter::once(&*branch.body).chain(clauses));
                let after = self.condition(&branch.test);
                let mut held = self.block(after.truthy, &branch.body);
                let mut otherwise = after.falsy;
                for clause in &branch.elif_else_clauses {
                    self.held = otherwise;
                    let after = clause.test.as_ref().map_or(
                        After {
                            truthy: otherwise,
                            falsy: false,
                        },
                        |test| self.condition(test),
                    );
                    otherwise = after.falsy;
                    held |= self.block(after.truthy, &clause.body);
                }
                self.held = held || otherwise;
            }
            Stmt::With(with) => self.with(with),
            Stmt::Match(choice) => self.choose(choice),
            Stmt::Try(attempt) => self.attempt(attempt),
            _ => {
                walk_stmt(self, stmt);
                match stmt {
                    Stmt::Assign(assign) => {
                        for target in &assign.targets {
                            self.bind(target.range());
                        }
                    }
                    Stmt::AugAssign(assign) => self.bind(assign.target.range()),
                    // `name: int` alone gives it no value.
                    Stmt::AnnAssign(assign) if assign.value.is_some() => {
                        self.bind(assign.target.range());
                    }
                    Stmt::Import(_) | Stmt::ImportFrom(_) | Stmt::TypeAlias(_) => {
                        self.bind(stmt.range());
                    }
                    _ => {}
                }
                self.held |= stmt.range().contains_range(self.star);
            }
        }
    }

    fn visit_annotation(&mut self, annotation: &'a Expr) {
        // In a class, its own name means the class, although it is not bound yet.
        if !self.in_own_class {
            self.visit_expr(annotation);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) => {
                if self.held && name.id.as_str() == self.name {
                    self.found.insert(name.start());
                }
            }
            Expr::Named(named) => {
                self.visit_expr(&named.value);
                self.bind(named.target.range());
            }
            Expr::BoolOp(_) => {
                let after = self.condition(expr);
                self.held = after.truthy || after.falsy;
            }
            Expr::If(choice) => {
                let after = self.condition(&choice.test);
                self.held = after.truthy;
                self.visit_expr(&choice.body);
                let held = std::mem::replace(&mut self.held, after.falsy);
                self.visit_expr(&choice.orelse);
                self.held |= held;
            }
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    self.visit_parameters(parameters);
                }
                self.later(expr.start(), |walk| walk.visit_expr(&lambda.body));
            }
            Expr::ListComp(all) => self.comprehension(&all.generators, &[&all.elt]),
            Expr::SetComp(all) => self.comprehension(&all.generators, &[&all.elt]),
            Expr::DictComp(all) => {
                let results: Vec<&Expr> = all
                    .key
                    .iter()
                    .chain([&all.value])
                    .map(|part| &**part)
                    .collect();
                self.comprehension(&all.generators, &results);
            }
            Expr::Generator(all) => self.comprehension(&all.generators, &[&all.elt]),
            _ => walk_expr(self, expr),
        }
    }
}
