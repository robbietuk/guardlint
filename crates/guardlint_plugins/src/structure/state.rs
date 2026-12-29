//! What a module holds and its functions change.

use std::collections::BTreeMap;

use guardlint_core::ast::visitor::{Visitor, walk_expr, walk_stmt};
use guardlint_core::ast::{Expr, ExprName, Stmt};
use guardlint_core::{FileContext, Ranged, Reporter, Rule, RuleInfo, TextRange};

use super::statements;
use crate::{describe, off_by_default};

/// Everything that can be changed in place inherits from one of these: `dict`, `list`, `set`, `deque`,
/// `WeakSet` and so on.
const CONTAINERS: [&str; 3] = [
    "typing.MutableMapping",
    "typing.MutableSequence",
    "typing.MutableSet",
];

/// The methods that change such an object.
const CHANGES: [&str; 23] = [
    "add",
    "append",
    "appendleft",
    "clear",
    "difference_update",
    "discard",
    "extend",
    "extendleft",
    "insert",
    "intersection_update",
    "move_to_end",
    "pop",
    "popitem",
    "popleft",
    "remove",
    "reverse",
    "rotate",
    "setdefault",
    "sort",
    "subtract",
    "symmetric_difference_update",
    "update",
    "__setitem__",
];

pub(super) struct ModuleState {
    info: RuleInfo,
    classes: Vec<String>,
}

impl ModuleState {
    pub(super) fn new() -> Self {
        Self {
            info: off_by_default(describe(
                "no-module-state",
                "Bans changing a module's list, dictionary or set from inside a function.",
                "Keep it in an object that the program creates and hands to the code that needs it, so that each test \
                 can have its own. For the results of a function, `functools.cache` will do. `global`, a class attribute, \
                 or a new class with one object of it at the top of the module shares it just the same, so none of \
                 these is a fix. If the whole program has to share it, as with a list that decorators fill, say why \
                 in an exception, and what empties it between tests.",
                &[
                    "_cache: dict[int, User] = {}\ndef remember(user: User) -> None:\n    _cache[user.id] = user",
                    "SEEN = set()\nclass A:\n    def f(self, x):\n        if x in SEEN:\n            return\n        SEEN.add(x)",
                    "from collections import defaultdict\n_handlers = defaultdict(list)\ndef on(name, f):\n    _handlers[name].append(f)",
                    "import collections as c\n_queue = c.deque()\ndef f():\n    return _queue.popleft()",
                    "COUNTS = {'a': 0}\nasync def f(x):\n    COUNTS[x] += 1",
                    "try:\n    JOBS = [1]\nexcept OSError:\n    pass\ndef f():\n    def g():\n        del JOBS[0]\n    return g",
                    "JOBS = []\nadd = lambda x: JOBS.append(x)",
                    "from weakref import WeakKeyDictionary\nLOCKS = WeakKeyDictionary()\ndef f(x):\n    return LOCKS.setdefault(x, 1)",
                    "from collections.abc import MutableMapping\nNAMES: MutableMapping[str, str] = {}\ndef f(x):\n    NAMES.update(x)",
                ],
                &[
                    "class UserCache:\n    def __init__(self) -> None:\n        self._users: dict[int, User] = {}\n    def remember(self, user: User) -> None:\n        self._users[user.id] = user",
                    "SIZES = {'a': 1}\ndef f(x):\n    return SIZES[x]",
                    // This runs once, when the module is imported.
                    "SIZES = {}\nfor name in ('a', 'b'):\n    SIZES[name] = len(name)\nSIZES.update(c=1)",
                    "NAMES = []\ndef f(x):\n    NAMES = []\n    NAMES.append(x)\n    return NAMES",
                    "NAMES = []\ndef f(NAMES):\n    NAMES.append(1)",
                    "class Log:\n    def append(self, x): ...\nLOG = Log()\ndef f(x):\n    LOG.append(x)",
                    "SIZES = {'a': 1}\ndef f(x):\n    sizes = dict(SIZES)\n    sizes[x] = 1\n    return sizes",
                ],
            )),
            classes: CONTAINERS.map(String::from).to_vec(),
        }
    }
}

impl Rule for ModuleState {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn classes(&self) -> &[String] {
        &self.classes
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let mut held: BTreeMap<&str, Vec<&Stmt>> = BTreeMap::new();
        for stmt in statements(&file.module().body) {
            if let Some(name) = assigned(stmt) {
                held.entry(&name.id).or_default().push(stmt);
            }
        }
        if held.is_empty() {
            return;
        }
        let mut changes = Changes::default();
        changes.visit_body(&file.module().body);
        let mut reported = Vec::new();
        for (changed, function) in changes.found {
            let Some(name) = changed.as_name_expr().map(|name| name.id.as_str()) else {
                continue;
            };
            let Some(statements) = held.get(name) else {
                continue;
            };
            let is_container = |class: &String| file.may_be(changed, class);
            if reported.contains(&name) || !self.classes.iter().any(is_container) {
                continue;
            }
            let from = file.defined_at(changed);
            let is_from =
                |stmt: &&&Stmt| from.iter().flatten().any(|at| overlap(stmt.range(), *at));
            // A function can have a variable with the same name.
            if let Some(target) = statements
                .iter()
                .find(is_from)
                .and_then(|stmt| assigned(stmt))
            {
                reported.push(name);
                let by =
                    function.map_or("a lambda".to_string(), |function| format!("`{function}`"));
                report.report(
                    target,
                    format!("`{name}` is shared by all code, and {by} changes it"),
                );
            }
        }
    }
}

fn overlap(one: TextRange, other: TextRange) -> bool {
    one.intersect(other).is_some_and(|both| !both.is_empty())
}

/// The name that a statement gives a value.
fn assigned(stmt: &Stmt) -> Option<&ExprName> {
    match stmt {
        Stmt::Assign(assign) => assign.targets.first()?.as_name_expr(),
        Stmt::AnnAssign(assign) if assign.value.is_some() => assign.target.as_name_expr(),
        _ => None,
    }
}

/// The names whose value a function changes in place, each with the name of the function.
#[derive(Default)]
struct Changes<'a> {
    /// The functions around the code, with `None` for a lambda.
    inside: Vec<Option<&'a str>>,
    found: Vec<(&'a Expr, Option<&'a str>)>,
}

impl<'a> Changes<'a> {
    fn note(&mut self, mut changed: &'a Expr) {
        // `NAMES[key].append(x)` changes what `NAMES` holds.
        while let Expr::Subscript(part) = changed {
            changed = &part.value;
        }
        if changed.is_name_expr()
            && let Some(function) = self.inside.last()
        {
            self.found.push((changed, *function));
        }
    }
}

impl<'a> Visitor<'a> for Changes<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::FunctionDef(function) = stmt {
            self.inside.push(Some(&function.name));
            walk_stmt(self, stmt);
            self.inside.pop();
        } else {
            walk_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Lambda(_) => {
                self.inside.push(None);
                walk_expr(self, expr);
                self.inside.pop();
                return;
            }
            Expr::Subscript(part) if !part.ctx.is_load() => self.note(&part.value),
            Expr::Call(call) => {
                if let Expr::Attribute(method) = &*call.func
                    && CHANGES.contains(&method.attr.as_str())
                {
                    self.note(&method.value);
                }
            }
            _ => {}
        }
        walk_expr(self, expr);
    }
}
