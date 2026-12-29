//! Files that import each other.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::Result;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{BoolOp, CmpOp, Expr, Number, Stmt, UnaryOp};
use guardlint_core::{Decision, Deferred, FileContext, Reporter, Rule, RuleInfo};

use crate::{describe, last_name, off_by_default};

/// The message names about this many files of a cycle at most.
const MOST_SHOWN: usize = 8;

pub(super) struct ImportCycles {
    info: RuleInfo,
}

impl ImportCycles {
    pub(super) fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-import-cycles",
                "Bans imports that lead back to the file they are in.",
                "Remove one import of each cycle. If many are reported, look for the one that most of them share. \
                 Move what both sides need into a file that imports none of them, or pass it in as an argument. Inside a package, import from the file that defines the name \
                 and not from the package, whose `__init__.py` imports the others. An import that only types \
                 need belongs under `if TYPE_CHECKING:`. Don't move the import into a function to get rid of this: \
                 the files then still depend on each other, and nothing shows it.",
                &[
                    "# file: shop/cart.py\nfrom shop.order import Order\n# file: shop/order.py\nfrom shop.cart import Cart\n",
                    "# file: a.py\nimport b\n# file: b.py\nfrom c import x\n# file: c.py\nimport os, a\n",
                    "# file: shop/__init__.py\nfrom .cart import Cart\n# file: shop/cart.py\nfrom . import Cart\n",
                    "# file: shop/__init__.py\n# file: shop/cart.py\nfrom . import order, price\n# file: shop/order.py\nfrom .cart import Cart\n# file: shop/price.py\n",
                    "# file: tools/__init__.py\nimport app\n# file: tools/text.py\n# file: app.py\nfrom tools.text import wrap\n",
                    "# file: a.py\nclass A:\n    try:\n        import b\n    except ImportError:\n        b = None\n# file: b.py\nfrom a import *\n",
                ],
                &[
                    "# file: a.py\nimport b, c\n# file: b.py\nimport c\n# file: c.py\n",
                    "# file: a.py\nfrom typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from b import B\n# file: b.py\nimport a\n",
                    "# file: a.py\ndef f():\n    from b import g\n# file: b.py\nimport a\n",
                    "# file: a.py\nlazy import b\n# file: b.py\nimport a\n",
                    "# file: a.py\nif __name__ == '__main__':\n    import b\n# file: b.py\nimport a\n",
                    // `shop/__init__.py` has started when a file in the package runs.
                    "# file: shop/__init__.py\nfrom . import cart, price\n# file: shop/cart.py\nfrom . import price\nimport shop.price\nfrom .price import x\n# file: shop/price.py\n",
                    // Not there, so it may be compiled.
                    "# file: shop/__init__.py\nfrom .cart import Cart\n# file: shop/cart.py\nfrom . import _fast\n",
                    "# file: a.py\nimport b\n# file: a.pyi\nimport b\n# file: b.py\n# file: b.pyi\nimport a\n",
                    "# file: a.py\nimport a\n",
                ],
            )),
        }
    }
}

impl Rule for ImportCycles {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares_files(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        // A stub is only read by tools, so its imports don't run.
        if std::path::Path::new(file.path())
            .extension()
            .is_some_and(|kind| kind == "pyi")
        {
            return;
        }
        let mut found = Imports(Vec::new());
        found.visit_body(&file.module().body);
        for import in found.0 {
            for (range, files) in file.imported_files(import) {
                report.defer(range, files.into());
            }
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let imports: Vec<Vec<String>> = deferred
            .iter()
            .map(|item| serde_json::from_value(item.payload.clone()))
            .collect::<Result<_, _>>()?;
        let graph = Graph::of(deferred.iter().zip(&imports).flat_map(|(item, files)| {
            let files = files.iter().map(String::as_str);
            files.map(|file| (item.path.as_str(), file))
        }));
        let mut decisions = Vec::new();
        // The items of one file stand together.
        let mut last = None;
        for (index, (item, files)) in deferred.iter().zip(&imports).enumerate() {
            let Some(&from) = graph.numbers.get(item.path.as_str()) else {
                continue;
            };
            let ways = match last.take() {
                Some((file, ways)) if file == from => ways,
                _ => graph.ways_back(from),
            };
            let mut files = files
                .iter()
                .filter_map(|file| graph.numbers.get(file.as_str()));
            if let Some(&first) = files.find(|&&file| ways[file].is_some()) {
                decisions.push(Decision {
                    item: index,
                    span: None,
                    message: graph.message(from, first, &ways),
                    certain: true,
                    not_checked: false,
                });
            }
            last = Some((from, ways));
        }
        Ok(decisions)
    }
}

/// The imports that run when the file is imported.
struct Imports<'a>(Vec<&'a Stmt>);

impl<'a> Visitor<'a> for Imports<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Import(import) if import.is_lazy => {}
            Stmt::ImportFrom(import) if import.is_lazy => {}
            Stmt::Import(_) | Stmt::ImportFrom(_) => self.0.push(stmt),
            Stmt::FunctionDef(_) => {}
            Stmt::If(choice) => {
                let others = choice.elif_else_clauses.iter();
                let others = others.map(|other| (other.test.as_ref(), &other.body));
                for (test, body) in
                    std::iter::once((Some(&*choice.test), &choice.body)).chain(others)
                {
                    let holds = test.map_or(Some(true), holds_on_import);
                    if holds != Some(false) {
                        self.visit_body(body);
                    }
                    if holds == Some(true) {
                        break;
                    }
                }
            }
            _ => walk_stmt(self, stmt),
        }
    }

    // There are no statements in an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// Whether a condition holds when a file is imported. `None` when that is not known.
fn holds_on_import(test: &Expr) -> Option<bool> {
    match test {
        Expr::BooleanLiteral(value) => Some(value.value),
        Expr::NumberLiteral(number) => match &number.value {
            Number::Int(value) => Some(*value != 0),
            _ => None,
        },
        Expr::UnaryOp(not) if not.op == UnaryOp::Not => {
            holds_on_import(&not.operand).map(|holds| !holds)
        }
        Expr::BoolOp(both) => {
            let decides = both.op == BoolOp::Or;
            let parts: Vec<_> = both.values.iter().map(holds_on_import).collect();
            if parts.contains(&Some(decides)) {
                Some(decides)
            } else {
                parts.iter().all(Option::is_some).then_some(!decides)
            }
        }
        Expr::Compare(compare) => {
            let has = |wanted: fn(&Expr) -> bool| compare.operands.iter().any(wanted);
            let is_main = has(|side| last_name(side) == Some("__name__"))
                && has(|side| {
                    side.as_string_literal_expr()
                        .is_some_and(|text| text.value.to_str() == "__main__")
                });
            match &*compare.ops {
                [CmpOp::Eq] if is_main => Some(false),
                [CmpOp::NotEq] if is_main => Some(true),
                _ => None,
            }
        }
        _ => (last_name(test) == Some("TYPE_CHECKING")).then_some(false),
    }
}

/// Which file imports which. Each file has a number, in the order of their paths.
struct Graph<'a> {
    files: Vec<&'a str>,
    numbers: BTreeMap<&'a str, usize>,
    imports: Vec<BTreeSet<usize>>,
    imported_by: Vec<BTreeSet<usize>>,
}

impl<'a> Graph<'a> {
    /// Keeps only the imports that may be in a cycle.
    fn of(imports: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        // Ruff has a rule for a file that imports itself.
        let pairs: Vec<_> = imports.filter(|(from, to)| from != to).collect();
        let files: BTreeSet<&str> = pairs.iter().flat_map(|&(from, to)| [from, to]).collect();
        let files = Vec::from_iter(files);
        let numbers: BTreeMap<_, _> = files.iter().copied().zip(0..).collect();
        let mut graph = Self {
            imports: vec![BTreeSet::new(); files.len()],
            imported_by: vec![BTreeSet::new(); files.len()],
            files,
            numbers,
        };
        for (from, to) in pairs {
            let (from, to) = (graph.numbers[from], graph.numbers[to]);
            graph.imports[from].insert(to);
            graph.imported_by[to].insert(from);
        }
        drop_ends(&mut graph.imports, &mut graph.imported_by);
        drop_ends(&mut graph.imported_by, &mut graph.imports);
        graph
    }

    /// For each file that leads back to `from`, the next one on the shortest way there. It stops once it
    /// knows this for all that `from` imports.
    fn ways_back(&self, from: usize) -> Vec<Option<usize>> {
        let mut next = vec![None; self.files.len()];
        let mut waiting = self.imports[from].clone();
        let mut queue = VecDeque::from([from]);
        while !waiting.is_empty()
            && let Some(file) = queue.pop_front()
        {
            for &importer in &self.imported_by[file] {
                if importer != from && next[importer].is_none() {
                    next[importer] = Some(file);
                    waiting.remove(&importer);
                    queue.push_back(importer);
                }
            }
        }
        next
    }

    /// Names the files of the cycle that starts with the import of `first` in `from`.
    fn message(&self, from: usize, first: usize, ways: &[Option<usize>]) -> String {
        let mut cycle = vec![from, first];
        while let Some(next) = cycle.last().and_then(|&last| ways[last]) {
            cycle.push(next);
        }
        let mut files: Vec<&str> = cycle.iter().map(|&file| self.files[file]).collect();
        let left_out = files.len().saturating_sub(MOST_SHOWN);
        let more = format!("{left_out} more files");
        // Leaving out one would save nothing.
        if left_out > 1 {
            let start = MOST_SHOWN / 2;
            files.splice(start..start + left_out, [more.as_str()]);
        }
        format!("this import is part of a cycle: {}", files.join(" -> "))
    }
}

/// Takes every file that leads nowhere out of what leads to it, and then those that lead nowhere without it.
/// What is left is in a cycle or leads to one. `back` is the same graph the other way around.
fn drop_ends(onward: &mut [BTreeSet<usize>], back: &mut [BTreeSet<usize>]) {
    let mut ends: Vec<usize> = (0..onward.len())
        .filter(|&file| onward[file].is_empty())
        .collect();
    while let Some(end) = ends.pop() {
        for before in std::mem::take(&mut back[end]) {
            onward[before].remove(&end);
            if onward[before].is_empty() {
                ends.push(before);
            }
        }
    }
}
