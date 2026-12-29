//! Code patterns: a snippet of Python with blanks in it.
//!
//! `$X` stands for one expression, statement or name, and `$$$X` for any number of them.
//! A blank used twice must hold the same text both times, except `$_` and `$$$_`.
//!
//! Both the pattern and the file become plain trees of nodes, which are then compared.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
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
    /// The key in a dictionary, so that it is not taken for a value. Its value comes after it.
    Key,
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
            AnyNodeRef::Parameters(parameters) => mark_parameters(tree, parameters),
            AnyNodeRef::ExprDict(dict) => mark_entries(tree, dict),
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

/// How a parameter can be given: by position alone, either way, or by name alone.
const POSITION: &str = "/";
const EITHER: &str = "=";
const NAME: &str = "*=";

/// Only the list of parameters knows which one is `*args`, which is `**kwargs`, and where the `/` and
/// the `*` between the others are.
fn mark_parameters(tree: &mut Tree, parameters: &Parameters) {
    let double = parameters.kwarg.as_ref().map(|kwarg| kwarg.range());
    let by_position = parameters.posonlyargs.len();
    let by_either = by_position + parameters.args.len();
    let mut at = 0;
    for child in &mut tree.children {
        child.detail = if child.kind == Kind::Node(NodeKind::ParameterWithDefault) {
            at += 1;
            match at {
                _ if at <= by_position => POSITION,
                _ if at <= by_either => EITHER,
                _ => NAME,
            }
        } else if double == Some(child.range) {
            "**"
        } else {
            "*"
        }
        .to_string();
    }
}

/// How a parameter can be given is only compared as far as the pattern has a `/` or a `*` alone. Without
/// them, `def $F($X=[])` is about any parameter. What is left is every way that the pattern takes.
fn keep_written_marks(tree: &mut Tree) {
    if tree.kind == Kind::Node(NodeKind::Parameters) {
        let has = |tree: &Tree, detail: &str| tree.children.iter().any(|it| it.detail == detail);
        let has_slash = has(tree, POSITION);
        let has_star = has(tree, NAME) && !has(tree, "*");
        for child in &mut tree.children {
            if child.kind != Kind::Node(NodeKind::ParameterWithDefault) {
                continue;
            }
            if is_many(child) {
                // `$$$X` takes `**kwargs` too. Before a `*` or after a `/` it stays open, so that there may
                // be others next to the parameter that the pattern is about.
                child.detail = match child.detail.as_str() {
                    NAME if has_star => format!("{NAME} **"),
                    POSITION => POSITION.to_string(),
                    _ => String::new(),
                };
                continue;
            }
            let ways: &[&str] = match (child.detail.as_str(), has_slash, has_star) {
                (_, false, false) => &[],
                (NAME, _, true) => &[NAME],
                (POSITION, true, _) => &[POSITION],
                (_, true, true) => &[EITHER],
                (_, true, false) => &[EITHER, NAME],
                (_, false, true) => &[POSITION, EITHER],
            };
            child.detail = ways.join(" ");
        }
    }
    tree.children.iter_mut().for_each(keep_written_marks);
}

/// Whether a parameter can be given in a way that the pattern takes.
fn given_alike(pattern: &Tree, node: &Tree) -> bool {
    pattern.detail.is_empty()
        || pattern
            .detail
            .split(' ')
            .any(|way| way == node.detail.as_str())
}

fn mark_entries(tree: &mut Tree, dict: &ExprDict) {
    let mut at = 0;
    for item in &dict.items {
        let (kind, size) = match item.key {
            Some(_) => (Kind::Key, 2),
            None => (Kind::Unpacked, 1),
        };
        let child = &mut tree.children[at];
        let wrapper = Tree {
            kind,
            detail: String::new(),
            range: child.range,
            children: Vec::new(),
        };
        let inside = std::mem::replace(child, wrapper);
        child.children.push(inside);
        at += size;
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
        // `:=` for `T: int = str`.
        AnyNodeRef::TypeParamTypeVar(variable) => {
            let bound = variable.bound.as_ref().map(|_| ':');
            let default = variable.default.as_ref().map(|_| '=');
            bound.into_iter().chain(default).collect()
        }
        // Named one by one, so that the build fails when a new Ruff brings another kind. See if that
        // one needs a detail, or a pattern with it matches too much.
        AnyNodeRef::ModModule(_)
        | AnyNodeRef::ModExpression(_)
        | AnyNodeRef::StmtClassDef(_)
        | AnyNodeRef::StmtReturn(_)
        | AnyNodeRef::StmtDelete(_)
        | AnyNodeRef::StmtTypeAlias(_)
        | AnyNodeRef::StmtAssign(_)
        | AnyNodeRef::StmtAnnAssign(_)
        | AnyNodeRef::StmtWhile(_)
        | AnyNodeRef::StmtIf(_)
        | AnyNodeRef::StmtMatch(_)
        | AnyNodeRef::StmtRaise(_)
        | AnyNodeRef::StmtAssert(_)
        | AnyNodeRef::StmtImport(_)
        | AnyNodeRef::StmtGlobal(_)
        | AnyNodeRef::StmtNonlocal(_)
        | AnyNodeRef::StmtExpr(_)
        | AnyNodeRef::StmtPass(_)
        | AnyNodeRef::StmtBreak(_)
        | AnyNodeRef::StmtContinue(_)
        | AnyNodeRef::StmtIpyEscapeCommand(_)
        | AnyNodeRef::ExprNamed(_)
        | AnyNodeRef::ExprLambda(_)
        | AnyNodeRef::ExprIf(_)
        | AnyNodeRef::ExprDict(_)
        | AnyNodeRef::ExprSet(_)
        | AnyNodeRef::ExprListComp(_)
        | AnyNodeRef::ExprSetComp(_)
        | AnyNodeRef::ExprDictComp(_)
        | AnyNodeRef::ExprGenerator(_)
        | AnyNodeRef::ExprAwait(_)
        | AnyNodeRef::ExprYield(_)
        | AnyNodeRef::ExprYieldFrom(_)
        | AnyNodeRef::ExprCall(_)
        | AnyNodeRef::ExprFString(_)
        | AnyNodeRef::ExprTString(_)
        | AnyNodeRef::ExprNoneLiteral(_)
        | AnyNodeRef::ExprEllipsisLiteral(_)
        | AnyNodeRef::ExprAttribute(_)
        | AnyNodeRef::ExprSubscript(_)
        | AnyNodeRef::ExprStarred(_)
        | AnyNodeRef::ExprList(_)
        | AnyNodeRef::ExprTuple(_)
        | AnyNodeRef::ExprIpyEscapeCommand(_)
        | AnyNodeRef::ExceptHandlerExceptHandler(_)
        | AnyNodeRef::PatternMatchValue(_)
        | AnyNodeRef::PatternMatchSequence(_)
        | AnyNodeRef::PatternMatchMapping(_)
        | AnyNodeRef::PatternMatchClass(_)
        | AnyNodeRef::PatternMatchStar(_)
        | AnyNodeRef::PatternMatchAs(_)
        | AnyNodeRef::PatternMatchOr(_)
        | AnyNodeRef::TypeParamTypeVarTuple(_)
        | AnyNodeRef::TypeParamParamSpec(_)
        | AnyNodeRef::InterpolatedStringFormatSpec(_)
        | AnyNodeRef::PatternArguments(_)
        | AnyNodeRef::PatternKeyword(_)
        | AnyNodeRef::Arguments(_)
        | AnyNodeRef::Parameters(_)
        | AnyNodeRef::Parameter(_)
        | AnyNodeRef::ParameterWithDefault(_)
        | AnyNodeRef::Keyword(_)
        | AnyNodeRef::Alias(_)
        | AnyNodeRef::WithItem(_)
        | AnyNodeRef::MatchCase(_)
        | AnyNodeRef::Decorator(_)
        | AnyNodeRef::ElifElseClause(_)
        | AnyNodeRef::TypeParams(_)
        | AnyNodeRef::FString(_)
        | AnyNodeRef::TString(_)
        | AnyNodeRef::BytesLiteral(_) => String::new(),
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
            Err(error) if error.to_string().contains("without a default") => bail!(
                "the pattern is not valid Python: {error}. Use `**` for what comes after it, as in \
                 `def $F($$$_, $X=[], **$$$_): $$$_`"
            ),
            Err(error) => bail!("the pattern is not valid Python: {error}"),
        };
        let mut root = Tree::of_module(&module, &source);
        refuse_unusable_blanks(&root)?;
        if root.children.len() != 1 {
            bail!("a pattern must be exactly one statement or expression");
        }
        let mut tree = root.children.remove(0);
        keep_written_marks(&mut tree);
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
        let mut texts = Texts::new(source);
        let mut left_in_file = MOST_STEPS_IN_FILE;
        while let Some(node) = waiting.pop() {
            for (range, parts) in self.places(node) {
                let mut search = Search {
                    texts: &mut texts,
                    lists: HashMap::new(),
                    repeated: &self.repeated,
                    steps: 0,
                    most_steps: left_in_file.clamp(FEWEST_STEPS, MOST_STEPS),
                };
                let ways = match parts {
                    None => search.same(&self.tree, node, &Held::new()),
                    Some(parts) => {
                        let patterns: Vec<&Tree> = self.tree.children.iter().collect();
                        search.list(&patterns, &parts, false, &Held::new())
                    }
                };
                left_in_file = left_in_file.saturating_sub(search.steps);
                // Code that was not fully compared must not look like code that is fine.
                if !ways.is_empty() || search.gave_up() {
                    found.push(Match {
                        range,
                        certain: !ways.is_empty(),
                    });
                }
            }
            waiting.extend(node.children.iter().rev());
        }
        found
    }

    /// The code in a node that may match as a whole: the node itself, and for an `if` also each `elif` with
    /// the branches after it, which come with their parts. Python takes `elif` for an `if` in an `else`.
    fn places<'t>(&self, node: &'t Tree) -> Vec<(TextRange, Option<Vec<&'t Tree>>)> {
        if node.kind != self.tree.kind {
            return Vec::new();
        }
        let mut places = vec![(node.range, None)];
        if node.kind == Kind::Node(NodeKind::StmtIf) {
            for (index, branch) in node.children.iter().enumerate() {
                let after = &node.children[index + 1..];
                // An `else` has a body alone.
                if branch.kind == Kind::Node(NodeKind::ElifElseClause)
                    && branch.children.len() == 2
                    && branch.children.len() + after.len() == self.tree.children.len()
                {
                    let range = TextRange::new(branch.range.start(), node.range.end());
                    places.push((range, Some(branch.children.iter().chain(after).collect())));
                }
            }
        }
        places
    }
}

/// The name of every blank, as often as it is used.
fn blank_names(tree: &Tree) -> Vec<&str> {
    match blank_of(tree) {
        Some(Blank::One(name) | Blank::Many(name)) => vec![name],
        None => tree.children.iter().flat_map(blank_names).collect(),
    }
}

/// A blank inside a string, or joined to other letters, would silently never match. With the
/// letters after it, as in `$X_view` or `from $X.internal import y`, it would match everything.
fn refuse_unusable_blanks(tree: &Tree) -> Result<()> {
    let usable = match blank_of(tree) {
        Some(Blank::One(name) | Blank::Many(name)) => name
            .bytes()
            .all(|byte| matches!(byte, b'A'..=b'Z' | b'0'..=b'9' | b'_')),
        None => !tree.detail.contains(ONE) && !tree.detail.contains(MANY),
    };
    if !usable {
        bail!(
            "a blank must stand for a whole name, expression or statement, and its own name has only \
             capital letters, digits and `_`, as in `$X`. It can't be part of a name, of the path of a \
             module in an import, or of the text in a string: use a [[text]] rule for that"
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
        )
        | Kind::Key
            if tree.children.len() == 1 =>
        {
            blank_of(&tree.children[0])
        }
        // `@$$$X` is any number of decorators, but `@$X` is one, with its `@` around it. The same
        // goes for `**$$$X` in a dictionary, which is any number of entries.
        Kind::Node(NodeKind::Decorator) | Kind::Unpacked if tree.children.len() == 1 => {
            blank_of(&tree.children[0]).filter(|blank| matches!(blank, Blank::Many(_)))
        }
        // In the same way, `with $$$X:` is any number of items, `def f[$$$X]():` of type
        // parameters, and `f(**$$$X)` of named arguments. An alias, as in `type A[$$$X] = B`, may
        // have no brackets at all.
        Kind::Node(
            NodeKind::WithItem
            | NodeKind::TypeParamTypeVar
            | NodeKind::TypeParams
            | NodeKind::Keyword,
        ) if tree.children.len() == 1 => {
            blank_of(&tree.children[0]).filter(|blank| matches!(blank, Blank::Many(_)))
        }
        _ => None,
    }
}

/// What each blank that is used more than once holds, as a number from [`Search::lists`]. `$$$X`
/// can hold several things, or none.
type Held<'t> = BTreeMap<&'t str, usize>;

/// How much work one piece of code may take. Ordinary patterns need a few steps for each node, but
/// one with many `$$$X` that are each used twice can match long code in millions of ways.
const MOST_STEPS: usize = 1_000_000;

/// How much work a whole file may take. After that, each piece of code gets only a little, so that
/// a long file full of code that takes many steps is not slow either.
const MOST_STEPS_IN_FILE: usize = 30 * MOST_STEPS;
const FEWEST_STEPS: usize = 10_000;

/// Gives equal texts the same number, so that each is read once and not at every comparison.
struct Texts<'t> {
    source: &'t str,
    by_place: HashMap<TextRange, usize>,
    by_text: HashMap<Text<'t>, usize>,
}

impl<'t> Texts<'t> {
    fn new(source: &'t str) -> Self {
        Self {
            source,
            by_place: HashMap::new(),
            by_text: HashMap::new(),
        }
    }

    fn number(&mut self, node: &Tree) -> usize {
        let next = self.by_text.len();
        *self.by_place.entry(node.range).or_insert_with(|| {
            *self
                .by_text
                .entry(Text(&self.source[node.range]))
                .or_insert(next)
        })
    }
}

/// Text of which only so much is hashed, since blanks can hold long code inside longer code.
#[derive(PartialEq, Eq)]
struct Text<'t>(&'t str);

impl Hash for Text<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        const END: usize = 2048;
        let bytes = self.0.as_bytes();
        bytes.len().hash(state);
        if bytes.len() <= 2 * END {
            bytes.hash(state);
        } else {
            bytes[..END].hash(state);
            bytes[bytes.len() - END..].hash(state);
        }
    }
}

/// Compares one pattern with one piece of code.
///
/// A choice made early, such as which argument a blank holds, may turn out wrong later. So each
/// step returns every way in which it can match, and the next step goes on from all of them. Ways
/// that hold the same are one way, which is what keeps this fast.
struct Search<'t, 's> {
    texts: &'s mut Texts<'t>,
    /// Gives equal lists of texts the same number.
    lists: HashMap<Vec<usize>, usize>,
    /// The names of blanks that are used more than once. What others hold makes no difference.
    repeated: &'t BTreeSet<String>,
    /// Counts everything that can be long, so that the limit on it is a limit on time.
    steps: usize,
    most_steps: usize,
}

impl<'t> Search<'t, '_> {
    fn gave_up(&self) -> bool {
        self.steps >= self.most_steps
    }

    fn is_repeated(&self, name: &str) -> bool {
        self.repeated.contains(name)
    }

    fn hold(
        &mut self,
        pattern: &Tree,
        name: &'t str,
        nodes: &[&'t Tree],
        held: &Held<'t>,
    ) -> Vec<Held<'t>> {
        self.steps += held.len();
        if !self.is_repeated(name) {
            return vec![held.clone()];
        }
        // Elsewhere the same may be written with what is around it, as in `g($$$X)`, or without,
        // as in `{**$$$X}`, so either will do.
        let mut ways = BTreeSet::new();
        for nodes in [Some(nodes.to_vec()), contents(pattern, nodes)]
            .into_iter()
            .flatten()
        {
            self.steps += nodes.len();
            // A key counts as something else than the same text elsewhere, so that `{a: b}` is not
            // `{**a, **b}`.
            let list: Vec<usize> = nodes
                .iter()
                .map(|node| 2 * self.texts.number(node) + usize::from(node.kind == Kind::Key))
                .collect();
            let next = self.lists.len();
            let number = *self.lists.entry(list).or_insert(next);
            if held.get(name).is_none_or(|&before| before == number) {
                let mut held = held.clone();
                held.insert(name, number);
                ways.insert(held);
            }
        }
        ways.into_iter().collect()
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
            return self.hold(pattern, name, &[without_wrapper(node)], held);
        }
        if pattern.kind != node.kind {
            return Vec::new();
        }
        self.steps += node.children.len() / 8;
        let patterns: Vec<&Tree> = pattern.children.iter().collect();
        let nodes: Vec<&Tree> = node.children.iter().collect();
        match pattern.kind {
            Kind::Node(NodeKind::Arguments | NodeKind::PatternArguments) => {
                self.arguments(&patterns, &nodes, false, held)
            }
            Kind::Node(
                NodeKind::StmtFunctionDef | NodeKind::StmtClassDef | NodeKind::ExprLambda,
            ) => self.definition(pattern, node, held),
            Kind::Node(NodeKind::InterpolatedElement) if shows_alike(pattern, node) => {
                self.list(&patterns, &nodes, false, held)
            }
            Kind::Node(NodeKind::ParameterWithDefault) if given_alike(pattern, node) => {
                self.list(&patterns, &nodes, false, held)
            }
            // `$T: $$$_` leaves open what comes after the name.
            Kind::Node(NodeKind::TypeParamTypeVar) if patterns.iter().any(|part| is_many(part)) => {
                self.list(&patterns, &nodes, false, held)
            }
            _ if pattern.detail != node.detail => Vec::new(),
            // What the pattern does not say is fine: `with $X:` is also about `with a as b:`.
            Kind::Node(NodeKind::WithItem) if patterns.len() == 1 => {
                self.list(&patterns, &nodes[..1], false, held)
            }
            // `$$$_` also stands for nothing, but a pattern with `else` is about loops that have one.
            Kind::Node(NodeKind::StmtFor | NodeKind::StmtWhile)
                if patterns
                    .last()
                    .is_some_and(|part| !part.children.is_empty())
                    && nodes.last().is_some_and(|part| part.children.is_empty()) =>
            {
                Vec::new()
            }
            Kind::Node(NodeKind::StmtTry) => self.attempt(&patterns, &nodes, held),
            Kind::Node(NodeKind::ExceptHandlerExceptHandler) => {
                let is_name = |tree: &&Tree| tree.kind == Kind::Node(NodeKind::Identifier);
                let mut nodes = nodes;
                if !patterns.iter().any(is_name) {
                    nodes.retain(|node| !is_name(node));
                }
                self.list(&patterns, &nodes, false, held)
            }
            _ => self.list(&patterns, &nodes, false, held),
        }
    }

    /// What the pattern leaves out of a `try` may be there: other handlers, `else` and `finally`.
    fn attempt(
        &mut self,
        patterns: &[&'t Tree],
        nodes: &[&'t Tree],
        held: &Held<'t>,
    ) -> Vec<Held<'t>> {
        // The blocks of `else` and `finally` are always there, and empty when they are not written.
        let (
            [pattern, wanted @ .., wanted_else, wanted_finally],
            [body, handlers @ .., orelse, finally],
        ) = (patterns, nodes)
        else {
            return Vec::new();
        };
        let mut ways = self.same(pattern, body, held);
        for (patterns, nodes, others_allowed) in [
            (wanted, handlers, true),
            (&[*wanted_else], &[*orelse], false),
            (&[*wanted_finally], &[*finally], false),
        ] {
            if patterns
                .iter()
                .all(|part| part.children.is_empty() && part.kind == Kind::Block)
            {
                continue;
            }
            // `$$$_` also stands for nothing, but a pattern with `finally` is about code that has one.
            if !others_allowed && nodes.iter().all(|part| part.children.is_empty()) {
                return Vec::new();
            }
            let mut next = BTreeSet::new();
            for held in &ways {
                next.extend(self.list(patterns, nodes, others_allowed, held));
            }
            ways = next.into_iter().collect();
        }
        ways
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
                    Part::Parameters | Part::TypeParameters => {
                        self.list(&inside(&patterns), &inside(&nodes), false, held)
                    }
                    Part::Decorators => self.list(&patterns, &nodes, true, held),
                    Part::Name | Part::Result | Part::Body => {
                        self.list(&patterns, &nodes, false, held)
                    }
                });
            }
            ways = next.into_iter().collect();
        }
        ways
    }

    /// Arguments given by name mean the same in any order, and so does `**x`, so each is looked
    /// for anywhere. What is left has to match in order, where `$$$X` takes positional and named
    /// arguments alike.
    fn arguments(
        &mut self,
        patterns: &[&'t Tree],
        nodes: &[&'t Tree],
        others_allowed: bool,
        held: &Held<'t>,
    ) -> Vec<Held<'t>> {
        let (mut named, rest): (Vec<&Tree>, Vec<&Tree>) = patterns
            .iter()
            .partition(|pattern| is_named(pattern) && !is_many(pattern));
        if named.is_empty() || !can_fit(patterns, nodes.len(), others_allowed) {
            return self.list(patterns, nodes, others_allowed, held);
        }
        // Those that fit the fewest arguments go first, which leaves the fewest ways to try.
        named.sort_by_key(|pattern| {
            let any_name = pattern.children.iter().any(|part| blank_of(part).is_some());
            (self.takes_anything(pattern), any_name)
        });
        let rest_repeats = rest
            .iter()
            .flat_map(|pattern| blank_names(pattern))
            .any(|name| self.is_repeated(name));

        // Which nodes were used up, and what the blanks hold by then. The order in which nodes
        // were used up makes no difference.
        let mut ways = BTreeSet::from([(BTreeSet::new(), held.clone())]);
        for pattern in named {
            // `$K=$V` holds nothing that matters, and neither does the rest. So of named
            // arguments next to each other, it makes no difference which one is taken.
            let one_is_enough = !rest_repeats && self.takes_anything(pattern);
            let mut next = BTreeSet::new();
            for (used, held) in &ways {
                let mut taken_here = false;
                for (index, node) in nodes.iter().enumerate() {
                    if !is_named(node) {
                        taken_here = false;
                        continue;
                    }
                    if used.contains(&index) || (taken_here && one_is_enough) {
                        continue;
                    }
                    for held in self.same(pattern, node, held) {
                        taken_here = true;
                        self.steps += used.len() + held.len();
                        let mut used = used.clone();
                        used.insert(index);
                        next.insert((used, held));
                    }
                    if self.gave_up() {
                        return Vec::new();
                    }
                }
            }
            ways = next;
        }
        let mut found = BTreeSet::new();
        for (used, held) in &ways {
            self.steps += nodes.len();
            if self.gave_up() {
                return Vec::new();
            }
            let left: Vec<&Tree> = nodes
                .iter()
                .enumerate()
                .filter(|(index, _)| !used.contains(index))
                .map(|(_, node)| *node)
                .collect();
            found.extend(self.list(&rest, &left, others_allowed, held));
        }
        found.into_iter().collect()
    }

    /// Whether a pattern for a named argument is `$K=$V` or `**$V`, with blanks that are not used
    /// anywhere else.
    fn takes_anything(&self, pattern: &Tree) -> bool {
        pattern
            .children
            .iter()
            .all(|part| matches!(blank_of(part), Some(Blank::One(name)) if !self.is_repeated(name)))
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
        if !can_fit(patterns, nodes.len(), others_allowed) {
            return Vec::new();
        }
        // How many nodes were used up, and what the blanks hold by then.
        let mut ways = BTreeSet::from([(0, held.clone())]);
        for (index, pattern) in patterns.iter().enumerate() {
            let rest = &patterns[index + 1..];
            let needed = rest.iter().filter(|pattern| !is_many(pattern)).count();
            let Some(limit) = nodes.len().checked_sub(needed) else {
                return Vec::new();
            };
            let must_finish = rest.is_empty() && !others_allowed;
            // `{$$$K: $V}` is any dictionary with something in it, also one that ends in `**x`. So
            // is `{$K: $$$V}`, also when it starts with `**x`.
            let other_half = if pattern.kind == Kind::Key {
                rest.first()
            } else {
                patterns[..index]
                    .last()
                    .filter(|half| half.kind == Kind::Key)
            };
            let takes_unpacked =
                blank_of(pattern).is_some() && other_half.is_some_and(|half| is_many(half));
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
                            // Only `$$$K` in `{$$$K: x}` may stop between a key and its value.
                            if pattern.kind != Kind::Key
                                && nodes[..end]
                                    .last()
                                    .is_some_and(|node| node.kind == Kind::Key)
                            {
                                continue;
                            }
                            let mut is_new = false;
                            for held in self.hold(pattern, name, &nodes[start..end], held) {
                                is_new |= next.insert((end, held));
                            }
                            if !is_new && !self.is_repeated(name) {
                                // Another way got here before, and went on from here too.
                                break;
                            }
                            if self.gave_up() {
                                return Vec::new();
                            }
                        }
                    } else if start < limit {
                        let mut node = nodes[start];
                        if takes_unpacked && node.kind == Kind::Unpacked {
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

fn is_many(pattern: &Tree) -> bool {
    matches!(blank_of(pattern), Some(Blank::Many(_)))
}

/// `k=x` or `**x` in a call, and `k=x` in a `case`.
fn is_named(tree: &Tree) -> bool {
    matches!(
        tree.kind,
        Kind::Node(NodeKind::Keyword | NodeKind::PatternKeyword)
    )
}

/// Whether there are as many nodes as the pattern needs, and no more than it can take.
fn can_fit(patterns: &[&Tree], nodes: usize, others_allowed: bool) -> bool {
    let needed = patterns.iter().filter(|pattern| !is_many(pattern)).count();
    let any_more = others_allowed || needed < patterns.len();
    nodes == needed || (nodes > needed && any_more)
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
        Kind::Block | Kind::Key | Kind::Unpacked => Part::Body,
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
/// type and default are. In the same way, `$K` for a key holds the expression.
fn without_wrapper(node: &Tree) -> &Tree {
    match node.kind {
        Kind::Node(NodeKind::Parameter | NodeKind::ParameterWithDefault) | Kind::Key => {
            node.children.first().map_or(node, without_wrapper)
        }
        _ => node,
    }
}

/// What is inside the nodes that `$$$X` stands for, when the pattern has something around it: `x`
/// for `**x`, the name for `*args`, the parameters for the brackets of a `type`, and the expression
/// for a single key.
fn contents<'t>(pattern: &Tree, nodes: &[&'t Tree]) -> Option<Vec<&'t Tree>> {
    let inside = match pattern.kind {
        Kind::Node(NodeKind::TypeParams) => nodes.iter().flat_map(|node| &node.children).collect(),
        Kind::Node(NodeKind::Keyword) => nodes
            .iter()
            .map(|node| match node.children.as_slice() {
                [value] => value,
                _ => node,
            })
            .collect(),
        Kind::Node(NodeKind::Parameter) => nodes.iter().map(|node| without_wrapper(node)).collect(),
        Kind::Key if nodes.len() == 1 => vec![without_wrapper(nodes[0])],
        _ => return None,
    };
    Some(inside)
}

/// A blank in the place of a statement holds a statement, and one in the place of an
/// expression holds an expression. Anything else would match across the grammar.
fn can_fill(pattern: &Tree, node: &Tree) -> bool {
    let takes_many = matches!(blank_of(pattern), Some(Blank::Many(_)));
    let kind = match node.kind {
        Kind::Node(kind) => kind,
        Kind::Key if pattern.kind == Kind::Key => return true,
        Kind::Key | Kind::Unpacked => {
            return takes_many
                && matches!(
                    pattern.kind,
                    Kind::Key | Kind::Unpacked | Kind::Node(NodeKind::ExprName)
                );
        }
        Kind::Block => return false,
    };
    let is_statement = |kind: NodeKind| format!("{kind:?}").starts_with("Stmt");
    let is_expression = |kind: NodeKind| format!("{kind:?}").starts_with("Expr");
    match pattern.kind {
        Kind::Node(NodeKind::StmtExpr) => is_statement(kind),
        Kind::Node(NodeKind::ExprName) => is_expression(kind) || kind == NodeKind::Keyword,
        Kind::Key | Kind::Unpacked => is_expression(kind),
        Kind::Node(parameter @ (NodeKind::Parameter | NodeKind::ParameterWithDefault)) => {
            // `**$$$X` is any number of parameters of every kind.
            let is_open = takes_many && parameter == NodeKind::Parameter;
            matches!(kind, NodeKind::Parameter | NodeKind::ParameterWithDefault)
                && (is_open || given_alike(pattern, node))
        }
        Kind::Node(NodeKind::PatternMatchAs) => {
            format!("{kind:?}").starts_with("PatternMatch")
                || (kind == NodeKind::PatternKeyword && is_many(pattern))
        }
        Kind::Node(NodeKind::TypeParamTypeVar) => matches!(
            kind,
            NodeKind::TypeParamTypeVar
                | NodeKind::TypeParamParamSpec
                | NodeKind::TypeParamTypeVarTuple
        ),
        pattern => pattern == node.kind,
    }
}

#[cfg(test)]
mod tests;
