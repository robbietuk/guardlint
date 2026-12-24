//! Works out whether code has surely given a name a new value.
//!
//! ty can't read `from package import *` when the package is not installed, so it does not know
//! that a name may come from there. What replaces such a name has to be seen in the code.

use crate::ast::{ExceptHandler, Expr, Stmt};
use crate::{Ranged, TextRange, TextSize};

/// Where a file binds one name, and which code never ends.
pub(crate) struct Replacements<'a> {
    /// In the order of the file.
    bindings: Vec<TextSize>,
    /// Whether an expression never gives a value, such as `sys.exit()`.
    never_ends: &'a dyn Fn(&Expr) -> bool,
}

impl<'a> Replacements<'a> {
    pub(crate) fn new(mut bindings: Vec<TextSize>, never_ends: &'a dyn Fn(&Expr) -> bool) -> Self {
        bindings.sort_unstable();
        Self {
            bindings,
            never_ends,
        }
    }

    /// Whether the name has surely been bound again when `name`, somewhere in `suite`, is read.
    pub(crate) fn come_before(&self, suite: &[Stmt], name: TextRange) -> bool {
        self.within(TextRange::new(TextSize::new(0), name.start()))
            .iter()
            .filter_map(|&binding| statement_at(suite, binding))
            .any(|stmt| stmt.end() <= name.start() && self.surely_bind(stmt))
            || statement_at(suite, name.start()).is_some_and(|stmt| self.come_inside(stmt, name))
    }

    fn within(&self, range: TextRange) -> &[TextSize] {
        let start = self.bindings.partition_point(|&at| at < range.start());
        let end = self.bindings.partition_point(|&at| at < range.end());
        &self.bindings[start..end]
    }

    fn are_in(&self, range: TextRange) -> bool {
        !self.within(range).is_empty()
    }

    /// Like [`Self::come_before`], for the statement that `name` is in.
    fn come_inside(&self, stmt: &Stmt, name: TextRange) -> bool {
        let holds = |suite: &[Stmt]| range_of(suite).contains_range(name);
        let before = |suite: &[Stmt]| holds(suite) && self.come_before(suite, name);
        let is_between = |start: TextSize| {
            start < name.start() && self.are_in(TextRange::new(start, name.start()))
        };
        match stmt {
            Stmt::FunctionDef(def) => {
                holds(&def.body) && (self.are_in(def.name.range()) || before(&def.body))
            }
            Stmt::ClassDef(def) => {
                holds(&def.body) && (self.are_in(def.name.range()) || before(&def.body))
            }
            Stmt::For(each) => {
                let in_target = holds(&each.body) && self.are_in(each.target.range());
                in_target || before(&each.body) || before(&each.orelse)
            }
            Stmt::While(each) => {
                self.are_in(each.test.range()) && is_between(each.test.start())
                    || before(&each.body)
                    || before(&each.orelse)
            }
            Stmt::If(branch) => {
                is_between(branch.test.start()) && self.are_in(branch.test.range())
                    || before(&branch.body)
                    || branch
                        .elif_else_clauses
                        .iter()
                        .any(|clause| before(&clause.body))
            }
            Stmt::With(with) => {
                let start = with.items.first().map_or(with.start(), Ranged::start);
                let end = with.items.last().map_or(with.start(), Ranged::end);
                self.are_in(TextRange::new(start, end.min(name.start()))) || before(&with.body)
            }
            Stmt::Match(choice) => choice.cases.iter().any(|case| {
                case.range().contains_range(name)
                    && (is_between(case.pattern.start()) && self.are_in(case.pattern.range())
                        || before(&case.body))
            }),
            Stmt::Try(attempt) => {
                before(&attempt.body)
                    || attempt.handlers.iter().any(|handler| {
                        let ExceptHandler::ExceptHandler(handler) = handler;
                        let caught = handler.name.as_ref();
                        holds(&handler.body) && caught.is_some_and(|as_| self.are_in(as_.range()))
                            || before(&handler.body)
                    })
                    || holds(&attempt.orelse) && self.surely_bind_in(&attempt.body)
                    || before(&attempt.orelse)
                    || before(&attempt.finalbody)
            }
            // The right side runs before the name on the left is bound.
            Stmt::Assign(assign) => is_between(assign.value.start()),
            Stmt::AnnAssign(assign) => assign
                .value
                .as_ref()
                .is_some_and(|value| is_between(value.start())),
            Stmt::AugAssign(assign) => is_between(assign.value.start()),
            _ => is_between(stmt.start()),
        }
    }

    /// Whether the name is bound when the code after `suite` runs, if it does.
    fn surely_bind_in(&self, suite: &[Stmt]) -> bool {
        suite.iter().any(|stmt| self.surely_bind(stmt))
    }

    fn surely_bind(&self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Return(_) | Stmt::Raise(_) | Stmt::Break(_) | Stmt::Continue(_) => true,
            Stmt::Expr(expr) => self.are_in(stmt.range()) || (self.never_ends)(&expr.value),
            Stmt::FunctionDef(def) => self.are_in(def.name.range()),
            Stmt::ClassDef(def) => self.are_in(def.name.range()),
            Stmt::AnnAssign(assign) => assign.value.is_some() && self.are_in(stmt.range()),
            // A loop may run zero times.
            Stmt::For(each) => self.are_in(each.iter.range()),
            Stmt::While(each) => {
                self.are_in(each.test.range())
                    || is_true(&each.test) && self.surely_bind_in(&each.body)
            }
            Stmt::With(with) => {
                with.items.iter().any(|item| self.are_in(item.range()))
                    || self.surely_bind_in(&with.body)
            }
            Stmt::If(branch) => {
                let clauses = &branch.elif_else_clauses;
                self.are_in(branch.test.range())
                    || clauses.last().is_some_and(|last| last.test.is_none())
                        && self.surely_bind_in(&branch.body)
                        && clauses
                            .iter()
                            .all(|clause| self.surely_bind_in(&clause.body))
            }
            Stmt::Match(choice) => {
                self.are_in(choice.subject.range())
                    || choice
                        .cases
                        .last()
                        .is_some_and(|last| last.guard.is_none() && last.pattern.is_irrefutable())
                        && choice.cases.iter().all(|case| {
                            self.are_in(case.pattern.range()) || self.surely_bind_in(&case.body)
                        })
            }
            Stmt::Try(attempt) => {
                let handled = attempt.handlers.iter().all(|handler| {
                    let ExceptHandler::ExceptHandler(handler) = handler;
                    self.surely_bind_in(&handler.body)
                });
                self.surely_bind_in(&attempt.finalbody)
                    || handled
                        && (self.surely_bind_in(&attempt.body)
                            || self.surely_bind_in(&attempt.orelse))
            }
            _ => self.are_in(stmt.range()),
        }
    }
}

fn statement_at(suite: &[Stmt], at: TextSize) -> Option<&Stmt> {
    let index = suite.partition_point(|stmt| stmt.end() <= at);
    suite.get(index).filter(|stmt| stmt.start() <= at)
}

fn range_of(suite: &[Stmt]) -> TextRange {
    match (suite.first(), suite.last()) {
        (Some(first), Some(last)) => first.range().cover(last.range()),
        _ => TextRange::default(),
    }
}

fn is_true(test: &Expr) -> bool {
    match test {
        Expr::BooleanLiteral(literal) => literal.value,
        Expr::NumberLiteral(literal) => literal.value.as_int().is_some_and(|one| *one == 1),
        _ => false,
    }
}
