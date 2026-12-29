//! Code that is in the project twice.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use anyhow::Result;
use guardlint_core::ast::comparable::ComparableStmt;
use guardlint_core::ast::helpers::{any_over_expr, is_docstring_stmt};
use guardlint_core::ast::visitor::source_order::{self, SourceOrderVisitor, TraversalSignal};
use guardlint_core::ast::visitor::transformer::{self, Transformer};
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{
    Alias, AnyNodeRef, ExceptHandler, Expr, FString, FStringFlags, FStringValue, Identifier,
    InterpolatedStringElement, MappingPatternItem, Parameter, Pattern, Stmt, StmtClassDef,
    StmtFunctionDef, StringLiteral, StringLiteralFlags, StringLiteralValue, name::Name,
};
use guardlint_core::{Decision, Deferred, FileContext, Ranged, Reporter, Rule, RuleInfo};
use serde::{Deserialize, Serialize};

use super::{Fields, declared, fields_of, statements};
use crate::{describe, off_by_default};

/// Bodies with fewer nodes in their syntax tree are often alike by chance. This is about four lines.
const MIN_NODES: usize = 30;

/// Classes with fewer fields are often alike by chance.
const MIN_FIELDS: usize = 3;

/// A function or class that was set aside, to be compared with the others.
#[derive(Serialize, Deserialize)]
struct Candidate {
    /// The same for two that are copies of each other.
    key: String,
    /// The name with the classes and functions around it, as in `Cart.total`.
    name: String,
    /// The last line of it.
    end: usize,
}

/// Those that are there more than once, each with the first of the others and with how many there are.
fn copies(deferred: &[Deferred]) -> Result<Vec<(usize, String)>> {
    let candidates: Vec<Candidate> = deferred
        .iter()
        .map(|item| serde_json::from_value(item.payload.clone()))
        .collect::<Result<_, _>>()?;
    // Two of one name in one file are versions of one thing, as in the branches of `if sys.platform == "win32"`.
    let who = |index: usize| {
        (
            deferred[index].path.as_str(),
            candidates[index].name.as_str(),
        )
    };
    let mut seen = HashSet::new();
    let mut same: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if seen.insert((&candidate.key, who(index))) {
            same.entry(&candidate.key).or_default().push(index);
        }
    }
    let mut found = Vec::new();
    // How far the last copy goes. What is inside it is copied with it.
    let mut covered = ("", 0);
    for (index, (item, candidate)) in deferred.iter().zip(&candidates).enumerate() {
        let all = &same[candidate.key.as_str()];
        let Some(&other) = all.iter().find(|&&other| who(other) != who(index)) else {
            continue;
        };
        if covered.0 == item.path && item.span.line <= covered.1 {
            continue;
        }
        covered = (&item.path, candidate.end);
        let name = &candidates[other].name;
        let mut text = if deferred[other].path == item.path {
            format!("`{name}` in this file")
        } else {
            format!("`{name}` in {}", deferred[other].path)
        };
        match all.len() - 2 {
            0 => {}
            1 => text += " and one other",
            more => text += &format!(" and {more} others"),
        }
        found.push((index, text));
    }
    Ok(found)
}

pub(super) fn decision(item: usize, message: String) -> Decision {
    Decision {
        item,
        span: None,
        message,
        certain: true,
        not_checked: false,
    }
}

/// Every function and class of a file, with the names around it.
#[derive(Default)]
pub(super) struct Definitions<'a> {
    around: Vec<&'a str>,
    pub(super) functions: Vec<(String, &'a StmtFunctionDef)>,
    classes: Vec<(String, &'a StmtClassDef)>,
}

impl<'a> Definitions<'a> {
    pub(super) fn of(file: &FileContext<'a>) -> Self {
        let mut found = Self::default();
        found.visit_body(&file.module().body);
        found
    }
}

impl<'a> Visitor<'a> for Definitions<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        let name = match stmt {
            Stmt::FunctionDef(function) => &function.name,
            Stmt::ClassDef(class) => &class.name,
            _ => return walk_stmt(self, stmt),
        };
        self.around.push(name.as_str());
        let name = self.around.join(".");
        match stmt {
            Stmt::FunctionDef(function) => self.functions.push((name, function)),
            Stmt::ClassDef(class) => self.classes.push((name, class)),
            _ => {}
        }
        walk_stmt(self, stmt);
        self.around.pop();
    }

    // There are no statements in an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

pub(super) struct CopiedFunction {
    info: RuleInfo,
}

impl CopiedFunction {
    pub(super) fn new() -> Self {
        // The example of issue 13.
        let total = "def invoice_total(invoice: Invoice) -> float:\n    \"\"\"What the customer pays.\"\"\"\n    subtotal = sum(line.price * line.quantity for line in invoice.lines)\n    discount = subtotal * invoice.discount_rate\n    taxed = (subtotal - discount) * (1 + invoice.tax_rate)\n    return round(taxed, 2)\n";
        let renamed = total
            .replace("subtotal", "amount")
            .replace("taxed", "with_tax")
            .replace("discount =", "reduction =")
            .replace("- discount", "- reduction")
            .replace("line in", "item in")
            .replace("line.", "item.")
            .replace("What the customer pays.", "The price of an offer.")
            .replace("invoice", "quote")
            .replace("Invoice", "Quote");
        let load = "def load(path):\n    try:\n        with open(path) as file:\n            rows = [line.split(',') for line in file]\n    except OSError as error:\n        raise LoadError(f'cannot read {path}') from error\n    if not rows:\n        raise LoadError(f'{path} is empty')\n    return rows\n";
        let load_other = load
            .replace("load(", "read_users(")
            .replace("rows", "users")
            .replace("as error", "as problem")
            .replace("from error", "from problem")
            .replace("cannot read {path}", "no users in {path}");
        let method = |class: &str, text: &str| {
            format!(
                "class {class}:\n    {}\n",
                text.trim().replace('\n', "\n    ")
            )
        };
        let table = |text: &str| {
            format!(
                "def f():\n    return [{}]\n",
                format!("'{text}', ").repeat(40)
            )
        };
        let two = |first: &str, second: &str| {
            format!("# file: shop/invoice.py\n{first}# file: shop/quote.py\n{second}")
        };
        Self {
            info: off_by_default(describe(
                "no-copied-function",
                "Bans functions that repeat the body of another one with other names.",
                "Keep one function and call it from both places. Give what differs, such as a text, a class \
                 or a function to call, as an argument. If the copies belong to classes, put it in a class that both \
                 inherit from, or in a function beside them. Look at both first: a mistake that was fixed in one may \
                 still be in the other. Changing a few lines so that they are no longer alike is no fix, and \
                 neither is a flag that switches between two bodies.",
                &[
                    &two(total, &renamed),
                    &format!("# file: shop/total.py\n{total}{renamed}"),
                    &two(load, &load_other),
                    &two(&method("Invoices", load), &method("Quotes", &load_other)),
                    &format!(
                        "# file: shop/files.py\n{load}{}{load_other}",
                        load.replace("load(", "read_shops(")
                    ),
                ],
                &[
                    total,
                    // Something else is calculated.
                    &two(total, &renamed.replace("(1 +", "(1 -")),
                    &two(total, &renamed.replace("tax_rate", "fee_rate")),
                    &two(load, &load_other.replace("if not users", "if users")),
                    // One name stands for two others.
                    &two(
                        total,
                        &renamed.replace("return round(with_tax", "return round(amount"),
                    ),
                    &two(load, &load_other.replace("{path} is", "{path!r} is")),
                    // The texts are all there is to it, and they differ.
                    &two(&table("a"), &table("b")),
                    // Two versions of one function.
                    &format!(
                        "if new:\n    {0}else:\n    {0}",
                        total.replace('\n', "\n    ").trim_end_matches(' ')
                    ),
                    // Too short to say much.
                    "def width(box):\n    return box.right - box.left\ndef room(row):\n    return row.right - row.left\n",
                    "class A:\n    def f(self) -> int: ...\nclass B:\n    def f(self) -> int: ...\n",
                ],
            )),
        }
    }
}

impl Rule for CopiedFunction {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares_files(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for (name, function) in Definitions::of(file).functions {
            if let Some(key) = body_key(&function.body) {
                let end = file.span(function.range()).end_line;
                report.defer(
                    &function.name,
                    serde_json::json!(Candidate { key, name, end }),
                );
            }
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let found = copies(deferred)?.into_iter().map(|(item, others)| {
            decision(
                item,
                format!("apart from names and texts, this has the same body as {others}"),
            )
        });
        Ok(found.collect())
    }
}

/// The same for two bodies that differ only in the names of variables and in texts. `None` for a short one. One
/// that is short without its texts, such as a table, needs the same texts too.
fn body_key(body: &[Stmt]) -> Option<String> {
    if Size::of(body, true) < MIN_NODES {
        return None;
    }
    let size = Size::of(body, false);
    let renamer = Renamer {
        keeps_texts: size < MIN_NODES,
        ..Renamer::default()
    };
    let mut body = body.to_vec();
    body.retain(|stmt| !is_docstring_stmt(stmt));
    renamer.visit_body(&mut body);
    let mut hasher = DefaultHasher::new();
    let statements: Vec<ComparableStmt> = body.iter().map(Into::into).collect();
    statements.hash(&mut hasher);
    Some(format!("{size} {:x}", hasher.finish()))
}

/// Counts the nodes of a syntax tree, without docstrings.
struct Size {
    counts_texts: bool,
    nodes: usize,
}

impl Size {
    fn of(body: &[Stmt], counts_texts: bool) -> usize {
        let mut size = Self {
            counts_texts,
            nodes: 0,
        };
        size.visit_body(body);
        size.nodes
    }
}

impl<'a> SourceOrderVisitor<'a> for Size {
    fn enter_node(&mut self, node: AnyNodeRef<'a>) -> TraversalSignal {
        // How a text is written, and in how many parts, makes no difference.
        let counts = match node {
            AnyNodeRef::StringLiteral(_) => self.counts_texts,
            AnyNodeRef::FString(_)
            | AnyNodeRef::InterpolatedElement(_)
            | AnyNodeRef::InterpolatedStringLiteralElement(_)
            | AnyNodeRef::InterpolatedStringFormatSpec(_) => false,
            _ => true,
        };
        self.nodes += usize::from(counts);
        TraversalSignal::Traverse
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if !is_docstring_stmt(stmt) {
            source_order::walk_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if self.counts_texts || !is_text(expr) {
            source_order::walk_expr(self, expr);
        }
    }
}

/// Whether this is a text, or a table with texts and nothing that has to be worked out.
fn is_text(expr: &Expr) -> bool {
    let is_computed = |part: &Expr| {
        !(part.is_literal_expr()
            || part.is_dict_expr()
            || part.is_list_expr()
            || part.is_set_expr()
            || part.is_tuple_expr()
            || part.is_unary_op_expr())
    };
    !any_over_expr(expr, is_computed) && any_over_expr(expr, Expr::is_string_literal_expr)
}

/// Gives every variable a number, in the order in which they come up, and empties every text. Attributes and
/// the names of arguments in a call keep their names, because they belong to something outside the function.
#[derive(Default)]
struct Renamer {
    names: RefCell<HashMap<Name, Name>>,
    keeps_texts: bool,
}

impl Renamer {
    fn rename(&self, name: &mut Name) {
        let mut known = self.names.borrow_mut();
        let next = known.len();
        *name = known
            .entry(name.clone())
            .or_insert_with(|| Name::new(format!("{next}")))
            .clone();
    }

    fn rename_all<'a>(&self, names: impl IntoIterator<Item = &'a mut Identifier>) {
        for name in names {
            self.rename(&mut name.id);
        }
    }
}

impl Transformer for Renamer {
    fn visit_stmt(&self, stmt: &mut Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                self.rename(&mut function.name.id);
                function.body.retain(|stmt| !is_docstring_stmt(stmt));
            }
            Stmt::ClassDef(class) => {
                self.rename(&mut class.name.id);
                class.body.retain(|stmt| !is_docstring_stmt(stmt));
            }
            Stmt::Global(global) => self.rename_all(&mut global.names),
            Stmt::Nonlocal(nonlocal) => self.rename_all(&mut nonlocal.names),
            _ => {}
        }
        transformer::walk_stmt(self, stmt);
    }

    fn visit_expr(&self, expr: &mut Expr) {
        match expr {
            Expr::Name(name) => self.rename(&mut name.id),
            Expr::StringLiteral(text) if !self.keeps_texts => {
                let empty = StringLiteral {
                    value: Box::default(),
                    range: text.range,
                    node_index: text.node_index.clone(),
                    flags: StringLiteralFlags::empty(),
                };
                text.value = StringLiteralValue::single(empty);
            }
            // Only what is put into the text counts, and how it is formatted.
            Expr::FString(text) if !self.keeps_texts => {
                let values = text.value.elements().filter(|part| part.is_interpolation());
                let mut values: Vec<InterpolatedStringElement> = values.cloned().collect();
                for value in &mut values {
                    if let InterpolatedStringElement::Interpolation(value) = value {
                        // `{name=}` has the name in its text.
                        value.debug_text = None;
                    }
                }
                text.value = FStringValue::single(FString {
                    range: text.range,
                    node_index: text.node_index.clone(),
                    elements: values.into(),
                    flags: FStringFlags::empty(),
                });
            }
            _ => {}
        }
        transformer::walk_expr(self, expr);
    }

    fn visit_parameter(&self, parameter: &mut Parameter) {
        self.rename(&mut parameter.name.id);
        transformer::walk_parameter(self, parameter);
    }

    fn visit_alias(&self, alias: &mut Alias) {
        self.rename(&mut alias.name.id);
        self.rename_all(&mut alias.asname);
    }

    fn visit_except_handler(&self, handler: &mut ExceptHandler) {
        let ExceptHandler::ExceptHandler(caught) = handler;
        self.rename_all(&mut caught.name);
        transformer::walk_except_handler(self, handler);
    }

    fn visit_pattern(&self, pattern: &mut Pattern) {
        match pattern {
            Pattern::MatchAs(found) => self.rename_all(&mut found.name),
            Pattern::MatchStar(found) => self.rename_all(&mut found.name),
            Pattern::MatchMapping(found) => {
                self.rename_all(found.items.iter_mut().filter_map(|item| match item {
                    MappingPatternItem::Rest(name) => Some(name),
                    MappingPatternItem::KeyPatternPair { .. } => None,
                }));
            }
            _ => {}
        }
        transformer::walk_pattern(self, pattern);
    }
}

pub(super) struct CopiedFields {
    info: RuleInfo,
}

impl CopiedFields {
    pub(super) fn new() -> Self {
        let class = |name: &str, fields: &str| {
            format!(
                "@dataclass(frozen=True)\nclass {name}:\n    \"\"\"One of them.\"\"\"\n{fields}\n"
            )
        };
        let import = "from dataclasses import dataclass\n";
        let fields = "    name: str\n    email: str\n    country: str = 'NL'\n";
        let moved = "    email: str\n    country: str\n    name: str\n\n    def f(self) -> str:\n        return self.name\n";
        let two = |first: &str, second: &str| {
            format!(
                "# file: shop/customer.py\n{import}{}# file: shop/invoice.py\n{import}{}",
                class("Customer", first),
                class("Recipient", second)
            )
        };
        let typed = |base: &str| {
            let with_base = |name: &str| {
                class(name, fields)
                    .replace("@dataclass(frozen=True)\n", "")
                    .replace(&format!("{name}:"), &format!("{name}({base}):"))
            };
            format!("{}{}", with_base("Customer"), with_base("Recipient"))
        };
        Self {
            info: off_by_default(describe(
                "no-copied-fields",
                "Bans data classes that have the same fields as another one.",
                "Use one class in both places, with a name that says what its fields are together. If one of them \
                 has more to it, let it hold an object of the other. Renaming or reordering fields so that the two \
                 are no longer alike is no fix, and neither is a dictionary or a tuple. If they are meant to \
                 change apart, such as what an API answers and what a table holds, say so in an exception.",
                &[
                    &two(fields, fields),
                    &two(fields, moved),
                    &format!(
                        "# file: shop/people.py\nimport typing\n{}",
                        typed("typing.NamedTuple")
                    ),
                    &format!(
                        "# file: shop/people.py\nfrom typing_extensions import TypedDict\n{}",
                        typed("TypedDict")
                    ),
                    &format!(
                        "# file: shop/people.py\nfrom pydantic import BaseModel\n{}",
                        typed("BaseModel")
                    ),
                ],
                &[
                    &two(fields, "    name: str\n    email: str\n"),
                    &two(fields, &fields.replace("country: str", "country: Country")),
                    &two(fields, &format!("{fields}    vat: str\n")),
                    // A stub describes the module beside it.
                    &two(fields, fields).replace("invoice.py", "customer.pyi"),
                    // Only two.
                    &two("    x: int\n    y: int\n", "    x: int\n    y: int\n"),
                    // Neither makes attributes of the names in the class.
                    &typed("Base"),
                    // The keys of the second one are optional.
                    &format!(
                        "from typing import TypedDict\n{}",
                        typed("TypedDict")
                            .replace("Recipient(TypedDict)", "Recipient(TypedDict, total=False)")
                    ),
                    // Calls and unpacking go by the order.
                    &format!(
                        "from typing import NamedTuple\n{}{}",
                        class("Customer(NamedTuple)", fields),
                        class("Recipient(NamedTuple)", moved)
                    )
                    .replace("@dataclass(frozen=True)\n", ""),
                    &format!(
                        "{import}if new:\n    {0}else:\n    {0}",
                        class("Customer", fields)
                            .replace('\n', "\n    ")
                            .trim_end_matches(' ')
                    ),
                    // Data from outside, and the class that it becomes.
                    &format!(
                        "{import}from pydantic import BaseModel\n{}{}",
                        class("Customer", fields),
                        typed("BaseModel")
                            .split_once("\n\n")
                            .expect("two classes")
                            .0,
                    ),
                ],
            )),
        }
    }
}

impl Rule for CopiedFields {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares_files(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        // A stub repeats the classes of the module that it describes.
        let kind = Path::new(file.path()).extension();
        if kind.is_some_and(|kind| kind == "pyi") {
            return;
        }
        for (name, class) in Definitions::of(file).classes {
            if let Some(key) = fields_key(file, class) {
                let end = file.span(class.range()).end_line;
                report.defer(&class.name, serde_json::json!(Candidate { key, name, end }));
            }
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let found = copies(deferred)?.into_iter();
        let found = found
            .map(|(item, others)| decision(item, format!("this has the same fields as {others}")));
        Ok(found.collect())
    }
}

/// The same for two classes of one kind whose fields have the same names and types.
fn fields_key(file: &FileContext, class: &StmtClassDef) -> Option<String> {
    let kind = kind_of(file, class)?;
    let mut fields: Vec<String> = statements(&class.body)
        .into_iter()
        .filter_map(|stmt| {
            let name = declared(file, Fields::Annotated, stmt)?;
            let annotation = &stmt.as_ann_assign_stmt()?.annotation;
            let text = file.text(&**annotation).replace(char::is_whitespace, "");
            Some(format!("{name}:{}", text.trim_matches(['"', '\''])))
        })
        .collect();
    // The order is a part of what a tuple is.
    if kind != "NamedTuple" {
        fields.sort();
    }
    fields.dedup();
    // In a `TypedDict`, `total=False` makes every key optional.
    let keywords = class
        .keywords()
        .iter()
        .filter(|_| kind == "TypedDict")
        .map(|keyword| file.text(keyword).replace(char::is_whitespace, ""));
    let keywords = keywords.collect::<Vec<_>>().join(",");
    (fields.len() >= MIN_FIELDS).then(|| format!("{kind} {keywords} {}", fields.join("; ")))
}

/// What turns the names in the body of a class into fields. Two classes of different kinds have the same fields
/// for a reason: one checks what comes in, or describes a dictionary, and the other is for the rest of the code.
fn kind_of(file: &FileContext, class: &StmtClassDef) -> Option<&'static str> {
    let bases = class.bases().iter().flat_map(|base| file.full_names(base));
    for base in bases {
        match base.as_str() {
            "typing.NamedTuple" | "typing_extensions.NamedTuple" => return Some("NamedTuple"),
            "typing.TypedDict" | "typing_extensions.TypedDict" => return Some("TypedDict"),
            "pydantic.BaseModel" | "pydantic.main.BaseModel" => return Some("BaseModel"),
            _ => {}
        }
    }
    (fields_of(file, class) == Some(Fields::Annotated)).then_some("dataclass")
}
