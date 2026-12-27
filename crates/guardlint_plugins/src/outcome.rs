//! What happens after an `except` block, when it ends without raising.

use guardlint_core::ast::comparable::ComparableExpr;
use guardlint_core::ast::helpers::Truthiness;
use guardlint_core::ast::visitor::{
    Visitor, walk_except_handler, walk_expr, walk_pattern, walk_stmt,
};
use guardlint_core::ast::{
    BoolOp, CmpOp, ExceptHandler, ExceptHandlerExceptHandler, Expr, Identifier, Pattern, Stmt,
    StmtIf, StmtTry, UnaryOp,
};
use guardlint_core::{Ranged, TextRange};

/// How many statements to read for one handler. A flag is looked at long before that, and without a
/// limit, a file with thousands of handlers would take minutes.
const MAX_READ: usize = 1000;

/// Whether what a handler sets always leads to a raise after its `try`, as in `failed = True` there and
/// `if failed: raise` later. A raise that would come anyway, or that depends on something else too, says
/// nothing about this error: `port = 80` stays a fallback when `if port > 65535: raise` follows.
pub(crate) fn leads_to_raise(
    module: &[Stmt],
    attempt: &StmtTry,
    handler: &ExceptHandlerExceptHandler,
) -> bool {
    let mut after = After {
        attempt,
        handler,
        known: Vec::new(),
        left: MAX_READ,
    };
    after.leave(module) == Way::Fails
}

/// Whether a statement can do nothing but raise. `assert False` counts, as people write it for `raise`.
pub(crate) fn always_raises(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Raise(_) => true,
        Stmt::Assert(assert) => holds(&assert.test, &[]) == Some(false),
        _ => false,
    }
}

/// How a block ends.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// It raises because of what the handler set.
    Fails,
    /// It may return, or raises whatever the handler set.
    Leaves,
    Breaks,
    Continues,
    /// It reaches its last line.
    GoesOn,
}

struct After<'a> {
    attempt: &'a StmtTry,
    handler: &'a ExceptHandlerExceptHandler,
    /// The names that the handler set to a constant, as far as nothing changed them since.
    known: Vec<(&'a str, &'a Expr)>,
    /// How many statements may still be read.
    left: usize,
}

impl<'a> After<'a> {
    /// Follows the code from the handler to the end of a block with the `try` somewhere in it.
    fn leave(&mut self, body: &'a [Stmt]) -> Way {
        let index = body.partition_point(|stmt| stmt.end() <= self.attempt.start());
        let Some(stmt) = body.get(index) else {
            return Way::Leaves;
        };
        match self.leave_stmt(stmt) {
            // Without a constant from the handler, nothing after it can depend on the error.
            Way::GoesOn if self.known.is_empty() => Way::Leaves,
            Way::GoesOn => self.follow(&body[index + 1..], false),
            way => way,
        }
    }

    fn leave_stmt(&mut self, stmt: &'a Stmt) -> Way {
        match stmt {
            Stmt::Try(attempt) if attempt.range() == self.attempt.range() => {
                let way = self.follow_handler();
                self.finish(way, &attempt.finalbody)
            }
            Stmt::Try(attempt) => {
                if self.is_in(&attempt.finalbody) {
                    return self.leave(&attempt.finalbody);
                }
                let way = if self.is_in(&attempt.body) {
                    match self.leave(&attempt.body) {
                        Way::GoesOn => self.follow(&attempt.orelse, false),
                        way => way,
                    }
                } else if self.is_in(&attempt.orelse) {
                    self.leave(&attempt.orelse)
                } else {
                    let mut handlers = crate::exceptions::handlers_of(attempt);
                    let around = handlers.find(|each| self.is_in(&each.body));
                    around.map_or(Way::Leaves, |each| self.leave(&each.body))
                };
                self.finish(way, &attempt.finalbody)
            }
            Stmt::If(branches) => {
                let others = branches.elif_else_clauses.iter();
                let mut bodies =
                    std::iter::once(&branches.body).chain(others.map(|clause| &clause.body));
                let around = bodies.find(|body| self.is_in(body));
                around.map_or(Way::Leaves, |body| self.leave(body))
            }
            Stmt::Match(choice) => {
                let around = choice.cases.iter().find(|case| self.is_in(&case.body));
                around.map_or(Way::Leaves, |case| self.leave(&case.body))
            }
            Stmt::With(block) => self.leave(&block.body),
            Stmt::For(each) => self.leave_loop(&each.body, &each.orelse),
            Stmt::While(each) => self.leave_loop(&each.body, &each.orelse),
            // What comes after these doesn't run after the handler.
            Stmt::FunctionDef(function) => self.leave_scope(&function.body),
            Stmt::ClassDef(class) => self.leave_scope(&class.body),
            _ => Way::Leaves,
        }
    }

    fn leave_scope(&mut self, body: &'a [Stmt]) -> Way {
        match self.leave(body) {
            Way::Fails => Way::Fails,
            _ => Way::Leaves,
        }
    }

    fn leave_loop(&mut self, body: &'a [Stmt], orelse: &'a [Stmt]) -> Way {
        if !self.is_in(body) {
            return self.leave(orelse);
        }
        match self.leave(body) {
            Way::Breaks => return Way::GoesOn,
            Way::GoesOn | Way::Continues => {}
            way => return way,
        }
        // The next rounds may set something else, or return before anything looks at it. When the
        // `try` itself returns, it worked at last.
        let effects = self.read(body, Some(self.attempt.range()));
        self.forget_changed(&effects);
        if effects.returns {
            Way::Leaves
        } else if effects.jumps {
            self.pass(orelse)
        } else {
            self.follow(orelse, false)
        }
    }

    /// `finally` runs however the block before it ends.
    fn finish(&mut self, way: Way, finalbody: &'a [Stmt]) -> Way {
        if matches!(way, Way::Fails | Way::Leaves) {
            return way;
        }
        match self.follow(finalbody, false) {
            Way::GoesOn => way,
            other => other,
        }
    }

    fn is_in(&self, body: &[Stmt]) -> bool {
        let (Some(first), Some(last)) = (body.first(), body.last()) else {
            return false;
        };
        TextRange::new(first.start(), last.end()).contains_range(self.attempt.range())
    }

    /// Finds out what the handler sets, and how it ends.
    fn follow_handler(&mut self) -> Way {
        for stmt in &self.handler.body {
            match stmt {
                Stmt::Break(_) => return Way::Breaks,
                Stmt::Continue(_) => return Way::Continues,
                _ => {}
            }
            let effects = self.read(std::slice::from_ref(stmt), None);
            if effects.returns || effects.jumps {
                return Way::Leaves;
            }
            let is_sure = matches!(stmt, Stmt::Assign(_) | Stmt::AnnAssign(_));
            for (name, value) in effects.sets {
                self.known.retain(|(known, _)| *known != name);
                let value = value.filter(|_| is_sure);
                self.known.extend(value.map(|value| (name, value)));
            }
        }
        Way::GoesOn
    }

    /// Follows a block from its start. `is_chosen` says whether it only runs because of what the handler set.
    fn follow(&mut self, body: &'a [Stmt], is_chosen: bool) -> Way {
        for stmt in body {
            let way = match stmt {
                _ if always_raises(stmt) && is_chosen => Way::Fails,
                _ if always_raises(stmt) => Way::Leaves,
                Stmt::Assert(assert) if self.decides(&assert.test) == Some(false) => Way::Fails,
                Stmt::Break(_) => Way::Breaks,
                Stmt::Continue(_) => Way::Continues,
                Stmt::If(branches) => self.choose(branches, is_chosen),
                _ => self.pass(std::slice::from_ref(stmt)),
            };
            if way != Way::GoesOn {
                return way;
            }
        }
        Way::GoesOn
    }

    /// Follows the branch of an `if` that what the handler set leads to.
    fn choose(&mut self, branches: &'a StmtIf, is_chosen: bool) -> Way {
        let first = std::iter::once((Some(&*branches.test), &branches.body));
        let others = branches.elif_else_clauses.iter();
        let others = others.map(|clause| (clause.test.as_ref(), &clause.body));
        // Whether nothing but a flag of the handler leads to an `else`.
        let mut is_flag = true;
        let mut is_sure = true;
        for (test, body) in first.chain(others) {
            let result = test.map_or(Some(true), |test| holds(test, &self.known));
            if result == Some(false) {
                is_flag &= test.is_some_and(|test| self.is_flag(test));
                continue;
            }
            if is_sure && result == Some(true) {
                let depends = test.map_or(is_flag, |test| self.decides(test).is_some());
                return self.follow(body, is_chosen || depends);
            }
            is_sure = false;
            if self.pass(body) == Way::Leaves {
                return Way::Leaves;
            }
            if result == Some(true) {
                break;
            }
        }
        Way::GoesOn
    }

    /// Whether a condition is true because of what the handler set, or `None` when something else decides.
    fn decides(&self, test: &Expr) -> Option<bool> {
        holds(test, &self.known).filter(|_| holds(test, &[]).is_none())
    }

    /// Whether this only asks for a flag, as `not failed` and `x is None` do. `mode == "quit"` doesn't:
    /// its `else` is where the work is done with any other mode.
    fn is_flag(&self, test: &Expr) -> bool {
        let name = match test {
            Expr::UnaryOp(not) if not.op == UnaryOp::Not => return self.is_flag(&not.operand),
            Expr::Compare(compare) => match &*compare.operands {
                [left, right] if right.is_none_literal_expr() => left,
                _ => return false,
            },
            _ => test,
        };
        name.is_name_expr()
            && constant(name, &self.known).is_some_and(|value| {
                value.is_none_literal_expr() || value.is_boolean_literal_expr()
            })
    }

    /// Goes past statements without following what happens inside.
    fn pass(&mut self, stmts: &'a [Stmt]) -> Way {
        let effects = self.read(stmts, None);
        self.forget_changed(&effects);
        if effects.returns || effects.jumps {
            Way::Leaves
        } else {
            Way::GoesOn
        }
    }

    fn read(&mut self, stmts: &'a [Stmt], attempt: Option<TextRange>) -> Effects<'a> {
        let mut effects = Effects {
            attempt,
            left: self.left,
            ..Effects::default()
        };
        effects.visit_body(stmts);
        self.left = effects.left;
        effects
    }

    fn forget_changed(&mut self, effects: &Effects) {
        self.known.retain(|one| {
            let mut sets = effects.sets.iter();
            sets.all(|(name, value)| {
                *name != one.0 || value.is_some_and(|value| is_same(one, &(name, value)))
            })
        });
    }
}

fn is_same(one: &(&str, &Expr), other: &(&str, &Expr)) -> bool {
    one.0 == other.0 && ComparableExpr::from(one.1) == ComparableExpr::from(other.1)
}

/// Whether a condition is true, or `None` when that is not clear.
fn holds(test: &Expr, known: &[(&str, &Expr)]) -> Option<bool> {
    match test {
        Expr::UnaryOp(not) if not.op == UnaryOp::Not => Some(!holds(&not.operand, known)?),
        Expr::BoolOp(joined) => {
            // One such part decides it, whatever the others are.
            let decides = joined.op == BoolOp::Or;
            let mut result = Some(!decides);
            for part in &joined.values {
                match holds(part, known) {
                    Some(value) if value == decides => return Some(value),
                    Some(_) => {}
                    None => result = None,
                }
            }
            result
        }
        Expr::Compare(compare) => {
            let ([op], [left, right]) = (&*compare.ops, &*compare.operands) else {
                return None;
            };
            let left = constant(left, known)?;
            let right = constant(right, known)?;
            match op {
                CmpOp::Is | CmpOp::Eq => are_equal(left, right),
                CmpOp::IsNot | CmpOp::NotEq => Some(!are_equal(left, right)?),
                _ => None,
            }
        }
        _ => Truthiness::from_expr(constant(test, known)?, |_| false).into_bool(),
    }
}

/// The constant that this is, or that it holds.
fn constant<'e>(expr: &'e Expr, known: &[(&str, &'e Expr)]) -> Option<&'e Expr> {
    match expr {
        Expr::Name(name) => {
            let (_, value) = known.iter().find(|(known, _)| *known == name.id.as_str())?;
            Some(value)
        }
        _ => expr.is_literal_expr().then_some(expr),
    }
}

/// Numbers may equal another in ways that this doesn't work out, such as `1 == True`.
fn are_equal(left: &Expr, right: &Expr) -> Option<bool> {
    if left.is_none_literal_expr() || right.is_none_literal_expr() {
        return Some(left.is_none_literal_expr() && right.is_none_literal_expr());
    }
    let is_plain = |expr: &Expr| expr.is_boolean_literal_expr() || expr.is_string_literal_expr();
    (is_plain(left) && is_plain(right))
        .then(|| ComparableExpr::from(left) == ComparableExpr::from(right))
}

/// What statements may do, wherever it is in them.
#[derive(Default)]
struct Effects<'a> {
    returns: bool,
    /// Whether a `break` or `continue` gets out of these statements.
    jumps: bool,
    /// The names that they set, each with its value if that is a constant.
    sets: Vec<(&'a str, Option<&'a Expr>)>,
    /// What functions in them declare as `nonlocal` or `global`.
    shared: Vec<&'a str>,
    loops: usize,
    /// How many statements may still be read. After that, anything may happen.
    left: usize,
    /// A `try` whose own ways out don't count.
    attempt: Option<TextRange>,
}

impl<'a> Effects<'a> {
    fn visit_loop(&mut self, body: &'a [Stmt], orelse: &'a [Stmt]) {
        self.loops += 1;
        self.visit_body(body);
        self.loops -= 1;
        // A `break` in here is for the loop around this one.
        self.visit_body(orelse);
    }

    fn set(&mut self, target: &'a Expr, value: &'a Expr) {
        match target {
            Expr::Name(name) => {
                let value = value.is_literal_expr().then_some(value);
                self.sets.push((name.id.as_str(), value));
            }
            _ => self.visit_expr(target),
        }
    }
}

impl<'a> Visitor<'a> for Effects<'a> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        for stmt in body {
            if self.left == 0 {
                self.returns = true;
                return;
            }
            self.left -= 1;
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            // It may be called later, and then it sets only what it declares as `nonlocal` or `global`.
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {
                let (returns, jumps) = (self.returns, self.jumps);
                let known = self.sets.len();
                walk_stmt(self, stmt);
                self.sets.truncate(known);
                self.sets
                    .extend(self.shared.iter().map(|name| (*name, None)));
                (self.returns, self.jumps) = (returns || self.left == 0, jumps);
            }
            Stmt::Nonlocal(shared) => self
                .shared
                .extend(shared.names.iter().map(Identifier::as_str)),
            Stmt::Global(shared) => self
                .shared
                .extend(shared.names.iter().map(Identifier::as_str)),
            Stmt::Return(_) => self.returns = true,
            Stmt::Break(_) | Stmt::Continue(_) => self.jumps |= self.loops == 0,
            Stmt::Assign(assign) => {
                self.visit_expr(&assign.value);
                for target in &assign.targets {
                    self.set(target, &assign.value);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.visit_expr(value);
                    self.set(&assign.target, value);
                }
            }
            Stmt::For(each) => {
                self.visit_expr(&each.iter);
                self.visit_expr(&each.target);
                self.visit_loop(&each.body, &each.orelse);
            }
            Stmt::While(each) => {
                self.visit_expr(&each.test);
                self.visit_loop(&each.body, &each.orelse);
            }
            Stmt::Try(attempt) if self.attempt == Some(attempt.range()) => {
                let (returns, jumps) = (self.returns, self.jumps);
                walk_stmt(self, stmt);
                (self.returns, self.jumps) = (returns || self.left == 0, jumps);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Name(name) = expr
            && !name.ctx.is_load()
        {
            self.sets.push((name.id.as_str(), None));
        }
        walk_expr(self, expr);
    }

    fn visit_pattern(&mut self, pattern: &'a Pattern) {
        let name = match pattern {
            Pattern::MatchAs(found) => found.name.as_ref(),
            Pattern::MatchStar(found) => found.name.as_ref(),
            Pattern::MatchMapping(found) => found.rest(),
            _ => None,
        };
        self.sets.extend(name.map(|name| (name.as_str(), None)));
        walk_pattern(self, pattern);
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        let ExceptHandler::ExceptHandler(inner) = handler;
        self.sets
            .extend(inner.name.as_ref().map(|name| (name.as_str(), None)));
        walk_except_handler(self, handler);
    }
}
