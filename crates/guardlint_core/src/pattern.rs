//! Code patterns: a snippet of Python with blanks in it.
//!
//! `$X` stands for one expression, statement or name, and `$$$X` for any number of them.
//! A blank used twice must hold the same text both times, except `$_` and `$$$_`.
//!
//! Both the pattern and the file become plain trees of nodes, which are then compared.

use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;
use ruff_python_ast::NodeKind;
use ruff_python_ast::visitor::source_order::{SourceOrderVisitor, TraversalSignal};

use crate::ast::{AnyNodeRef, ModModule, Stmt};
use crate::context::FileContext;
use crate::{Ranged, TextRange};

const ONE: &str = "__guardlint_one_";
const MANY: &str = "__guardlint_many_";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Node(NodeKind),
    /// The statements inside something, so that a loop's body and its `else` stay apart.
    Block,
}

#[derive(Debug, Clone)]
pub(crate) struct Tree {
    kind: Kind,
    /// What the children do not show: a name, an operator, a constant.
    detail: String,
    range: TextRange,
    children: Vec<Tree>,
}

impl Tree {
    pub fn of_module(module: &ModModule, source: &str) -> Self {
        let mut builder = Builder {
            source,
            stack: vec![Self {
                kind: Kind::Block,
                detail: String::new(),
                range: module.range(),
                children: Vec::new(),
            }],
        };
        builder.visit_statements(&module.body);
        builder.stack.pop().expect("the root is never popped")
    }
}

struct Builder<'s> {
    source: &'s str,
    stack: Vec<Tree>,
}

impl Builder<'_> {
    fn visit_statements(&mut self, body: &[Stmt]) {
        for stmt in body {
            self.visit_stmt(stmt);
        }
    }

    fn close(&mut self) {
        let done = self.stack.pop().expect("every close follows an open");
        self.stack
            .last_mut()
            .expect("the root is never popped")
            .children
            .push(done);
    }
}

impl<'a> SourceOrderVisitor<'a> for Builder<'_> {
    fn enter_node(&mut self, node: AnyNodeRef<'a>) -> TraversalSignal {
        self.stack.push(Tree {
            kind: Kind::Node(node.kind()),
            detail: detail(node, self.source),
            range: node.range(),
            children: Vec::new(),
        });
        // Strings written in parts, as in `"a" "b"`, are one value.
        if node.is_expr_string_literal() || node.is_expr_bytes_literal() {
            return TraversalSignal::Skip;
        }
        TraversalSignal::Traverse
    }

    fn leave_node(&mut self, _: AnyNodeRef<'a>) {
        self.close();
    }

    fn visit_body(&mut self, body: &'a [Stmt]) {
        let range = match (body.first(), body.last()) {
            (Some(first), Some(last)) => TextRange::new(first.start(), last.end()),
            _ => TextRange::default(),
        };
        self.stack.push(Tree {
            kind: Kind::Block,
            detail: String::new(),
            range,
            children: Vec::new(),
        });
        self.visit_statements(body);
        self.close();
    }
}

fn detail(node: AnyNodeRef, source: &str) -> String {
    match node {
        AnyNodeRef::ExprName(name) => name.id.to_string(),
        AnyNodeRef::Identifier(name) => name.to_string(),
        AnyNodeRef::ExprStringLiteral(text) => text.value.to_str().to_string(),
        // By value, so that `1_000` is `1000`.
        AnyNodeRef::ExprBytesLiteral(text) => text
            .value
            .bytes()
            .collect::<Vec<_>>()
            .escape_ascii()
            .to_string(),
        AnyNodeRef::ExprNumberLiteral(number) => format!("{:?}", number.value),
        AnyNodeRef::ExprBooleanLiteral(_) | AnyNodeRef::InterpolatedStringLiteralElement(_) => {
            source[node.range()].to_string()
        }
        AnyNodeRef::ExprBinOp(op) => op.op.to_string(),
        AnyNodeRef::ExprUnaryOp(op) => op.op.to_string(),
        AnyNodeRef::ExprBoolOp(op) => op.op.to_string(),
        AnyNodeRef::StmtAugAssign(op) => op.op.to_string(),
        AnyNodeRef::ExprCompare(compare) => compare
            .ops
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(","),
        AnyNodeRef::ExprSlice(slice) => format!(
            "{}{}{}",
            u8::from(slice.lower.is_some()),
            u8::from(slice.upper.is_some()),
            u8::from(slice.step.is_some())
        ),
        AnyNodeRef::StmtFunctionDef(function) => marker(function.is_async),
        AnyNodeRef::StmtFor(stmt) => marker(stmt.is_async),
        AnyNodeRef::StmtWith(stmt) => marker(stmt.is_async),
        AnyNodeRef::Comprehension(part) => marker(part.is_async),
        AnyNodeRef::StmtTry(stmt) => marker(stmt.is_star),
        AnyNodeRef::StmtImportFrom(import) => import.level.to_string(),
        AnyNodeRef::ExprFString(_) | AnyNodeRef::ExprTString(_) => String::new(),
        _ => String::new(),
    }
}

fn marker(set: bool) -> String {
    if set { "*".to_string() } else { String::new() }
}

/// Where a pattern matched, and what each blank held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub range: TextRange,
    pub blanks: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    tree: Tree,
}

impl Pattern {
    pub fn parse(text: &str) -> Result<Self> {
        let blank = Regex::new(r"\$\$\$([A-Z_][A-Z0-9_]*)|\$([A-Z_][A-Z0-9_]*)")
            .expect("the pattern is valid");
        let source = blank.replace_all(text.trim(), |found: &regex::Captures| {
            match (found.get(1), found.get(2)) {
                (Some(many), _) => format!("{MANY}{}", many.as_str()),
                (_, Some(one)) => format!("{ONE}{}", one.as_str()),
                _ => unreachable!("one of the two groups always matches"),
            }
        });
        let module = match ruff_python_parser::parse_module(&source) {
            Ok(parsed) => parsed.into_syntax(),
            Err(error) => bail!("the pattern is not valid Python: {error}"),
        };
        let mut root = Tree::of_module(&module, &source);
        refuse_unusable_blanks(&root)?;
        if root.children.len() != 1 {
            bail!("a pattern must be exactly one statement or expression");
        }
        let mut tree = root.children.remove(0);
        if tree.kind == Kind::Node(NodeKind::StmtExpr) {
            tree = tree.children.remove(0);
        }
        if blank_of(&tree).is_some() {
            bail!("a pattern needs more than a blank");
        }
        Ok(Self { tree })
    }

    /// Finds every match in a file, outermost first.
    pub fn find(&self, file: &FileContext) -> Vec<Match> {
        let mut found = Vec::new();
        let mut waiting = vec![file.tree()];
        while let Some(node) = waiting.pop() {
            if node.kind == self.tree.kind {
                let mut blanks = Blanks::new(file.source());
                if same(&self.tree, node, &mut blanks) {
                    let mut held: Vec<_> = blanks
                        .held
                        .into_iter()
                        .map(|(name, text)| (name, text.join(", ")))
                        .collect();
                    held.sort();
                    found.push(Match {
                        range: node.range,
                        blanks: held,
                    });
                }
            }
            waiting.extend(node.children.iter().rev());
        }
        found
    }
}

/// A blank inside a string, or joined to other letters, would silently never match.
fn refuse_unusable_blanks(tree: &Tree) -> Result<()> {
    if blank_of(tree).is_none() && (tree.detail.contains(ONE) || tree.detail.contains(MANY)) {
        bail!(
            "a blank must stand for a whole name, expression or statement. It can't be part of a \
             name or of the text in a string: use a [[text]] rule for that"
        );
    }
    tree.children.iter().try_for_each(refuse_unusable_blanks)
}

#[derive(Clone)]
struct Blanks<'s> {
    source: &'s str,
    /// The text of each thing in a blank. `$$$X` can hold several, or none.
    held: HashMap<String, Vec<&'s str>>,
}

impl<'s> Blanks<'s> {
    fn new(source: &'s str) -> Self {
        Self {
            source,
            held: HashMap::new(),
        }
    }

    fn hold(&mut self, name: &str, nodes: &[&Tree]) -> bool {
        if name == "_" {
            return true;
        }
        let texts: Vec<&str> = nodes.iter().map(|node| &self.source[node.range]).collect();
        match self.held.get(name) {
            Some(before) => *before == texts,
            None => {
                self.held.insert(name.to_string(), texts);
                true
            }
        }
    }
}

enum Blank<'t> {
    One(&'t str),
    Many(&'t str),
}

/// A blank may be wrapped: as a statement, an argument or a parameter it has a node around it.
fn blank_of(tree: &Tree) -> Option<Blank<'_>> {
    match tree.kind {
        Kind::Node(NodeKind::ExprName | NodeKind::Identifier) => tree
            .detail
            .strip_prefix(ONE)
            .map(Blank::One)
            .or_else(|| tree.detail.strip_prefix(MANY).map(Blank::Many)),
        Kind::Node(
            NodeKind::StmtExpr
            | NodeKind::Parameter
            | NodeKind::ParameterWithDefault
            | NodeKind::PatternMatchAs
            | NodeKind::Alias,
        ) if tree.children.len() == 1 => blank_of(&tree.children[0]),
        _ => None,
    }
}

/// Stands for the arguments or parameters of code that has none, such as `lambda: 1`.
static NONE_GIVEN: LazyLock<[Tree; 2]> = LazyLock::new(|| {
    [NodeKind::Arguments, NodeKind::Parameters].map(|kind| Tree {
        kind: Kind::Node(kind),
        detail: String::new(),
        range: TextRange::default(),
        children: Vec::new(),
    })
});

fn same<'s>(pattern: &Tree, node: &Tree, blanks: &mut Blanks<'s>) -> bool {
    if let Some(Blank::One(name)) = blank_of(pattern) {
        return can_fill(pattern, node) && blanks.hold(name, &[node]);
    }
    if pattern.kind != node.kind {
        return false;
    }
    let patterns: Vec<&Tree> = pattern.children.iter().collect();
    let nodes: Vec<&Tree> = node.children.iter().collect();
    match pattern.kind {
        Kind::Node(NodeKind::Arguments) => same_arguments(&patterns, &nodes, blanks),
        Kind::Node(NodeKind::StmtFunctionDef | NodeKind::StmtClassDef | NodeKind::ExprLambda) => {
            // What the pattern leaves out may be anything: decorators, bases, a return type, or
            // `async`. Otherwise a pattern about every function would need many versions.
            let is_lambda = pattern.kind == Kind::Node(NodeKind::ExprLambda);
            (pattern.detail.is_empty() || pattern.detail == node.detail)
                && same_list(&patterns, &mentioned(&patterns, &nodes, is_lambda), blanks)
        }
        _ => pattern.detail == node.detail && same_list(&patterns, &nodes, blanks),
    }
}

/// The parts of a definition that the pattern says something about.
fn mentioned<'t>(patterns: &[&Tree], nodes: &[&'t Tree], is_lambda: bool) -> Vec<&'t Tree> {
    // The only expression among the parts of a function or class is the return type.
    let part = |tree: &Tree| match tree.kind {
        Kind::Node(
            kind @ (NodeKind::Decorator
            | NodeKind::Identifier
            | NodeKind::TypeParams
            | NodeKind::Arguments
            | NodeKind::Parameters),
        ) => Some(kind),
        Kind::Block => None,
        Kind::Node(_) => Some(NodeKind::ExprName),
    };
    let mut kept: Vec<&Tree> = nodes
        .iter()
        .copied()
        .filter(|node| {
            // `lambda: $X` says that there are no parameters.
            is_lambda || patterns.iter().any(|pattern| part(pattern) == part(node))
        })
        .collect();
    for (at, pattern) in patterns.iter().enumerate() {
        if let Some(none) = NONE_GIVEN.iter().find(|none| none.kind == pattern.kind)
            && !kept.iter().any(|node| node.kind == pattern.kind)
        {
            kept.insert(at.min(kept.len()), none);
        }
    }
    kept
}

/// Arguments given by name mean the same in any order, so each is looked for anywhere. What is
/// left has to match in order, where `$$$X` takes positional and named arguments alike.
fn same_arguments<'s>(patterns: &[&Tree], nodes: &[&Tree], blanks: &mut Blanks<'s>) -> bool {
    let named = |tree: &Tree| {
        tree.kind == Kind::Node(NodeKind::Keyword)
            && tree
                .children
                .first()
                .is_some_and(|name| name.kind == Kind::Node(NodeKind::Identifier))
    };
    let Some(at) = patterns.iter().position(|pattern| named(pattern)) else {
        return same_list(patterns, nodes, blanks);
    };
    let rest = [&patterns[..at], &patterns[at + 1..]].concat();
    for (index, node) in nodes.iter().enumerate().filter(|(_, node)| named(node)) {
        let mut attempt = blanks.clone();
        let others = [&nodes[..index], &nodes[index + 1..]].concat();
        if same(patterns[at], node, &mut attempt) && same_arguments(&rest, &others, &mut attempt) {
            *blanks = attempt;
            return true;
        }
    }
    false
}

/// A blank in the place of a statement holds a statement, and one in the place of an
/// expression holds an expression. Anything else would match across the grammar.
fn can_fill(pattern: &Tree, node: &Tree) -> bool {
    let Kind::Node(kind) = node.kind else {
        return false;
    };
    let is_statement = |kind: NodeKind| format!("{kind:?}").starts_with("Stmt");
    let is_expression = |kind: NodeKind| format!("{kind:?}").starts_with("Expr");
    match pattern.kind {
        Kind::Node(NodeKind::StmtExpr) => is_statement(kind),
        Kind::Node(NodeKind::ExprName) => is_expression(kind) || kind == NodeKind::Keyword,
        Kind::Node(NodeKind::Parameter | NodeKind::ParameterWithDefault) => {
            matches!(kind, NodeKind::Parameter | NodeKind::ParameterWithDefault)
        }
        Kind::Node(NodeKind::PatternMatchAs) => format!("{kind:?}").starts_with("PatternMatch"),
        pattern => pattern == node.kind,
    }
}

fn same_list<'s>(patterns: &[&Tree], nodes: &[&Tree], blanks: &mut Blanks<'s>) -> bool {
    let Some((first, rest)) = patterns.split_first() else {
        return nodes.is_empty();
    };
    if let Some(Blank::Many(name)) = blank_of(first) {
        for count in 0..=nodes.len() {
            if count > 0 && !can_fill(first, nodes[count - 1]) {
                return false;
            }
            let mut attempt = blanks.clone();
            if attempt.hold(name, &nodes[..count]) && same_list(rest, &nodes[count..], &mut attempt)
            {
                *blanks = attempt;
                return true;
            }
        }
        return false;
    }
    let Some((node, others)) = nodes.split_first() else {
        return false;
    };
    let mut attempt = blanks.clone();
    if same(first, node, &mut attempt) && same_list(rest, others, &mut attempt) {
        *blanks = attempt;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of every match.
    fn matches(pattern: &str, source: &str) -> Vec<String> {
        let pattern = Pattern::parse(pattern).unwrap();
        let module = ruff_python_parser::parse_module(source)
            .unwrap()
            .into_syntax();
        let tree = Tree::of_module(&module, source);
        let mut found = Vec::new();
        let mut waiting = vec![&tree];
        while let Some(node) = waiting.pop() {
            if same(&pattern.tree, node, &mut Blanks::new(source)) {
                found.push(source[node.range].to_string());
            }
            waiting.extend(node.children.iter().rev());
        }
        found
    }

    #[test]
    fn matches_an_expression_wherever_it_is() {
        assert_eq!(
            matches(
                "print($X)",
                "print(1)\nx = [print(y)]\nprint(1, 2)\nprint()"
            ),
            ["print(1)", "print(y)"]
        );
    }

    #[test]
    fn many_takes_any_number_of_arguments_and_keywords() {
        assert_eq!(
            matches("f($$$ARGS)", "f()\nf(1, 2)\nf(1, k=2)\ng()").len(),
            3
        );
        assert_eq!(matches("f($$$_, k=$X)", "f(k=1)\nf(1, k=2)\nf(1)").len(), 2);
    }

    #[test]
    fn a_repeated_blank_must_hold_the_same_text() {
        assert_eq!(matches("$X == $X", "a == a\na == b"), ["a == a"]);
        assert_eq!(matches("$_ == $_", "a == a\na == b").len(), 2);
    }

    #[test]
    fn matches_statements_with_a_body() {
        let pattern = "try:\n    $$$BODY\nexcept Exception:\n    pass";
        assert_eq!(
            matches(
                pattern,
                "try:\n    a()\n    b()\nexcept Exception:\n    pass"
            )
            .len(),
            1
        );
        assert!(matches(pattern, "try:\n    a()\nexcept ValueError:\n    pass").is_empty());
        assert!(matches(pattern, "try:\n    a()\nexcept Exception:\n    log()").is_empty());
        assert!(
            matches(
                pattern,
                "try:\n    a()\nexcept Exception:\n    pass\nelse:\n    b()"
            )
            .is_empty()
        );
    }

    #[test]
    fn keeps_apart_code_that_differs_only_in_detail() {
        for (pattern, source) in [
            ("$A + $B", "a - b"),
            ("$A < $B", "a > b"),
            ("not $A", "-a"),
            ("$A[$B:]", "a[:b]"),
            ("f(True)", "f(False)"),
            ("f('a')", "f('b')"),
            ("$X.get($Y)", "x.set(y)"),
            (
                "for $X in $Y:\n    $Z",
                "async def f():\n    async for x in y:\n        z",
            ),
            (
                "for $X in $Y:\n    a()\n    b()",
                "for x in y:\n    a()\nelse:\n    b()",
            ),
        ] {
            assert!(
                matches(pattern, source).is_empty(),
                "{pattern} matched {source}"
            );
        }
        assert_eq!(matches("f('a')", "f(\"a\")").len(), 1);
    }

    #[test]
    fn matches_function_definitions() {
        assert_eq!(
            matches(
                "def $F($$$ARGS):\n    return None",
                "def a():\n    return None\ndef b(x, y=1):\n    return None\ndef c():\n    pass"
            )
            .len(),
            2
        );
    }

    #[test]
    fn named_arguments_match_in_any_order() {
        let pattern = "run($$$A, shell=True)";
        for source in [
            "run(shell=True)",
            "run('x', shell=True)",
            "run('x', shell=True, check=True)",
            "run('x', cwd='y', shell=True, **more)",
        ] {
            assert_eq!(matches(pattern, source), [source]);
        }
        for source in ["run('x')", "run('x', shell=False)", "run('x', check=True)"] {
            assert!(matches(pattern, source).is_empty(), "{source}");
        }
        assert_eq!(matches("f(a=1, b=$X)", "f(b=2, a=1)").len(), 1);
        assert!(matches("f(a=1, b=$X)", "f(b=2, a=1, c=3)").is_empty());
        assert!(matches("f($A, $B)", "f(1)").is_empty());
        assert_eq!(matches("f($$$_, $K=True)", "f(a=1, b=True, c=2)").len(), 1);
        // Both calls must be given the same.
        let twice = "f($$$A, k=1) + f($$$A, k=1)";
        assert_eq!(matches(twice, "f(1, k=1, j=2) + f(1, j=2, k=1)").len(), 1);
        assert!(matches(twice, "f(1, k=1, j=2) + f(1, k=1)").is_empty());
    }

    #[test]
    fn a_definition_matches_whatever_the_pattern_leaves_out() {
        let class = "class $C:\n    $$$B";
        for source in [
            "class A: pass",
            "class A(): pass",
            "@d\nclass A[T](B, metaclass=M): pass",
        ] {
            assert_eq!(matches(class, source).len(), 1, "{source}");
        }
        assert!(matches("class $C(Base):\n    $$$B", "class A: pass").is_empty());
        assert_eq!(
            matches("class $C($$$_):\n    $$$B", "class A: pass").len(),
            1
        );

        let function = "def $F($$$A):\n    $$$B";
        for source in [
            "def f(): pass",
            "@d\nasync def f[T](a: T, *b, c=1, **d) -> int: pass",
        ] {
            assert_eq!(matches(function, source).len(), 1, "{source}");
        }
        assert!(matches("async def $F():\n    $$$B", "def f(): pass").is_empty());
        assert!(matches("def $F() -> int:\n    $$$B", "def f() -> str: pass").is_empty());
        assert!(matches("def $F() -> int:\n    $$$B", "def f(): pass").is_empty());
        assert!(matches("@d\ndef $F():\n    $$$B", "def f(): pass").is_empty());
        assert_eq!(
            matches("lambda $$$A: $X", "lambda: 1\nlambda a, b=1: a").len(),
            2
        );
        assert!(matches("lambda: $X", "lambda a: 1").is_empty());
    }

    #[test]
    fn a_blank_can_be_a_case() {
        let pattern = "match $X:\n    case $Y:\n        pass";
        for case in ["1", "[a, b]", "C(x=1)", "_", "a | b.c"] {
            let source = format!("match v:\n    case {case}:\n        pass");
            assert_eq!(matches(pattern, &source).len(), 1, "{case}");
        }
    }

    #[test]
    fn literals_match_by_value() {
        for (pattern, source) in [
            ("f(1000)", "f(1_000)"),
            ("f(16)", "f(0x10)"),
            ("f(b'a')", "f(b\"a\")"),
            ("f('ab')", "f('a' 'b')"),
        ] {
            assert_eq!(matches(pattern, source).len(), 1, "{source}");
        }
        assert!(matches("f(1)", "f(1.0)").is_empty());
        assert!(matches("f('a')", "f(b'a')").is_empty());
    }

    #[test]
    fn rejects_patterns_that_cannot_work() {
        for text in [
            "",
            "a\nb",
            "$X",
            "$$$X",
            "def (",
            "f('$X')",
            "f(b'$X')",
            "f'a{b}$X'",
            "my$X()",
        ] {
            assert!(Pattern::parse(text).is_err(), "{text:?} was accepted");
        }
    }
}
