//! The methods that Python calls for an operator, such as `__mod__` for `%`.

use crate::ast::{CmpOp, Expr, ExprContext, Operator, Stmt, UnaryOp};

/// A method that some code calls without its name, and on what.
pub(crate) struct Called<'a> {
    pub object: &'a Expr,
    pub method: &'static str,
}

/// What Python calls for this expression, not counting the expressions inside it.
pub(crate) fn in_expr(expr: &Expr) -> Vec<Called<'_>> {
    let called = |object, method| Called { object, method };
    match expr {
        Expr::BinOp(binary) => vec![called(&*binary.left, binary_method(binary.op))],
        Expr::UnaryOp(unary) => match unary.op {
            UnaryOp::Invert => vec![called(&*unary.operand, "__invert__")],
            UnaryOp::UAdd => vec![called(&*unary.operand, "__pos__")],
            UnaryOp::USub => vec![called(&*unary.operand, "__neg__")],
            UnaryOp::Not => Vec::new(),
        },
        Expr::Compare(compare) => {
            let pairs = compare.operands.iter().zip(compare.operands.iter().skip(1));
            pairs
                .zip(&compare.ops)
                .filter_map(|((left, right), op)| {
                    Some(match op {
                        CmpOp::Eq => called(left, "__eq__"),
                        CmpOp::NotEq => called(left, "__ne__"),
                        CmpOp::Lt => called(left, "__lt__"),
                        CmpOp::LtE => called(left, "__le__"),
                        CmpOp::Gt => called(left, "__gt__"),
                        CmpOp::GtE => called(left, "__ge__"),
                        CmpOp::In | CmpOp::NotIn => called(right, "__contains__"),
                        CmpOp::Is | CmpOp::IsNot => return None,
                    })
                })
                .collect()
        }
        Expr::Subscript(subscript) => {
            let method = match subscript.ctx {
                ExprContext::Store => "__setitem__",
                ExprContext::Del => "__delitem__",
                ExprContext::Load | ExprContext::Invalid => "__getitem__",
            };
            vec![called(&*subscript.value, method)]
        }
        _ => Vec::new(),
    }
}

/// What Python calls for the first line of this statement, apart from what is in its expressions.
pub(crate) fn in_stmt(stmt: &Stmt) -> Vec<Called<'_>> {
    let Stmt::With(with) = stmt else {
        return Vec::new();
    };
    let methods = if with.is_async {
        ["__aenter__", "__aexit__"]
    } else {
        ["__enter__", "__exit__"]
    };
    with.items
        .iter()
        .flat_map(|item| {
            methods.map(|method| Called {
                object: &item.context_expr,
                method,
            })
        })
        .collect()
}

pub(crate) fn binary_method(operator: Operator) -> &'static str {
    match operator {
        Operator::Add => "__add__",
        Operator::Sub => "__sub__",
        Operator::Mult => "__mul__",
        Operator::MatMult => "__matmul__",
        Operator::Div => "__truediv__",
        Operator::Mod => "__mod__",
        Operator::Pow => "__pow__",
        Operator::LShift => "__lshift__",
        Operator::RShift => "__rshift__",
        Operator::BitOr => "__or__",
        Operator::BitXor => "__xor__",
        Operator::BitAnd => "__and__",
        Operator::FloorDiv => "__floordiv__",
    }
}

/// The method for `a += b` and the like, which Python tries before that of `a + b`.
pub(crate) fn in_place_method(operator: Operator) -> &'static str {
    match operator {
        Operator::Add => "__iadd__",
        Operator::Sub => "__isub__",
        Operator::Mult => "__imul__",
        Operator::MatMult => "__imatmul__",
        Operator::Div => "__itruediv__",
        Operator::Mod => "__imod__",
        Operator::Pow => "__ipow__",
        Operator::LShift => "__ilshift__",
        Operator::RShift => "__irshift__",
        Operator::BitOr => "__ior__",
        Operator::BitXor => "__ixor__",
        Operator::BitAnd => "__iand__",
        Operator::FloorDiv => "__ifloordiv__",
    }
}

/// Methods that Python also calls for code that guardlint does not look at, with an example of it.
const UNSEEN: [(&str, &str); 45] = [
    ("__call__", "x()"),
    ("__iter__", "for item in x"),
    ("__next__", "next(x)"),
    ("__aiter__", "async for item in x"),
    ("__anext__", "anext(x)"),
    ("__await__", "await x"),
    ("__len__", "len(x)"),
    ("__bool__", "if x"),
    ("__hash__", "hash(x)"),
    ("__str__", "str(x)"),
    ("__repr__", "repr(x)"),
    ("__format__", "f\"{x}\""),
    ("__bytes__", "bytes(x)"),
    ("__int__", "int(x)"),
    ("__float__", "float(x)"),
    ("__complex__", "complex(x)"),
    ("__index__", "items[x]"),
    ("__abs__", "abs(x)"),
    ("__round__", "round(x)"),
    ("__reversed__", "reversed(x)"),
    ("__divmod__", "divmod(x, 2)"),
    ("__radd__", "1 + x"),
    ("__rsub__", "1 - x"),
    ("__rmul__", "2 * x"),
    ("__rtruediv__", "1 / x"),
    ("__rmod__", "7 % x"),
    ("__ror__", "other | x"),
    ("__rmatmul__", "other @ x"),
    ("__rfloordiv__", "7 // x"),
    ("__rdivmod__", "divmod(7, x)"),
    ("__rpow__", "2 ** x"),
    ("__rlshift__", "1 << x"),
    ("__rrshift__", "1 >> x"),
    ("__rand__", "other & x"),
    ("__rxor__", "other ^ x"),
    ("__fspath__", "open(x)"),
    ("__getattr__", "x.name"),
    ("__getattribute__", "x.name"),
    ("__missing__", "x[\"key\"]"),
    ("__new__", "X()"),
    ("__init__", "X()"),
    ("__del__", "del x"),
    ("__instancecheck__", "isinstance(x, X)"),
    ("__get__", "x.name"),
    ("__set__", "x.name = 1"),
];

/// Code that calls this method without its name, when guardlint does not see that.
pub(crate) fn unseen(method: &str) -> Option<&'static str> {
    let found = UNSEEN.iter().find(|(name, _)| *name == method);
    found.map(|(_, example)| *example)
}
