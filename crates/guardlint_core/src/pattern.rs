//! Code patterns: a snippet of Python with blanks in it.
//!
//! `$X` stands for one expression, statement or name, and `$$$X` for any number of them.
//! A blank used twice must hold the same text both times, except `$_` and `$$$_`.
//!
//! Both the pattern and the file become plain trees of nodes, which are then compared.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;
use ruff_python_ast::NodeKind;
use ruff_python_ast::visitor::source_order::{SourceOrderVisitor, TraversalSignal};

use crate::ast::{AnyNodeRef, ExprDict, ModModule, Parameters, Stmt};
use crate::context::FileContext;
use crate::{Ranged, TextRange};

static BLANK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\$\$([A-Z_][A-Z0-9_]*)|\$([A-Z_][A-Z0-9_]*)").expect("the pattern is valid")
});

const ONE: &str = "__guardlint_one_";
const MANY: &str = "__guardlint_many_";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Node(NodeKind),
    /// The statements inside something, so that a loop's body and its `else` stay apart.
    Block,
    /// `**x` in a dictionary, so that it is not taken for a key or a value.
    Unpacked,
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
    pub(crate) fn of_module(module: &ModModule, source: &str) -> Self {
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

    fn leave_node(&mut self, node: AnyNodeRef<'a>) {
        let tree = self.stack.last_mut().expect("the root is never popped");
        match node {
            AnyNodeRef::Parameters(parameters) => mark_stars(tree, parameters),
            AnyNodeRef::ExprDict(dict) => wrap_unpacked(tree, dict),
            _ => {}
        }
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

/// `*args` and `**kwargs` are the only parameters that can't have a default, and only their list
/// knows which is which.
fn mark_stars(tree: &mut Tree, parameters: &Parameters) {
    let double = parameters.kwarg.as_ref().map(|kwarg| kwarg.range());
    for child in &mut tree.children {
        if child.kind == Kind::Node(NodeKind::Parameter) {
            let stars = if double == Some(child.range) {
                "**"
            } else {
                "*"
            };
            child.detail = stars.to_string();
        }
    }
}

fn wrap_unpacked(tree: &mut Tree, dict: &ExprDict) {
    let mut at = 0;
    for item in &dict.items {
        if item.key.is_some() {
            at += 2;
            continue;
        }
        let child = &mut tree.children[at];
        let unpacked = Tree {
            kind: Kind::Unpacked,
            detail: String::new(),
            range: child.range,
            children: Vec::new(),
        };
        let value = std::mem::replace(child, unpacked);
        child.children.push(value);
        at += 1;
    }
}

fn detail(node: AnyNodeRef, source: &str) -> String {
    match node {
        AnyNodeRef::ExprName(name) => name.id.to_string(),
        AnyNodeRef::Identifier(name) => name.to_string(),
        AnyNodeRef::ExprStringLiteral(text) => text.value.to_str().to_string(),
        // A plain string that is joined to an f-string.
        AnyNodeRef::StringLiteral(text) => text.value.to_string(),
        // By value, so that `1_000` is `1000`.
        AnyNodeRef::ExprBytesLiteral(text) => text
            .value
            .bytes()
            .collect::<Vec<_>>()
            .escape_ascii()
            .to_string(),
        AnyNodeRef::ExprNumberLiteral(number) => format!("{:?}", number.value),
        AnyNodeRef::ExprBooleanLiteral(_)
        | AnyNodeRef::PatternMatchSingleton(_)
        | AnyNodeRef::InterpolatedStringLiteralElement(_) => source[node.range()].to_string(),
        // `=r:` for `f"{x=!r:>9}"`.
        AnyNodeRef::InterpolatedElement(element) => {
            let shows_code = element.debug_text.as_ref().map(|_| '=');
            let has_format = element.format_spec.as_ref().map(|_| ':');
            shows_code
                .into_iter()
                .chain(element.conversion.to_char())
                .chain(has_format)
                .collect()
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
        _ => String::new(),
    }
}

fn marker(set: bool) -> String {
    if set { "*".to_string() } else { String::new() }
}

/// Where a pattern matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub range: TextRange,
    /// False when there were too many ways to compare the code with the pattern to try them all.
    pub certain: bool,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    tree: Tree,
    /// The names of blanks that are used more than once.
    repeated: BTreeSet<String>,
}

impl Pattern {
    pub fn parse(text: &str) -> Result<Self> {
        let source = BLANK.replace_all(text.trim(), |found: &regex::Captures| {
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
        let (mut seen, mut repeated) = (BTreeSet::new(), BTreeSet::new());
        for name in blank_names(&tree) {
            if name != "_" && !seen.insert(name) {
                repeated.insert(name.to_string());
            }
        }
        Ok(Self { tree, repeated })
    }

    /// Finds every match in a file, outermost first.
    pub fn find(&self, file: &FileContext) -> Vec<Match> {
        self.find_in(file.tree(), file.source())
    }

    fn find_in(&self, tree: &Tree, source: &str) -> Vec<Match> {
        let mut found = Vec::new();
        let mut waiting = vec![tree];
        while let Some(node) = waiting.pop() {
            if node.kind == self.tree.kind {
                let mut search = Search {
                    source,
                    repeated: &self.repeated,
                    steps: 0,
                };
                let ways = search.same(&self.tree, node, &Held::new());
                // Code that was not fully compared must not look like code that is fine.
                if !ways.is_empty() || search.gave_up() {
                    found.push(Match {
                        range: node.range,
                        certain: !ways.is_empty(),
                    });
                }
            }
            waiting.extend(node.children.iter().rev());
        }
        found
    }
}

/// The name of every blank, as often as it is used.
fn blank_names(tree: &Tree) -> Vec<&str> {
    match blank_of(tree) {
        Some(Blank::One(name) | Blank::Many(name)) => vec![name],
        None => tree.children.iter().flat_map(blank_names).collect(),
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
        // `@$$$X` is any number of decorators, but `@$X` is one, with its `@` around it. The same
        // goes for `**$$$X` in a dictionary, which is any number of entries.
        Kind::Node(NodeKind::Decorator) | Kind::Unpacked if tree.children.len() == 1 => {
            blank_of(&tree.children[0]).filter(|blank| matches!(blank, Blank::Many(_)))
        }
        _ => None,
    }
}

/// What each blank that is used more than once holds. `$$$X` can hold several things, or none.
type Held<'t> = BTreeMap<&'t str, Vec<&'t str>>;

/// How much work one piece of code may take. Ordinary patterns need a few steps for each node, but
/// one with many `$$$X` that are each used twice can match long code in millions of ways.
const MOST_STEPS: usize = 200_000;

/// Compares one pattern with one piece of code.
///
/// A choice made early, such as which argument a blank holds, may turn out wrong later. So each
/// step returns every way in which it can match, and the next step goes on from all of them. Ways
/// that hold the same are one way, which is what keeps this fast.
struct Search<'t> {
    source: &'t str,
    /// The names of blanks that are used more than once. What others hold makes no difference.
    repeated: &'t BTreeSet<String>,
    steps: usize,
}

impl<'t> Search<'t> {
    fn gave_up(&self) -> bool {
        self.steps >= MOST_STEPS
    }

    fn is_repeated(&self, name: &str) -> bool {
        self.repeated.contains(name)
    }

    fn hold(&mut self, name: &'t str, nodes: &[&'t Tree], held: &Held<'t>) -> Option<Held<'t>> {
        if !self.is_repeated(name) {
            return Some(held.clone());
        }
        self.steps += nodes.len();
        let texts: Vec<&str> = nodes.iter().map(|node| &self.source[node.range]).collect();
        if let Some(before) = held.get(name) {
            return (*before == texts).then(|| held.clone());
        }
        let mut held = held.clone();
        held.insert(name, texts);
        Some(held)
    }

    fn same(&mut self, pattern: &'t Tree, node: &'t Tree, held: &Held<'t>) -> Vec<Held<'t>> {
        self.steps += 1;
        if self.gave_up() {
            return Vec::new();
        }
        if let Some(Blank::One(name)) = blank_of(pattern) {
            if !can_fill(pattern, node) {
                return Vec::new();
            }
            return self
                .hold(name, &[name_of_parameter(node)], held)
                .into_iter()
                .collect();
        }
        if pattern.kind != node.kind {
            return Vec::new();
        }
        let patterns: Vec<&Tree> = pattern.children.iter().collect();
        let nodes: Vec<&Tree> = node.children.iter().collect();
        match pattern.kind {
            Kind::Node(NodeKind::Arguments) => self.arguments(&patterns, &nodes, false, held),
            Kind::Node(
                NodeKind::StmtFunctionDef | NodeKind::StmtClassDef | NodeKind::ExprLambda,
            ) => self.definition(pattern, node, held),
            Kind::Node(NodeKind::InterpolatedElement) if shows_alike(pattern, node) => {
                self.list(&patterns, &nodes, false, held)
            }
            _ if pattern.detail != node.detail => Vec::new(),
            _ => self.list(&patterns, &nodes, false, held),
        }
    }

    /// What the pattern leaves out of a function or class may be anything: decorators, bases, a
    /// return type, or `async`. Otherwise a pattern about every function would need many versions.
    fn definition(&mut self, pattern: &'t Tree, node: &'t Tree, held: &Held<'t>) -> Vec<Held<'t>> {
        if !pattern.detail.is_empty() && pattern.detail != node.detail {
            return Vec::new();
        }
        let of = |tree: &'t Tree, part: Part| -> Vec<&'t Tree> {
            tree.children
                .iter()
                .filter(|child| part_of(child) == part)
                .collect()
        };
        let inside = |found: &[&'t Tree]| -> Vec<&'t Tree> {
            found.iter().flat_map(|tree| &tree.children).collect()
        };
        let is_lambda = pattern.kind == Kind::Node(NodeKind::ExprLambda);
        let mut ways = vec![held.clone()];
        for part in Part::ALL {
            let (patterns, nodes) = (of(pattern, part), of(node, part));
            // `lambda: $X` says that there are no parameters.
            if patterns.is_empty() && !is_lambda {
                continue;
            }
            let mut next = BTreeSet::new();
            for held in &ways {
                next.extend(match part {
                    Part::Bases => self.arguments(&inside(&patterns), &inside(&nodes), true, held),
                    Part::Parameters => self.list(&inside(&patterns), &inside(&nodes), false, held),
                    Part::Decorators => self.list(&patterns, &nodes, true, held),
                    Part::Name | Part::TypeParameters | Part::Result | Part::Body => {
                        self.list(&patterns, &nodes, false, held)
                    }
                });
            }
            ways = next.into_iter().collect();
        }
        ways
    }

    /// Arguments given by name mean the same in any order, so each is looked for anywhere. What
    /// is left has to match in order, where `$$$X` takes positional and named arguments alike.
    fn arguments(
        &mut self,
        patterns: &[&'t Tree],
        nodes: &[&'t Tree],
        others_allowed: bool,
        held: &Held<'t>,
    ) -> Vec<Held<'t>> {
        let named = |tree: &Tree| {
            tree.kind == Kind::Node(NodeKind::Keyword)
                && tree
                    .children
                    .first()
                    .is_some_and(|name| name.kind == Kind::Node(NodeKind::Identifier))
        };
        let Some(at) = patterns.iter().position(|pattern| named(pattern)) else {
            return self.list(patterns, nodes, others_allowed, held);
        };
        let rest = [&patterns[..at], &patterns[at + 1..]].concat();
        let mut ways = BTreeSet::new();
        for (index, node) in nodes.iter().enumerate().filter(|(_, node)| named(node)) {
            for held in self.same(patterns[at], node, held) {
                self.steps += nodes.len();
                let others = [&nodes[..index], &nodes[index + 1..]].concat();
                ways.extend(self.arguments(&rest, &others, others_allowed, &held));
            }
        }
        ways.into_iter().collect()
    }

    /// Compares things that come in order. With `others_allowed`, there may be more of them
    /// before, between and after those in the pattern.
    fn list(
        &mut self,
        patterns: &[&'t Tree],
        nodes: &[&'t Tree],
        others_allowed: bool,
        held: &Held<'t>,
    ) -> Vec<Held<'t>> {
        // `{$$$K: $V}` is any dictionary with something in it, also one that ends in `**x`.
        let any_entries = patterns.iter().any(|pattern| {
            pattern.kind == Kind::Node(NodeKind::ExprName)
                && matches!(blank_of(pattern), Some(Blank::Many(_)))
        });
        // How many nodes were used up, and what the blanks hold by then.
        let mut ways = BTreeSet::from([(0, held.clone())]);
        for (index, pattern) in patterns.iter().enumerate() {
            let rest = &patterns[index + 1..];
            let needed = rest
                .iter()
                .filter(|pattern| !matches!(blank_of(pattern), Some(Blank::Many(_))))
                .count();
            let Some(limit) = nodes.len().checked_sub(needed) else {
                return Vec::new();
            };
            let must_finish = rest.is_empty() && !others_allowed;
            let mut next = BTreeSet::new();
            for (at, held) in &ways {
                let last_start = if others_allowed { limit } else { *at };
                for start in *at..=last_start {
                    if self.gave_up() {
                        return Vec::new();
                    }
                    if let Some(Blank::Many(name)) = blank_of(pattern) {
                        for end in start..=limit {
                            self.steps += 1;
                            if end > start && !can_fill(pattern, nodes[end - 1]) {
                                break;
                            }
                            if must_finish && end < nodes.len() {
                                continue;
                            }
                            if let Some(held) = self.hold(name, &nodes[start..end], held)
                                && !next.insert((end, held))
                                && !self.is_repeated(name)
                            {
                                // Another way got here before, and went on from here too.
                                break;
                            }
                            if self.gave_up() {
                                return Vec::new();
                            }
                        }
                    } else if start < limit {
                        let mut node = nodes[start];
                        if any_entries && node.kind == Kind::Unpacked && blank_of(pattern).is_some()
                        {
                            node = &node.children[0];
                        }
                        for held in self.same(pattern, node, held) {
                            next.insert((start + 1, held));
                        }
                    }
                }
            }
            ways = next;
        }
        let ways: BTreeSet<Held> = ways
            .into_iter()
            .filter(|(used, _)| others_allowed || *used == nodes.len())
            .map(|(_, held)| held)
            .collect();
        ways.into_iter().collect()
    }
}

/// The parts of a function, class or lambda, in the order they are written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Decorators,
    Name,
    TypeParameters,
    Bases,
    Parameters,
    Result,
    Body,
}

impl Part {
    const ALL: [Self; 7] = [
        Self::Decorators,
        Self::Name,
        Self::TypeParameters,
        Self::Bases,
        Self::Parameters,
        Self::Result,
        Self::Body,
    ];
}

fn part_of(tree: &Tree) -> Part {
    match tree.kind {
        Kind::Node(NodeKind::Decorator) => Part::Decorators,
        Kind::Node(NodeKind::Identifier) => Part::Name,
        Kind::Node(NodeKind::TypeParams) => Part::TypeParameters,
        Kind::Node(NodeKind::Arguments) => Part::Bases,
        Kind::Node(NodeKind::Parameters) => Part::Parameters,
        // The only expression in a function or class itself. For a lambda, this is the body.
        Kind::Node(_) => Part::Result,
        Kind::Block | Kind::Unpacked => Part::Body,
    }
}

/// Whether an f-string shows a value in the way the pattern says. `f"{$X}"` says nothing about it.
fn shows_alike(pattern: &Tree, node: &Tree) -> bool {
    pattern.detail.chars().all(|part| match part {
        // The format itself is compared as part of the children.
        ':' => true,
        // `{x=}` shows the `repr` too, unless there is a format, even an empty one.
        'r' if node.detail == "=" => true,
        _ => node.detail.contains(part),
    })
}

/// `$P` for a parameter holds its name, so that `$P` in the body is a use of it, whatever its
/// type and default are.
fn name_of_parameter(node: &Tree) -> &Tree {
    match node.kind {
        Kind::Node(NodeKind::Parameter | NodeKind::ParameterWithDefault) => {
            node.children.first().map_or(node, name_of_parameter)
        }
        _ => node,
    }
}

/// A blank in the place of a statement holds a statement, and one in the place of an
/// expression holds an expression. Anything else would match across the grammar.
fn can_fill(pattern: &Tree, node: &Tree) -> bool {
    let takes_many = matches!(blank_of(pattern), Some(Blank::Many(_)));
    let kind = match node.kind {
        Kind::Node(kind) => kind,
        Kind::Unpacked => {
            return takes_many
                && matches!(
                    pattern.kind,
                    Kind::Unpacked | Kind::Node(NodeKind::ExprName)
                );
        }
        Kind::Block => return false,
    };
    let is_statement = |kind: NodeKind| format!("{kind:?}").starts_with("Stmt");
    let is_expression = |kind: NodeKind| format!("{kind:?}").starts_with("Expr");
    match pattern.kind {
        Kind::Node(NodeKind::StmtExpr) => is_statement(kind),
        Kind::Node(NodeKind::ExprName) => is_expression(kind) || kind == NodeKind::Keyword,
        Kind::Unpacked => is_expression(kind),
        Kind::Node(NodeKind::Parameter | NodeKind::ParameterWithDefault) => {
            matches!(kind, NodeKind::Parameter | NodeKind::ParameterWithDefault)
                && (takes_many || pattern.detail.is_empty() || pattern.detail == node.detail)
        }
        Kind::Node(NodeKind::PatternMatchAs) => format!("{kind:?}").starts_with("PatternMatch"),
        pattern => pattern == node.kind,
    }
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
        pattern
            .find_in(&tree, source)
            .into_iter()
            .map(|found| source[found.range].to_string())
            .collect()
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
            ("f'{x}' 'b'", "f'{x}' 'c'"),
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
    fn stars_on_parameters_are_compared() {
        for (pattern, source) in [
            ("lambda *a: 1", "lambda **a: 1"),
            ("lambda **a: 1", "lambda *a: 1"),
            ("lambda *$A: 1", "lambda **a: 1"),
            ("lambda **$A: 1", "lambda a: 1"),
            ("def f(*a): pass", "def f(**a): pass"),
        ] {
            assert!(matches(pattern, source).is_empty(), "{pattern}: {source}");
        }
        assert_eq!(matches("lambda *$A: 1", "lambda *a: 1").len(), 1);
        for source in ["lambda a: 1", "lambda *a: 1", "lambda **a: 1"] {
            assert_eq!(matches("lambda $A: 1", source).len(), 1, "{source}");
        }
        for any in ["def f($$$_): pass", "def f(*$$$_): pass"] {
            assert_eq!(matches(any, "def f(a, *b, c, **d): pass").len(), 1);
        }
    }

    #[test]
    fn unpacked_dictionaries_are_compared() {
        for (pattern, source) in [
            ("f({a: b, **c})", "f({**a, b: c})"),
            ("f({**a, **b})", "f({a: b})"),
            ("f({$K: $V})", "f({**a, **b})"),
            ("f({**$A, **$B})", "f({a: b})"),
            ("f({$K: $V, **$$$_})", "f({**a, **b})"),
        ] {
            assert!(matches(pattern, source).is_empty(), "{pattern}: {source}");
        }
        assert_eq!(matches("f({a: b, **$C})", "f({a: b, **c})").len(), 1);
        assert_eq!(matches("$X | {**$X}", "a | {**a}\na | {**b}").len(), 1);
        for pattern in ["f({$$$K: $V})", "f({$K: $$$V})", "f({$$$K: $$$V})"] {
            for source in ["f({a: 1})", "f({a: 1, **b})", "f({**b, a: 1})"] {
                assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
            }
        }
        for pattern in ["f({a: $X, **$$$_})", "f({a: $X, $$$_: $$$_})"] {
            for source in ["f({a: 1})", "f({a: 1, b: 2})", "f({a: 1, **b, c: 2})"] {
                assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
            }
        }
    }

    #[test]
    fn constants_in_cases_are_compared() {
        let code = |constant: &str| format!("match x:\n    case {constant}:\n        pass");
        for (one, other) in [("None", "True"), ("True", "False"), ("False", "None")] {
            assert_eq!(matches(&code(one), &code(one)).len(), 1);
            assert!(matches(&code(one), &code(other)).is_empty(), "{one}");
        }
    }

    #[test]
    fn a_conversion_in_an_f_string_is_compared_when_the_pattern_has_one() {
        for source in ["f'{x}'", "f'{x!s}'", "f'{x=!s}'", "f'{x=:}'"] {
            assert!(matches("f'{$X!r}'", source).is_empty(), "{source}");
        }
        assert!(matches("f'{$X!r:>9}'", "f'{x=:>9}'").is_empty());
        assert!(matches("f'{$X=}'", "f'{x}'").is_empty());
        for (pattern, source) in [
            ("f'{$X=}'", "f'{x = }'"),
            ("f'{$X=}'", "f'{x=!r}'"),
            ("f'{$X=}'", "f'{x=!s}'"),
            ("f'{$X=}'", "f'{x=:}'"),
            ("f'{$X:}'", "f'{x}'"),
            ("f'{$X!r}'", "f'{x=}'"),
            ("f'{$X!r}'", "f'{x=!r}'"),
            ("f'{$X!r:>9}'", "f'{x=!r:>9}'"),
        ] {
            assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
        }
        for source in ["f'{x}'", "f'{x!r}'", "f'{x=}'"] {
            assert_eq!(matches("f'{$X}'", source).len(), 1, "{source}");
        }
        assert_eq!(matches("f'{$X!r}'", "f'{x!r}'").len(), 1);
    }

    #[test]
    fn a_type_parameter_can_leave_its_bound_open() {
        let pattern = "def $F[$T: $$$_]($$$_): $$$_";
        for given in ["T", "T: int", "T = int", "T: int = str"] {
            let source = format!("def f[{given}](): pass");
            assert_eq!(matches(pattern, &source).len(), 1, "{source}");
        }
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
    fn a_definition_may_have_more_decorators_and_bases_than_the_pattern() {
        for (pattern, source) in [
            (
                "@route($$$_)\ndef $F($$$_):\n    $$$B",
                "@route('/')\n@login\ndef f(): pass",
            ),
            (
                "@route($$$_)\ndef $F($$$_):\n    $$$B",
                "@login\n@route('/')\ndef f(): pass",
            ),
            ("@a\n@c\ndef $F():\n    $$$B", "@a\n@b\n@c\ndef f(): pass"),
            ("@$$$_\ndef $F():\n    $$$B", "def f(): pass"),
            ("@$$$_\ndef $F():\n    $$$B", "@a\n@b\ndef f(): pass"),
            ("@$X\ndef $F():\n    $$$B", "@a\n@b\ndef f(): pass"),
            ("class $C(Base):\n    $$$B", "class A(Base, Mixin): pass"),
            (
                "class $C(Base):\n    $$$B",
                "class A(Mixin, Base, metaclass=M): pass",
            ),
            (
                "class $C(metaclass=$M):\n    $$$B",
                "class A(Base, metaclass=M): pass",
            ),
            ("class $C():\n    $$$B", "class A(Base): pass"),
        ] {
            assert_eq!(matches(pattern, source).len(), 1, "{pattern} on {source}");
        }
        for (pattern, source) in [
            ("@$X\ndef $F():\n    $$$B", "def f(): pass"),
            ("@a\n@c\ndef $F():\n    $$$B", "@a\n@b\ndef f(): pass"),
            (
                "class $C(Base):\n    $$$B",
                "class A(Mixin, metaclass=Base): pass",
            ),
        ] {
            assert!(matches(pattern, source).is_empty(), "{pattern} on {source}");
        }
    }

    #[test]
    fn an_early_choice_can_be_changed_later() {
        for (pattern, source) in [
            ("f(g($$$_, $K=$V), $V)", "f(g(a=1, b=2), 2)"),
            ("f(g($$$_, $X, $$$_), $X)", "f(g(1, 2, 3), 2)"),
            (
                "def $F($$$_, $P, $$$_):\n    $P = $V\n    $$$_",
                "def h(a, b): b = 1",
            ),
            (
                "def $F($$$_, $P, $$$_):\n    $P = $V\n    $$$_",
                "def h(a, b: int = 0, *c):\n    b = 1\n    return b",
            ),
            ("@$X\ndef $F():\n    return $X", "@a\n@b\ndef f(): return b"),
            ("[$$$A, 0, $$$A]", "[1, 0, 0, 1, 0]"),
        ] {
            assert_eq!(matches(pattern, source).len(), 1, "{pattern} on {source}");
        }
        assert!(matches("f(g($$$_, $K=$V), $V)", "f(g(a=1, b=2), 3)").is_empty());
    }

    #[test]
    fn long_code_takes_bounded_time() {
        let many = "1, ".repeat(3000);
        // Blanks used once have only one way that matters.
        let source = format!("f({many})");
        assert!(matches("f($$$_, 2, $$$_, 2, $$$_)", &source).is_empty());
        assert_eq!(matches("f($$$_, 1, $$$_, 1, $$$_)", &source).len(), 1);
        // These have billions, so the code is reported as not fully compared.
        let source = format!("f({many}) + f({many} 2)");
        let pattern = Pattern::parse("f($$$A, $$$B, $$$C) + f($$$A, $$$B, $$$C)").unwrap();
        let module = ruff_python_parser::parse_module(&source)
            .unwrap()
            .into_syntax();
        let found = pattern.find_in(&Tree::of_module(&module, &source), &source);
        assert_eq!(found.len(), 1);
        assert!(!found[0].certain);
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
            "f'a{b}' '$X'",
            "my$X()",
        ] {
            assert!(Pattern::parse(text).is_err(), "{text:?} was accepted");
        }
    }
}
