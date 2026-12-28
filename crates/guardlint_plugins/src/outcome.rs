//! What happens after an `except` block, when it ends without raising.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use guardlint_core::ast::comparable::ComparableExpr;
use guardlint_core::ast::helpers::Truthiness;
use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_keyword, walk_stmt};
use guardlint_core::ast::{
    BoolOp, CmpOp, ExceptHandlerExceptHandler, Expr, Keyword, Stmt, StmtIf, StmtTry, UnaryOp,
};
use guardlint_core::{FileContext, Ranged, TextRange, TextSize, TokenKind};

/// How many statements to read for one handler. A flag is looked at long before that, and without a
/// limit, a file with thousands of handlers would take minutes.
const MAX_READ: usize = 1000;

/// Whether what a handler sets always leads to a raise after its `try`, as in `failed = True` there and
/// `if failed: raise` later. A raise that would come anyway, or that depends on something else too, says
/// nothing about this error: `port = 80` stays a fallback when `if port > 65535: raise` follows.
///
/// This only follows what it can follow completely, and gives up on everything else: the `try` may only be
/// inside `if` and loops, up to its function, and only the statements in [`After::follow`] may come between.
/// `names` holds what was found out about the file, for the next handler in it.
pub(crate) fn leads_to_raise<'a>(
    file: &'a FileContext,
    attempt: &'a StmtTry,
    handler: &'a ExceptHandlerExceptHandler,
    names: &'a OnceCell<OtherUses<'a>>,
) -> bool {
    let mut after = After {
        file,
        attempt,
        handler,
        names,
        scope: file.text_range(),
        known: Vec::new(),
        left: MAX_READ,
    };
    after.leave(&file.module().body) == Way::Fails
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
    file: &'a FileContext<'a>,
    attempt: &'a StmtTry,
    handler: &'a ExceptHandlerExceptHandler,
    names: &'a OnceCell<OtherUses<'a>>,
    /// The body of the function or class with the `try`, or the whole file.
    scope: TextRange,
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

    /// Leaves the statement around the `try`. In any other, such as `with` or another `try`, something may
    /// drop the raise or run in between.
    fn leave_stmt(&mut self, stmt: &'a Stmt) -> Way {
        match stmt {
            Stmt::Try(attempt)
                if attempt.range() == self.attempt.range()
                    && !attempt.is_star
                    && attempt.finalbody.is_empty() =>
            {
                self.follow_handler()
            }
            Stmt::If(branches) if self.is_in(&branches.body) => self.leave(&branches.body),
            Stmt::If(branches) => {
                let start = self.attempt.start();
                let others = &branches.elif_else_clauses;
                let index = others.partition_point(|clause| clause.end() <= start);
                let around = others.get(index);
                around.map_or(Way::Leaves, |clause| self.leave(&clause.body))
            }
            Stmt::For(each) => self.leave_loop(&each.body, &each.orelse),
            Stmt::While(each) => self.leave_loop(&each.body, &each.orelse),
            Stmt::FunctionDef(function) => self.leave_scope(&function.body),
            Stmt::ClassDef(class) => self.leave_scope(&class.body),
            _ => Way::Leaves,
        }
    }

    /// What comes after a function doesn't run after a handler in it.
    fn leave_scope(&mut self, body: &'a [Stmt]) -> Way {
        self.scope = range_of(body);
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
        // The next rounds may set something else, or leave before anything looks at it.
        let effects = self.read(body);
        self.forget_changed(&effects);
        if effects.returns || (effects.jumps && !orelse.is_empty()) {
            Way::Leaves
        } else {
            self.follow(orelse, false)
        }
    }

    fn is_in(&self, body: &[Stmt]) -> bool {
        range_of(body).contains_range(self.attempt.range())
    }

    /// Finds out what the handler sets, and how it ends.
    fn follow_handler(&mut self) -> Way {
        for stmt in &self.handler.body {
            match stmt {
                Stmt::Break(_) => return Way::Breaks,
                Stmt::Continue(_) => return Way::Continues,
                _ => {}
            }
            let effects = self.read(std::slice::from_ref(stmt));
            if effects.returns || effects.jumps {
                return Way::Leaves;
            }
            let is_sure = matches!(stmt, Stmt::Assign(_) | Stmt::AnnAssign(_));
            for (name, value) in effects.sets {
                self.known.retain(|(known, _)| *known != name);
                if let Some(value) = value.filter(|_| is_sure)
                    && !self
                        .names
                        .get_or_init(|| OtherUses::of(self.file))
                        .has(name, self.scope)
                {
                    self.known.push((name, value));
                }
            }
        }
        Way::GoesOn
    }

    /// Follows a block from its start. `is_chosen` says whether it only runs because of what the handler set.
    fn follow(&mut self, body: &'a [Stmt], is_chosen: bool) -> Way {
        for stmt in body {
            if !self.spend() {
                return Way::Leaves;
            }
            let way = match stmt {
                _ if always_raises(stmt) && is_chosen => Way::Fails,
                Stmt::Assert(assert) if self.decides(&assert.test) == Some(false) => Way::Fails,
                Stmt::Break(_) => Way::Breaks,
                Stmt::Continue(_) => Way::Continues,
                Stmt::If(branches) => self.choose(branches, is_chosen),
                Stmt::Assert(_) if !always_raises(stmt) => Way::GoesOn,
                Stmt::Expr(_)
                | Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::AugAssign(_)
                | Stmt::Delete(_)
                | Stmt::Pass(_)
                | Stmt::Import(_)
                | Stmt::ImportFrom(_)
                | Stmt::FunctionDef(_) => self.pass(std::slice::from_ref(stmt)),
                _ => Way::Leaves,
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
            if !self.spend() {
                return Way::Leaves;
            }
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

    /// Counts one more thing that was read. Says whether there was any left to read.
    fn spend(&mut self) -> bool {
        let left = self.left.checked_sub(1);
        self.left = left.unwrap_or_default();
        left.is_some()
    }

    /// Goes past statements without following what happens inside.
    fn pass(&mut self, stmts: &'a [Stmt]) -> Way {
        let effects = self.read(stmts);
        self.forget_changed(&effects);
        // A raise in here has nothing to do with what the handler set.
        if effects.returns || effects.raises || effects.jumps {
            Way::Leaves
        } else {
            Way::GoesOn
        }
    }

    fn read(&mut self, stmts: &'a [Stmt]) -> Effects<'a> {
        let mut effects = Effects {
            left: self.left,
            ..Effects::default()
        };
        effects.visit_body(stmts);
        self.left = effects.left;
        effects
    }

    fn forget_changed(&mut self, effects: &Effects) {
        self.known.retain(|(name, value)| {
            effects.sets.iter().all(|(other, theirs)| {
                name != other
                    || theirs.is_some_and(|theirs| {
                        ComparableExpr::from(*value) == ComparableExpr::from(theirs)
                    })
            })
        });
    }
}

fn range_of(body: &[Stmt]) -> TextRange {
    match (body.first(), body.last()) {
        (Some(first), Some(last)) => TextRange::new(first.start(), last.end()),
        _ => TextRange::default(),
    }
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
    raises: bool,
    /// Whether a `break` or `continue` gets out of these statements.
    jumps: bool,
    /// The names in plain assignments, each with its value if that is a constant. A name that is set in any
    /// other way is not followed at all: see [`OtherUses`].
    sets: Vec<(&'a str, Option<&'a Expr>)>,
    loops: usize,
    /// How many statements may still be read. After that, anything may happen.
    left: usize,
}

impl<'a> Effects<'a> {
    fn visit_loop(&mut self, body: &'a [Stmt], orelse: &'a [Stmt]) {
        self.loops += 1;
        self.visit_body(body);
        self.loops -= 1;
        // A `break` in here is for the loop around this one.
        self.visit_body(orelse);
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
        if let Some((targets, value)) = assigned(stmt) {
            let value = value.filter(|value| value.is_literal_expr());
            let names = targets.iter().filter_map(Expr::as_name_expr);
            self.sets
                .extend(names.map(|name| (name.id.as_str(), value)));
            return;
        }
        match stmt {
            // What these assign to is their own.
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::Return(_) => self.returns = true,
            Stmt::Raise(_) => self.raises = true,
            Stmt::Break(_) | Stmt::Continue(_) => self.jumps |= self.loops == 0,
            Stmt::For(each) => self.visit_loop(&each.body, &each.orelse),
            Stmt::While(each) => self.visit_loop(&each.body, &each.orelse),
            _ => walk_stmt(self, stmt),
        }
    }

    // No statement is inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// The targets of `a = b = value` or `a: int = value`, and the value.
fn assigned(stmt: &Stmt) -> Option<(&[Expr], Option<&Expr>)> {
    match stmt {
        Stmt::Assign(assign) => Some((&assign.targets, Some(&assign.value))),
        Stmt::AnnAssign(assign) => Some((
            std::slice::from_ref(&*assign.target),
            assign.value.as_deref(),
        )),
        _ => None,
    }
}

/// Where a file has a name for anything but to read it or for a plain assignment. That may be an `import`, a
/// `def`, a `for`, `:=` or `nonlocal`, to name a few. Whatever is not known to leave the name alone is in
/// here, so that no way to set it can be forgotten.
pub(crate) struct OtherUses<'a> {
    /// By name, with those that have more than ASCII letters under `""`. Each `yield` is there too.
    places: HashMap<&'a str, Vec<TextSize>>,
    /// `from x import *` may set any name.
    has_star_import: bool,
}

impl<'a> OtherUses<'a> {
    fn of(file: &'a FileContext) -> Self {
        let mut plain = PlainUses::default();
        plain.visit_body(&file.module().body);
        let mut places: HashMap<_, Vec<_>> = HashMap::new();
        for token in file.tokens() {
            let (kind, start) = (token.kind(), token.start());
            // `match` and `type` may be names too.
            let is_name = kind == TokenKind::Identifier || kind.is_soft_keyword();
            if is_name && !plain.places.contains(&start) {
                // Python takes some other letters for these, such as `ﬁ` for `fi`.
                let name = Some(file.text(token.range())).filter(|name| name.is_ascii());
                places
                    .entry(name.unwrap_or_default())
                    .or_default()
                    .push(start);
            } else if kind == TokenKind::Yield {
                // Whoever runs a generator may stop here, before anything looks at a flag.
                places.entry("").or_default().push(start);
            }
        }
        Self {
            places,
            has_star_import: plain.has_star_import,
        }
    }

    /// Whether there is one in a scope, or in a function in it.
    fn has(&self, name: &str, scope: TextRange) -> bool {
        let is_in = |name: &str| {
            let places = self.places.get(name).map_or(&[][..], Vec::as_slice);
            let first = places.partition_point(|place| *place < scope.start());
            places.get(first).is_some_and(|place| *place < scope.end())
        };
        self.has_star_import || is_in(name) || is_in("")
    }
}

/// Where names are read or plainly assigned to. Attributes and named arguments only look like names.
#[derive(Default)]
struct PlainUses {
    places: HashSet<TextSize>,
    has_star_import: bool,
}

impl<'a> Visitor<'a> for PlainUses {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Some((targets, _)) = assigned(stmt) {
            let names = targets.iter().filter(|target| target.is_name_expr());
            self.places.extend(names.map(Ranged::start));
        }
        if let Stmt::ImportFrom(import) = stmt {
            self.has_star_import |= import.names.iter().any(|name| name.name.as_str() == "*");
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) if name.ctx.is_load() => {
                self.places.insert(name.start());
            }
            Expr::Attribute(attribute) => {
                self.places.insert(attribute.attr.start());
            }
            _ => {}
        }
        walk_expr(self, expr);
    }

    fn visit_keyword(&mut self, keyword: &'a Keyword) {
        self.places.extend(keyword.arg.as_ref().map(Ranged::start));
        walk_keyword(self, keyword);
    }
}
