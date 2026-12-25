//! Properties that keep their value by hand.

use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{CmpOp, Expr, PythonVersion, Stmt, StmtClassDef, StmtFunctionDef};
use guardlint_core::{FileContext, Reporter, Rule};

use super::{Statements, newer, without_docstring};
use crate::last_name;

pub(super) fn rules() -> Vec<Box<dyn Rule>> {
    vec![Box::new(Statements {
        info: newer(
            PythonVersion::PY38,
            "no-manual-cached-property",
            "Bans properties that keep their value in an attribute by hand, which cached_property does.",
            "Put `@functools.cached_property` on the method, let it return the value, and remove the \
             attribute. To work it out again, use `del self.name`. Unlike this code it also keeps \
             `None`, and it can be assigned to from outside.",
            &[
                "class A:\n    def __init__(self) -> None:\n        self._x = None\n    @property\n    def x(self):\n        '''X.'''\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    _x: int | None = None\n    @property\n    def x(self) -> int:\n        if self._x is not None:\n            return self._x\n        self._x = work()\n        return self._x",
            ],
            &[
                "from functools import cached_property\nclass A:\n    @cached_property\n    def x(self): ...",
                // It is worked out again later.
                "class A:\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x\n    def reset(self):\n        self._x = None",
                // The value may be given.
                "class A:\n    def __init__(self, x=None):\n        self._x = x\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x\n    @x.setter\n    def x(self, x): ...",
                // There is no `__dict__` to keep it in.
                "class A:\n    __slots__ = ('_x',)\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    @property\n    def x(self):\n        if self._x is None:\n            raise ValueError\n        return self._x",
                "class A:\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
            ],
        ),
        check: manual_cached_properties,
    })]
}

fn manual_cached_properties(_: &FileContext, stmt: &Stmt, report: &mut Reporter) {
    let Stmt::ClassDef(class) = stmt else {
        return;
    };
    if has_slots(class) {
        return;
    }
    for function in class.body.iter().filter_map(Stmt::as_function_def_stmt) {
        if let Some(attribute) = kept_in(function)
            && !has_setter(class, &function.name)
            && !is_set_elsewhere(class, function, attribute)
        {
            report.report(
                &function.name,
                format!(
                    "`{}` keeps its value in `{attribute}` by hand",
                    function.name
                ),
            );
        }
    }
}

fn has_slots(class: &StmtClassDef) -> bool {
    let assigns = class.body.iter().any(|stmt| {
        let targets = match stmt {
            Stmt::Assign(assign) => assign.targets.as_slice(),
            Stmt::AnnAssign(assign) => std::slice::from_ref(&*assign.target),
            _ => &[],
        };
        targets.iter().any(|it| last_name(it) == Some("__slots__"))
    });
    // `@dataclass(slots=True)`
    let asks = class.decorator_list.iter().any(|decorator| {
        let call = decorator.expression.as_call_expr();
        call.is_some_and(|call| call.arguments.find_keyword("slots").is_some())
    });
    assigns || asks
}

/// `@name.setter` or `@name.deleter`.
fn has_setter(class: &StmtClassDef, name: &str) -> bool {
    let functions = class.body.iter().filter_map(Stmt::as_function_def_stmt);
    functions
        .flat_map(|function| &function.decorator_list)
        .filter_map(|decorator| decorator.expression.as_attribute_expr())
        .any(|decorator| {
            matches!(decorator.attr.as_str(), "setter" | "deleter")
                && last_name(&decorator.value) == Some(name)
        })
}

/// The attribute that a property works out once and then returns.
fn kept_in(function: &StmtFunctionDef) -> Option<&str> {
    let is_property = matches!(function.decorator_list.as_slice(),
        [only] if last_name(&only.expression) == Some("property"));
    if !is_property || function.is_async {
        return None;
    }
    let body = without_docstring(&function.body);
    let (Stmt::If(choice), Stmt::Return(last)) = (body.first()?, body.last()?) else {
        return None;
    };
    let attribute = own_attribute(last.value.as_deref()?)?;
    if !choice.elif_else_clauses.is_empty() {
        return None;
    }
    let Expr::Compare(test) = &*choice.test else {
        return None;
    };
    let ([op], [left, Expr::NoneLiteral(_)]) = (&*test.ops, &*test.operands) else {
        return None;
    };
    if own_attribute(left) != Some(attribute) {
        return None;
    }
    let works_it_out = match op {
        // if self._x is None: self._x = work()
        CmpOp::Is if body.len() == 2 => choice.body.as_slice(),
        // if self._x is not None: return self._x
        CmpOp::IsNot => {
            let [Stmt::Return(early)] = choice.body.as_slice() else {
                return None;
            };
            if own_attribute(early.value.as_deref()?) != Some(attribute) {
                return None;
            }
            &body[1..body.len() - 1]
        }
        _ => return None,
    };
    is_set_in(works_it_out, attribute, false).then_some(attribute)
}

/// `_x` in `self._x`.
fn own_attribute(expr: &Expr) -> Option<&str> {
    let attribute = expr.as_attribute_expr()?;
    let is_own = attribute.value.as_name_expr()?.id == "self";
    is_own.then_some(attribute.attr.as_str())
}

/// Whether anything but the property gives the attribute a value. `None` in `__init__` only says
/// that there is no value yet.
fn is_set_elsewhere(class: &StmtClassDef, property: &StmtFunctionDef, attribute: &str) -> bool {
    class.body.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) if function == property => false,
        Stmt::FunctionDef(function) => {
            let starts = matches!(function.name.as_str(), "__init__" | "__post_init__");
            is_set_in(&function.body, attribute, starts)
        }
        Stmt::ClassDef(_) => false,
        _ => is_set_in(std::slice::from_ref(stmt), attribute, true),
    })
}

fn is_set_in(body: &[Stmt], attribute: &str, skip_none: bool) -> bool {
    struct Finder<'n> {
        attribute: &'n str,
        skip_none: bool,
        found: bool,
    }
    impl<'a> Visitor<'a> for Finder<'_> {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            let says_nothing = match stmt {
                Stmt::Assign(assign) => assign.value.is_none_literal_expr(),
                Stmt::AnnAssign(assign) => assign
                    .value
                    .as_ref()
                    .is_none_or(|value| value.is_none_literal_expr()),
                _ => false,
            };
            if !(self.skip_none && says_nothing) {
                walk_stmt(self, stmt);
            }
        }

        fn visit_expr(&mut self, expr: &'a Expr) {
            if let Expr::Attribute(attribute) = expr {
                self.found |= !attribute.ctx.is_load() && attribute.attr.as_str() == self.attribute;
            }
            walk_expr(self, expr);
        }
    }
    let mut finder = Finder {
        attribute,
        skip_none,
        found: false,
    };
    finder.visit_body(body);
    finder.found
}
