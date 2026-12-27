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
             `None`, and it can be assigned to from outside. First check that no base class, \
             subclass or other module uses the attribute.",
            &[
                "class A:\n    def __init__(self) -> None:\n        self._x = None\n    @property\n    def x(self):\n        '''X.'''\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    _x: int | None = None\n    @property\n    def x(self) -> int:\n        if self._x is not None:\n            return self._x\n        self._x = work()\n        return self._x",
                // Another class starts its own attribute.
                "class A:\n    class B:\n        def __init__(self):\n            self._x = None\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
            ],
            &[
                "from functools import cached_property\nclass A:\n    @cached_property\n    def x(self): ...",
                // It is worked out again later.
                "class A:\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x\n    def reset(self):\n        self._x = None",
                // So it is here, by a function that `__init__` only defines.
                "class A:\n    def __init__(self, bus):\n        self._x = None\n        def reset():\n            self._x = None\n        bus.append(reset)\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    _x = None\n    if DEBUG:\n        def reset(self):\n            self._x = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                // The value may be given.
                "class A:\n    def __init__(self, x=None):\n        self._x = x\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x\n    @x.setter\n    def x(self, x): ...",
                // Something else needs to know whether there is a value.
                "class A:\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x\n    def close(self):\n        if self._x is not None:\n            self._x.close()",
                "class A:\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            with self._lock:\n                if self._x is None:\n                    self._x = work()\n        return self._x",
                "class A:\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            if self.ready:\n                self._x = work()\n        return self._x",
                "class A:\n    _x = None\n    def reset(self):\n        setattr(self, '_x', None)\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "from dataclasses import dataclass\n@dataclass\nclass A:\n    _x: int | None = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "import attrs\n@attrs.define(slots=False)\nclass A:\n    _x: int | None = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                // The base class may be given the value.
                "class A(Base):\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                // There is no `__dict__` to keep it in.
                "class A:\n    __slots__ = ('_x',)\n    def __init__(self):\n        self._x = None\n    @property\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
                "class A:\n    _x = None\n    @property\n    def x(self):\n        if self._x is None:\n            raise ValueError\n        return self._x",
                "class A:\n    _x = None\n    def x(self):\n        if self._x is None:\n            self._x = work()\n        return self._x",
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
            && starts_as_none(class, attribute)
            && !is_used_elsewhere(class, function, attribute)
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
    // With a lock or a condition around it, or a way out before it, this is more than a cache.
    let Some(Stmt::Assign(assign)) = works_it_out.last() else {
        return None;
    };
    let sets = assign
        .targets
        .iter()
        .any(|it| own_attribute(it) == Some(attribute));
    (sets && !returns(works_it_out)).then_some(attribute)
}

/// `_x` in `self._x`.
fn own_attribute(expr: &Expr) -> Option<&str> {
    let attribute = expr.as_attribute_expr()?;
    let is_own = attribute.value.as_name_expr()?.id == "self";
    is_own.then_some(attribute.attr.as_str())
}

fn is_start(function: &StmtFunctionDef) -> bool {
    matches!(function.name.as_str(), "__init__" | "__post_init__")
}

/// Whether the class itself says that there is no value yet. If not, the attribute comes from
/// somewhere else, such as a base class that may be given the value.
fn starts_as_none(class: &StmtClassDef, attribute: &str) -> bool {
    let sets_none = |stmt: &Stmt| match stmt {
        Stmt::Assign(assign) => {
            assign.value.is_none_literal_expr()
                && assign
                    .targets
                    .iter()
                    .any(|it| last_name(it) == Some(attribute))
        }
        Stmt::AnnAssign(assign) => {
            assign
                .value
                .as_ref()
                .is_some_and(|value| value.is_none_literal_expr())
                && last_name(&assign.target) == Some(attribute)
        }
        _ => false,
    };
    class.body.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) => is_start(function) && function.body.iter().any(sets_none),
        _ => sets_none(stmt),
    })
}

/// Whether anything in the class but the property uses the attribute. Then it can't go away, and
/// `cached_property` may do something else. `None` at the start only says that there is no value yet.
fn is_used_elsewhere(class: &StmtClassDef, property: &StmtFunctionDef, attribute: &str) -> bool {
    let takes_fields = class.decorator_list.iter().any(|decorator| {
        let name = decorator.expression.as_call_expr().map(|call| &*call.func);
        // `attrs.define` and its variants do the same.
        matches!(
            last_name(name.unwrap_or(&decorator.expression)),
            Some("dataclass" | "define" | "frozen" | "mutable" | "attrs" | "attributes" | "s")
        )
    });
    class.body.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) if function == property => false,
        Stmt::FunctionDef(function) => {
            function.name.as_str() == attribute
                || uses(&function.body, attribute, is_start(function))
        }
        // In a dataclass or with attrs, this is a field that can be given.
        Stmt::AnnAssign(field) if takes_fields => last_name(&field.target) == Some(attribute),
        _ => uses(std::slice::from_ref(stmt), attribute, true),
    })
}

/// Whether the code reads or sets the attribute, also by its name in a string as `setattr` does.
/// `skip_none` leaves out setting it to `None`, except in a function that may run later.
fn uses(body: &[Stmt], attribute: &str, skip_none: bool) -> bool {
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
            if self.skip_none && says_nothing {
                return;
            }
            let outer = self.skip_none;
            // What a function in here sets, it sets when it is called: that is no longer the start.
            if let Stmt::FunctionDef(function) = stmt {
                self.skip_none &= is_start(function);
            }
            walk_stmt(self, stmt);
            self.skip_none = outer;
        }

        fn visit_expr(&mut self, expr: &'a Expr) {
            self.found |= match expr {
                Expr::Attribute(attribute) => attribute.attr.as_str() == self.attribute,
                Expr::Name(name) => name.id == self.attribute,
                Expr::StringLiteral(text) => text.value.to_str() == self.attribute,
                _ => false,
            };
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

fn returns(body: &[Stmt]) -> bool {
    struct Finder(bool);
    impl<'a> Visitor<'a> for Finder {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            self.0 |= stmt.is_return_stmt();
            if !stmt.is_function_def_stmt() {
                walk_stmt(self, stmt);
            }
        }
    }
    let mut finder = Finder(false);
    finder.visit_body(body);
    finder.0
}
