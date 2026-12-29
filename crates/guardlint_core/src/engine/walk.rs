//! The walk through one file that every rule shares.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use ruff_python_parser::{Mode, parse_parenthesized_expression_range};

use super::{Checker, last_part};
use crate::ast::visitor::{Visitor, walk_expr, walk_stmt, walk_type_param};
use crate::ast::{
    Expr, ExprAttribute, ExprBinOp, ExprCall, ExprName, ExprStringLiteral, ExprSubscript, Operator,
    Stmt, StmtFunctionDef, StmtImportFrom, TypeParam,
};
use crate::context::{FileContext, Reporter, Types};
use crate::imports::{ImportFinder, binding, names_that_may_be_bound, words};
use crate::operators::{self, Called};
use crate::replaced::reads_from_star;
use crate::rule::{Resolution, Target, UnknownObject, Use};
use crate::semantic::{
    AttributeUse, Bindings, Brackets, FileTypeSource, OpenFile, Read, Resolver, attribute_of,
    first_name,
};
use crate::source::too_deep;
use crate::{Ranged, TextRange, TextSize};

/// Types in quotes are shorter than this many bytes, give or take a very rare one.
const LONG_STRING: usize = 2000;

/// What imports bring into the file under one name.
#[derive(Clone)]
pub(super) struct Import {
    /// The full name of what it holds: `xml` after `import xml.etree`.
    stands_for: String,
    /// The full name of what the statement asks for: `xml.etree` in that example.
    asks_for: String,
    /// Each place in the file that imports this under the same name, in order.
    ranges: Vec<TextRange>,
}

impl Import {
    fn is_star(&self) -> bool {
        self.asks_for.ends_with('*')
    }
}

/// The single pass over one file that serves every rule.
pub(super) struct Walk<'a, 'db> {
    pub(super) checker: &'a Checker,
    pub(super) resolver: &'a Resolver<'db>,
    pub(super) open: &'a OpenFile<'db>,
    pub(super) file: &'a FileContext<'a>,
    pub(super) stmt_rules: &'a [usize],
    pub(super) expr_rules: &'a [usize],
    pub(super) active: &'a [bool],
    pub(super) reporters: &'a mut [Reporter],
    /// Names imported from another module that turned out to be targets.
    pub(super) aliases: Rc<HashMap<&'a str, Vec<usize>>>,
    pub(super) stars: Vec<&'a StmtImportFrom>,
    /// Names that the star imports were asked for already.
    pub(super) starred: HashSet<&'a str>,
    /// What each imported name stands for, for code and packages that ty can't resolve. There
    /// can be several, as in `try: import ujson as json`, `except ImportError: import json`.
    pub(super) imports: Rc<HashMap<&'a str, Vec<Import>>>,
    pub(super) reads_from_star: RefCell<ReadsFromStar<'a>>,
    /// The names that the file binds, once they are needed.
    pub(super) bound: OnceCell<HashSet<&'a str>>,
    /// The call being visited, until its function has been looked at.
    pub(super) call: Option<&'a ExprCall>,
    /// An expression that is awaited or the like, and the method that what it gives needs for that: one of
    /// [`crate::semantic::WAITED_FOR`].
    pub(super) needs: Option<(TextRange, &'static str)>,
    /// The first name in the last `@size.setter`. That is a part of defining `size`, not a use of it.
    pub(super) in_setter: Option<TextRange>,
    /// Whether a string here is a type in quotes, going by the syntax alone. Without `wants_types`, that is
    /// all it says: brackets without a string in them, as in `list[object]`, don't change it.
    pub(super) in_type: bool,
    /// Whether a rule asks if a name is a type.
    pub(super) wants_types: bool,
    /// Whether this is the code inside such a string.
    pub(super) in_string: bool,
    /// Set inside a string that ty did not read, although it is a type.
    pub(super) unread: Option<Unread<'a>>,
}

#[derive(Clone, Copy)]
pub(super) struct Unread<'a> {
    string: &'a ExprStringLiteral,
    /// The targets reported so far. All are reported at the string, so once each is enough.
    sent: &'a RefCell<BTreeSet<usize>>,
}

impl<'a, 'db> Walk<'a, 'db> {
    /// Reads every import first, since a function may use one that comes later in the file.
    pub(super) fn read_imports(&mut self) {
        let names = &self.checker.names;
        if names.all.is_empty() {
            return;
        }
        let mut finder = ImportFinder::default();
        finder.visit_body(&self.file.module().body);
        for import in finder.plain {
            for alias in &import.names {
                let full = alias.name.as_str();
                self.see_module(full, alias.range());
                let (bound, stands_for) = binding(alias);
                self.see_import(bound, alias.range(), stands_for, full);
            }
        }
        for import in finder.from {
            let absolute = if import.level == 0 {
                import.module.as_ref().map(ToString::to_string)
            } else {
                self.resolver.module_name(self.open, import)
            };
            if let Some(module) = &absolute {
                self.see_module(module, import.range());
            }
            for alias in &import.names {
                let symbol = alias.name.as_str();
                let bound = alias.asname.as_ref().map_or(symbol, |name| name.as_str());
                if let Some(module) = &absolute {
                    let full = format!("{module}.{symbol}");
                    // `from xml import etree` imports a module too. Skip it when `xml` was
                    // reported already.
                    for &id in &names.modules {
                        let banned = &names.all[id];
                        if self.imports_module(banned, &full)
                            && !self.imports_module(banned, module)
                        {
                            self.send(id, alias.range(), Resolution::Definition, None);
                        }
                    }
                    self.see_import(
                        bound,
                        alias.range(),
                        if symbol == "*" { module } else { &full },
                        &full,
                    );
                }
                if names.all_symbols.is_empty() {
                    continue;
                }
                if symbol == "*" {
                    self.stars.push(import);
                    continue;
                }
                let found = self
                    .resolver
                    .import_is(self.open, import, symbol, &names.all_symbols);
                if !found.is_empty() {
                    Rc::make_mut(&mut self.aliases)
                        .entry(bound)
                        .or_default()
                        .extend(found);
                }
            }
        }
        for import in Rc::make_mut(&mut self.imports).values_mut().flatten() {
            import.ranges.sort_unstable_by_key(Ranged::start);
        }
    }

    /// Whether anything in the file may give `name` another meaning than the builtin.
    fn may_bind(&self, name: &ExprName) -> bool {
        self.in_string
            || !self.stars.is_empty()
            || self.imports.contains_key("*")
            || self
                .bound
                .get_or_init(|| names_that_may_be_bound(self.file.module()))
                .contains(name.id.as_str())
    }

    /// Asks each star import whether it brings `name`, and what that is. The module it reads from
    /// may have imported a target under this name.
    fn see_starred(&mut self, name: &'a str) {
        let targets = &self.checker.names.all_symbols;
        if self.stars.is_empty() || targets.is_empty() || !self.starred.insert(name) {
            return;
        }
        for import in &self.stars {
            let found = self.resolver.import_is(self.open, import, name, targets);
            if !found.is_empty() {
                Rc::make_mut(&mut self.aliases)
                    .entry(name)
                    .or_default()
                    .extend(found);
            }
        }
    }

    /// Asks for every word of a string that may be a type in quotes.
    fn see_starred_in(&mut self, text: &'a str) {
        let is_code = |text: &str| {
            parse_parenthesized_expression_range(text, TextRange::up_to(TextSize::of(text))).is_ok()
        };
        if !self.stars.is_empty() && text.len() <= LONG_STRING && is_code(text) {
            for word in words(text) {
                self.see_starred(word);
            }
        }
    }

    /// Reports `importlib.import_module("subprocess")` and `__import__("subprocess")` like the
    /// import statement. A name that is not written out can't be known.
    fn see_import_call(&mut self, call: &'a ExprCall) {
        let names = &self.checker.names;
        if self.in_string || (names.modules.is_empty() && names.by_import.is_empty()) {
            return;
        }
        let text_of = |name, position| match call.arguments.find_argument_value(name, position) {
            Some(Expr::StringLiteral(text)) => Some(text.value.to_str()),
            _ => None,
        };
        let Some(module) = text_of("name", 0) else {
            return;
        };
        // `__import__("xml", {}, {}, [], 1)` is about a module beside this file.
        let level = call.arguments.find_argument_value("level", 4);
        if level.is_some_and(|level| self.file.text(level) != "0") {
            return;
        }
        let Some(function) = Dotted::read(&call.func) else {
            return;
        };
        let is_builtin = (function.root.id.as_str() == "__import__"
            && function.rest.is_empty()
            && matches!(self.bindings(&function), Bindings::Unknown))
            || self.is_imported(&function, "importlib.__import__")
            || self.is_imported(&function, "builtins.__import__");
        if is_builtin {
            // As in `from xml import etree`.
            let from = call.arguments.find_argument_value("fromlist", 3);
            let listed = match from {
                Some(Expr::List(list)) => &*list.elts,
                Some(Expr::Tuple(tuple)) => &*tuple.elts,
                _ => &[],
            };
            let listed = listed.iter().filter_map(Expr::as_string_literal_expr);
            let inside: Vec<String> = listed
                .map(|name| format!("{module}.{}", name.value.to_str()))
                .collect();
            let all: Vec<&str> = std::iter::once(module)
                .chain(inside.iter().map(String::as_str))
                .collect();
            self.see_modules(&all, call.range());
        } else if self.is_imported(&function, "importlib.import_module") {
            // Each dot after the first goes up from the package.
            let inside = module.trim_start_matches('.');
            let dots = module.len() - inside.len();
            let mut package = text_of("package", 1).unwrap_or_default();
            for _ in 1..dots {
                package = package.rsplit_once('.').map_or("", |(parent, _)| parent);
            }
            if dots == 0 {
                self.see_module(module, call.range());
            } else if !package.is_empty() {
                self.see_module(&format!("{package}.{inside}"), call.range());
            }
        }
    }

    fn see_import(&mut self, bound: &'a str, range: TextRange, stands_for: &str, asks_for: &str) {
        let all = Rc::make_mut(&mut self.imports).entry(bound).or_default();
        if let Some(same) = all
            .iter_mut()
            .find(|import| import.stands_for == stands_for && import.asks_for == asks_for)
        {
            same.ranges.push(range);
        } else {
            all.push(Import {
                stands_for: stands_for.to_string(),
                asks_for: asks_for.to_string(),
                ranges: vec![range],
            });
        }
    }

    fn see_module(&mut self, module: &str, range: TextRange) {
        self.see_modules(&[module], range);
    }

    /// Reports each target once, however many of the modules it covers.
    fn see_modules(&mut self, modules: &[&str], range: TextRange) {
        let names = &self.checker.names;
        let installed = names.modules.iter().map(|id| (id, Resolution::Definition));
        let missing = names
            .by_import
            .values()
            .map(|id| (id, Resolution::ImportName));
        for (&id, resolution) in installed.chain(missing) {
            let banned = &names.all[id];
            if modules
                .iter()
                .any(|module| self.imports_module(banned, module))
            {
                self.send(id, range, resolution, None);
            }
        }
    }

    /// Whether importing `module` here imports `banned`, also when `banned` is another name of its file.
    fn imports_module(&self, banned: &str, module: &str) -> bool {
        covers_module(banned, module) || self.resolver.is_other_name(self.open, module, banned)
    }

    fn send(
        &mut self,
        id: usize,
        range: TextRange,
        resolution: Resolution,
        call: Option<&'a ExprCall>,
    ) {
        for &(rule, index) in &self.checker.names.wanted_by[id] {
            let target: &Target = &self.checker.rules[rule].rule.targets()[index];
            if !self.active[rule] {
                continue;
            }
            let found = Use {
                target,
                range,
                resolution,
                call,
                candidates: &[],
                is_type: self.in_type,
            };
            self.checker.rules[rule]
                .rule
                .on_use(self.file, &found, &mut self.reporters[rule]);
        }
    }

    /// Sends an attribute that may be any of the targets `ids`. `found` has those in each of the types
    /// that a type variable stands for, and those that were sent already, whose rules need no more.
    /// `doubt` says why it may be something else.
    fn send_possible(
        &mut self,
        ids: &[usize],
        doubt: Resolution,
        object: &Expr,
        found: &AttributeUse,
        range: TextRange,
        call: Option<&'a ExprCall>,
    ) {
        let wanted_by = &self.checker.names.wanted_by;
        let in_types = &found.in_types;
        // A rule that bans it in every one of the types is right in any case.
        let is_certain = |rule: usize| {
            let wants = |&id: &usize| wanted_by[id].iter().any(|&(other, _)| other == rule);
            !in_types.is_empty() && in_types.iter().all(|ids| ids.iter().any(wants))
        };
        let has_sent = |rule: usize| {
            let mut sent = found.targets.iter().flat_map(|&id| &wanted_by[id]);
            sent.any(|&(other, _)| other == rule)
        };
        // A module is not an object of a class that has the method.
        let is_module = OnceCell::new();
        let mut wanted: BTreeMap<usize, Vec<&Target>> = BTreeMap::new();
        for &id in ids {
            for &(rule, index) in &wanted_by[id] {
                let target: &Target = &self.checker.rules[rule].rule.targets()[index];
                let is_sent = self.active[rule]
                    && !has_sent(rule)
                    && if is_certain(rule) {
                        in_types.iter().flatten().any(|&other| other == id)
                    } else {
                        match target.unknown {
                            UnknownObject::Ignore => false,
                            UnknownObject::Likely => {
                                self.is_likely(id, call)
                                    && !is_module.get_or_init(|| self.is_imported_module(object))
                            }
                            UnknownObject::Report => true,
                        }
                    };
                if is_sent {
                    wanted.entry(rule).or_default().push(target);
                }
            }
        }
        for (rule, candidates) in wanted {
            let resolution = if is_certain(rule) {
                Resolution::Definition
            } else {
                doubt
            };
            for target in &candidates {
                let found = Use {
                    target,
                    range,
                    resolution,
                    call,
                    candidates: &candidates,
                    is_type: self.in_type,
                };
                self.checker.rules[rule]
                    .rule
                    .on_use(self.file, &found, &mut self.reporters[rule]);
            }
        }
    }

    /// See [`UnknownObject::Likely`].
    fn is_likely(&self, id: usize, call: Option<&ExprCall>) -> bool {
        self.checker.names.in_classes[id]
            && !self.needs.is_some_and(|(range, method)| {
                call.is_some_and(|call| call.range() == range) && self.resolver.lacks(id, method)
            })
    }

    /// Whether a look at the code for any version of Python may say more about `object.method`.
    ///
    /// Not for `Name[...]`, unless the name is a variable of a function. It may well be a type, and
    /// ty can hang on types that refer to each other. Bans on `type.__getitem__` need the look.
    fn may_look_again(&self, object: &Expr, method: &str, candidates: &[usize]) -> bool {
        self.open.may_be_for_another_version(object)
            && (method != "__getitem__"
                || self.open.is_of_function(object)
                || candidates
                    .iter()
                    .any(|&id| self.resolver.is_of_form(id) || self.resolver.is_of_metaclass(id)))
    }

    /// Looks for targets that an operator calls, such as `str.__mod__` in `text % value`.
    #[inline(never)]
    fn look_up_operators(&mut self, at: &'a Expr, called: Vec<Called<'a>>) {
        // In a type, `int | None` and `list[int]` call nothing that a rule could mean.
        if self.in_type || self.in_string || self.unread.is_some() {
            return;
        }
        for Called { object, method } in called {
            let Some(candidates) = self.checker.names.symbols.get(method) else {
                continue;
            };
            // ty looks attributes up from code, so ask as if the method were named.
            let question = attribute_of(object, method);
            // `list[int]` would be a method of the class of the class. Working out its type can take long.
            let by_name = (method == "__getitem__"
                && !candidates.iter().any(|&id| self.resolver.is_of_form(id)))
            .then(|| {
                self.resolver
                    .metaclass_attribute_by_name(self.open, &question, candidates)
            })
            .flatten();
            let mut is_class = by_name.is_some() || self.open.is_class(object);
            let mut found = by_name.unwrap_or_else(|| {
                if is_class {
                    self.resolver
                        .metaclass_attribute_is(self.open, &question, candidates)
                } else {
                    AttributeUse::default()
                }
            });
            let is_in_doubt = if is_class {
                // Asking more about a class than its name says can hang too.
                found.targets.is_empty()
                    && (found.may_be_inherited || !found.in_some_types(candidates).is_empty())
                    && self.may_look_again(object, method, candidates)
            } else {
                self.may_look_again(object, method, candidates)
                    && (self.open.is_unknown(object)
                        || self.open.is_unreachable(object)
                        || self.resolver.is_partly_unknown(self.open, object))
            };
            if is_in_doubt
                && let Some((resolver, open)) =
                    self.resolver.for_any_version(self.open, object, candidates)
            {
                is_class = open.is_class(object);
                if is_class {
                    found = resolver.metaclass_attribute_is(open, &question, candidates);
                }
            }
            if is_class {
                for &id in &found.targets {
                    self.send(id, at.range(), Resolution::Definition, None);
                }
                let possible = found.in_some_types(candidates);
                let doubt = Resolution::SomeTypes;
                self.send_possible(&possible, doubt, object, &found, at.range(), None);
                continue;
            }
            self.look_up_attribute(at, &question, candidates, None, true);
        }
    }

    fn look_up(&mut self, expr: &'a Expr, call: Option<&'a ExprCall>) {
        if let Some(unread) = self.unread {
            self.look_up_unread(expr, unread);
            return;
        }
        if self.in_setter == Some(expr.range()) {
            return;
        }
        let names = &self.checker.names;
        match expr {
            Expr::Name(name) if name.ctx.is_load() => {
                self.see_starred(name.id.as_str());
                // Resolving is the slow part, so only try names that could be a target.
                let mut candidates = names
                    .symbols
                    .get(name.id.as_str())
                    .cloned()
                    .unwrap_or_default();
                if let Some(more) = self.aliases.get(name.id.as_str()) {
                    candidates.extend(more);
                    candidates.sort_unstable();
                    candidates.dedup();
                }
                if !candidates.is_empty() {
                    for id in
                        self.resolver
                            .name_is(self.open, name, &candidates, self.read(), || {
                                self.may_bind(name)
                            })
                    {
                        self.send(id, expr.range(), Resolution::Definition, call);
                    }
                }
                // `from os import *` brings in `path` without naming it.
                if let Some(modules) = names.submodules.get(name.id.as_str())
                    && self.imports.contains_key("*")
                    && !self.imports.contains_key(name.id.as_str())
                {
                    for &id in modules {
                        if self.open.name_is_module(name, &names.all[id]) {
                            self.send(id, expr.range(), Resolution::Definition, None);
                        }
                    }
                }
            }
            // Assigning to `os.environ`, or deleting it, is a use too.
            Expr::Attribute(attribute) => {
                if let Some(candidates) = names.symbols.get(attribute.attr.as_str()) {
                    self.look_up_attribute(expr, attribute, candidates, call, false);
                }
                if attribute.ctx.is_load() {
                    self.look_up_renamed(expr, attribute, call);
                }
                if let Some(candidates) = names.submodules.get(attribute.attr.as_str()) {
                    self.look_up_module(expr, attribute, candidates);
                }
            }
            _ => return,
        }
        if !names.by_import.is_empty()
            && let Some(dotted) = Dotted::read(expr)
        {
            let mut found: Vec<usize> = self
                .missing_names(&dotted)
                .filter(|(ids, import)| !ids.is_empty() && self.may_hold(&dotted, import))
                .flat_map(|(ids, _)| ids.to_vec())
                .collect();
            found.sort_unstable();
            found.dedup();
            for id in found {
                self.send(id, expr.range(), Resolution::ImportName, call);
            }
        }
    }

    fn run_rules(&mut self, expr: &Expr) {
        for &rule in self.expr_rules {
            self.checker.rules[rule]
                .rule
                .on_expr(self.file, expr, &mut self.reporters[rule]);
        }
    }

    fn is_type_alias(&self, annotation: &Expr) -> bool {
        self.names_by_text(annotation).iter().any(|name| {
            name.rsplit_once('.')
                .is_some_and(|(module, last)| is_typing(module) && last == "TypeAlias")
        })
    }

    /// Looks inside a string if it may be a type that names a target.
    #[inline(never)]
    fn look_in_string(&mut self, string: &'a ExprStringLiteral) {
        let text = string.value.to_str();
        self.see_starred_in(text);
        // Asking ty is slow, so first rule out what needs no types: most strings are text.
        if !self.may_name_target(text) {
            return;
        }
        // A quoted `*args: "*tuple[int, ...]"` is not an expression on its own.
        let text = text.trim();
        let text = text.strip_prefix('*').unwrap_or(text);
        let parse =
            || parse_parenthesized_expression_range(text, TextRange::up_to(TextSize::of(text)));
        // Parsing a long string is slow, so ty has to say that it is code first. Code that nests too
        // deeply can't be read without running out of stack.
        if (text.len() <= LONG_STRING && parse().is_err())
            || too_deep(text, Mode::ParenthesizedExpression).is_some()
        {
            return;
        }
        if self.unread.is_none()
            && let Some((inside, open)) = self.open.enter_type(string)
        {
            let may_be =
                |expr: &Expr, class: &str| self.checker.may_be(self.resolver, &open, expr, class);
            let catches = |caught: Option<&Expr>, named: &str, docstring: &ExprStringLiteral| {
                self.resolver.catches(&open, caught, named, docstring)
            };
            let file = FileContext::new(
                &self.checker.root,
                self.file.path(),
                self.file.source(),
                self.file.module(),
                self.file.tokens(),
                open.lines.clone(),
                Types {
                    of_file: &open,
                    may_be: &may_be,
                    catches: &catches,
                },
                self.file.active(),
            );
            self.inside(&open, &file, None).visit_expr(inside.expr());
        } else if self.in_type
            && let Ok(parsed) = parse()
        {
            // ty skips code that never runs, and strings such as `r"Any"` and `"A" "ny"`.
            let sent = RefCell::default();
            let unread = self.unread.unwrap_or(Unread {
                string,
                sent: &sent,
            });
            let mut walk = self.inside(self.open, self.file, Some(unread));
            walk.visit_expr(parsed.expr());
        }
    }

    /// [`Self::look_up`] without types: by scope for a name, and by imports for `typing.Any`.
    fn look_up_unread(&mut self, expr: &Expr, unread: Unread) {
        let names = &self.checker.names;
        let imported = self.names_by_text(expr);
        let dotted = Dotted::read(expr);
        let missing = dotted.iter().flat_map(|dotted| self.missing_names(dotted));
        let missing = missing.flat_map(|(ids, _)| ids.to_vec()).collect();
        let found = match expr {
            Expr::Name(name) => {
                self.resolver
                    .name_in_string_is(self.open, name, unread.string, &names.all_symbols)
            }
            Expr::Attribute(_) => {
                let mut symbols = names.all_symbols.clone();
                symbols.retain(|&id| imported.contains(&names.all[id]));
                symbols.extend(imported.iter().flat_map(|name| self.renamed(name)));
                symbols
            }
            _ => return,
        };
        let modules = self.modules_by_text(expr);
        for (ids, resolution) in [
            (found, Resolution::Definition),
            (modules, Resolution::Definition),
            (missing, Resolution::ImportName),
        ] {
            for id in ids {
                if unread.sent.borrow_mut().insert(id) {
                    self.send(id, unread.string.range(), resolution, None);
                }
            }
        }
    }

    /// Banned modules that are reached through their package, going by imports. Those that an
    /// import names were reported there.
    fn modules_by_text(&self, expr: &Expr) -> Vec<usize> {
        let names = &self.checker.names;
        let Some(dotted) = Dotted::read(expr) else {
            return Vec::new();
        };
        let modules = names.modules.iter().copied();
        modules
            .filter(|&id| {
                let banned = &names.all[id];
                let mut reached = self
                    .imported_names(&dotted)
                    .filter(|(name, _)| name == banned)
                    .peekable();
                reached.peek().is_some()
                    && reached.all(|(_, import)| !covers_module(banned, &import.asks_for))
            })
            .collect()
    }

    /// Visits an expression where a string would be a type.
    fn visit_type(&mut self, expr: &'a Expr) {
        let before = std::mem::replace(&mut self.in_type, true);
        self.visit_expr(expr);
        self.in_type = before;
    }

    /// Visits what is inside an expression, keeping track of where a string would be a type.
    fn walk_inside(&mut self, expr: &'a Expr) {
        let before = self.in_type;
        match expr {
            Expr::Subscript(subscript) => {
                if let Some(brackets) = self.brackets(subscript) {
                    self.walk_brackets(subscript, brackets);
                    return;
                }
            }
            Expr::BinOp(union) if self.wants_types && self.is_union(union) => self.in_type = true,
            Expr::Attribute(_)
            | Expr::BinOp(_)
            | Expr::List(_)
            | Expr::Starred(_)
            | Expr::Tuple(_) => {}
            _ => self.in_type = false,
        }
        if let Expr::Call(call) = expr
            && let Some(types) = self.types_in_call(call)
        {
            self.walk_typing_call(call, types);
        } else {
            walk_expr(self, expr);
        }
        self.in_type = before;
    }

    #[inline(never)]
    fn walk_typing_call(&mut self, call: &'a ExprCall, types: &TypesInCall) {
        self.visit_expr(&call.func);
        for (index, argument) in call.arguments.args.iter().enumerate() {
            self.in_type = types.positions.contains(&index);
            self.visit_expr(argument);
        }
        for keyword in &call.arguments.keywords {
            let name = keyword.arg.as_ref();
            self.in_type = name.is_some_and(|name| types.keywords.contains(&name.as_str()));
            self.visit_expr(&keyword.value);
        }
    }

    /// Which arguments of a call are types, going by imports. ty misses some, such as `cast` in a
    /// decorator.
    fn types_in_call(&self, call: &ExprCall) -> Option<&'static TypesInCall> {
        let first = match &*call.func {
            Expr::Name(name) => name,
            Expr::Attribute(attribute) => attribute.value.as_name_expr()?,
            _ => return None,
        };
        // Nearly every call stops here, before anything is copied.
        [first.id.as_str(), "*"]
            .iter()
            .filter_map(|bound| self.imports.get(bound))
            .flatten()
            .find(|import| import.stands_for.starts_with("typing"))?;
        self.names_by_text(&call.func).iter().find_map(|name| {
            let (module, function) = name.rsplit_once('.')?;
            TYPES_IN_CALLS
                .iter()
                .find(|call| is_typing(module) && call.function == function)
        })
    }

    /// Whether this is a union with a target in it, as in `object | None`. A class before or after `|`
    /// makes one.
    fn is_union(&self, union: &ExprBinOp) -> bool {
        // What ty did not read has no place of its own in the file.
        union.op == Operator::BitOr
            && self.unread.is_none()
            && [&*union.left, &*union.right].into_iter().any(|side| {
                (side.is_name_expr() || side.is_attribute_expr())
                    && self.may_name_target(self.file.text(side))
                    && self.open.is_class(side)
            })
    }

    /// What the brackets hold, or `None` when that makes no difference for what is in them.
    #[inline(never)]
    fn brackets(&mut self, subscript: &'a ExprSubscript) -> Option<Brackets> {
        // What ty did not read has no place of its own in the file, and ty knows nothing about it.
        let unread = self.unread.is_some();
        if !unread {
            let text = self.file.text(&*subscript.slice);
            self.see_starred_in(text);
            let may_matter = self.wants_types || text.contains(['"', '\'']);
            if !may_matter || !self.may_name_target(text) {
                return None;
            }
        }
        for name in self.names_by_text(&subscript.value) {
            match name.rsplit_once('.') {
                Some((module, "Literal")) if is_typing(module) => return Some(Brackets::Values),
                Some((module, "Annotated")) if is_typing(module) => {
                    return Some(Brackets::TypeThenValues);
                }
                _ => {}
            }
        }
        Some(if unread {
            Brackets::Unknown
        } else {
            self.open.brackets(&subscript.value)
        })
    }

    #[inline(never)]
    fn walk_brackets(&mut self, subscript: &'a ExprSubscript, brackets: Brackets) {
        let before = self.in_type;
        self.visit_expr(&subscript.value);
        let arguments = match &*subscript.slice {
            Expr::Tuple(tuple) => {
                self.run_rules(&subscript.slice);
                &*tuple.elts
            }
            other => std::slice::from_ref(other),
        };
        for (index, argument) in arguments.iter().enumerate() {
            self.in_type = match brackets {
                Brackets::Types => true,
                Brackets::TypeThenValues => index == 0,
                Brackets::Values => false,
                Brackets::Unknown => before,
            };
            self.visit_expr(argument);
        }
        self.in_type = before;
    }

    /// The same walk, for the code inside a string.
    fn inside<'s>(
        &'s mut self,
        open: &'s OpenFile<'db>,
        file: &'s FileContext<'s>,
        unread: Option<Unread<'s>>,
    ) -> Walk<'s, 'db> {
        Walk {
            checker: self.checker,
            resolver: self.resolver,
            open,
            file,
            stmt_rules: &[],
            expr_rules: &[],
            active: self.active,
            reporters: self.reporters,
            aliases: self.aliases.clone(),
            stars: self.stars.clone(),
            starred: HashSet::new(),
            imports: self.imports.clone(),
            reads_from_star: RefCell::default(),
            bound: OnceCell::new(),
            call: None,
            needs: None,
            in_setter: None,
            in_type: true,
            wants_types: self.wants_types,
            in_string: true,
            unread,
        }
    }

    /// Whether any word in a string could lead to a target.
    fn may_name_target(&self, text: &str) -> bool {
        let names = &self.checker.names;
        let has_star = self.imports.contains_key("*");
        // Python reads some other letters as plain ones, so only plain text can be ruled out.
        !text.is_ascii()
            || words(text).any(|word| {
                names.symbols.contains_key(word)
                    || names.submodules.contains_key(word)
                    || self.aliases.contains_key(word)
                    || (!names.by_import.is_empty() && self.imports.contains_key(word))
                    || (has_star && names.by_import.keys().any(|name| last_part(name) == word))
            })
            || self.may_name_renamed(text)
    }

    /// Whether a string has something like `socket.error`, which leads to a target with another name.
    fn may_name_renamed(&self, text: &str) -> bool {
        let is_in_name = |letter: char| matches!(letter, '_' | '.') || letter.is_alphanumeric();
        !self.checker.names.all_symbols.is_empty()
            && text.split(|letter| !is_in_name(letter)).any(|dotted| {
                let Some(dot) = dotted.find('.') else {
                    return false;
                };
                let (name, rest) = dotted.split_at(dot);
                // What follows may be an attribute of the target. No real name has many more parts.
                let ends = rest.match_indices('.').skip(1).take(20).map(|(at, _)| at);
                ends.chain([rest.len()]).any(|end| {
                    self.names_from_imports(name, &rest[..end])
                        .any(|(full_name, _)| !self.renamed(&full_name).is_empty())
                })
            })
    }

    /// Looks for targets among `candidates`, whose last part is the attribute's name.
    fn look_up_attribute(
        &mut self,
        expr: &'a Expr,
        attribute: &ExprAttribute,
        candidates: &[usize],
        call: Option<&'a ExprCall>,
        by_operator: bool,
    ) {
        let object = &attribute.value;
        let mut found = self
            .resolver
            .attribute_is(self.open, attribute, candidates, by_operator);
        for &id in &found.targets {
            self.send(id, expr.range(), Resolution::Definition, call);
        }
        if !found.targets.is_empty() && found.in_types.is_empty() {
            return;
        }
        let (mut possible, mut doubt) = self
            .resolver
            .may_also_be(self.open, attribute, &found, candidates);
        // In code that runs, that is no reason for a finding, but code for another version of Python can tell.
        let is_ruled_out = possible.is_empty();
        if !possible.is_empty() {
            // ty gives code that never runs no type, but its imports still say what it means. The same
            // goes for `unittest.mock.patch` when this file only imports `unittest`.
            let dotted = if self.open.is_unreachable(object) || self.may_be_in_module(object) {
                Dotted::read(expr)
            } else {
                None
            };
            let imported: Vec<usize> = possible
                .extract_if(.., |id| {
                    let name = &self.checker.names.all[*id];
                    dotted
                        .as_ref()
                        .is_some_and(|dotted| self.is_imported(dotted, name))
                })
                .collect();
            for id in imported {
                self.send(id, expr.range(), Resolution::ImportName, call);
            }
        }
        // This comes last, and only for what is in doubt, so that it can't change what is certain. That is not
        // only an object with no known type: of a class with the base `Db`, after `Db = sqlite3.Connection`,
        // ty knows all but that base.
        let mut asked = if !self.may_look_again(object, attribute.attr.as_str(), candidates) {
            Vec::new()
        } else if !is_ruled_out {
            possible.clone()
        } else if self.resolver.is_partly_unknown(self.open, object) {
            candidates.to_vec()
        } else {
            Vec::new()
        };
        asked.retain(|id| !found.targets.contains(id));
        if !asked.is_empty()
            && !self.in_string
            && let Some((resolver, open)) = self.resolver.for_any_version(self.open, object, &asked)
        {
            let sent = std::mem::take(&mut found.targets);
            found = resolver.attribute_is(open, attribute, &asked, by_operator);
            for &id in &found.targets {
                self.send(id, expr.range(), Resolution::Definition, call);
            }
            if !found.targets.is_empty() && found.in_types.is_empty() {
                return;
            }
            (possible, doubt) = resolver.may_also_be(open, attribute, &found, &asked);
            // Knowing less there is no reason to doubt what was ruled out here.
            if is_ruled_out && doubt == Resolution::Unknown {
                return;
            }
            found.targets.extend(sent);
        }
        if !possible.is_empty() {
            self.send_possible(&possible, doubt, object, &found, expr.range(), call);
        }
    }

    /// Looks for targets that a module has under another name, as in `socket.error` for `OSError`.
    /// Asking ty for every attribute would take several times as long as all the rest, so the text of the
    /// imports has to say that it is one of a module.
    fn look_up_renamed(
        &mut self,
        expr: &'a Expr,
        attribute: &ExprAttribute,
        call: Option<&'a ExprCall>,
    ) {
        let is_imported = |name: &str| self.imports.contains_key(name);
        if self.checker.names.all_symbols.is_empty()
            || !first_name(expr).is_some_and(|name| is_imported(&name.id) || is_imported("*"))
        {
            return;
        }
        let Some(dotted) = Dotted::read(expr) else {
            return;
        };
        let unreachable = OnceCell::new();
        let mut ids: Vec<usize> = Vec::new();
        for (name, import) in self.imported_names(&dotted) {
            let renamed = self.renamed(&name);
            // ty gives code that never runs no type.
            if !renamed.is_empty()
                && (!unreachable.get_or_init(|| self.open.is_unreachable(&attribute.value))
                    || self.refers_to(&dotted, import))
            {
                ids.extend(renamed);
            }
        }
        if ids.is_empty() {
            return;
        }
        ids.sort_unstable();
        ids.dedup();
        let resolution = if unreachable.get() == Some(&true) {
            Resolution::ImportName
        } else {
            let found = self
                .resolver
                .attribute_is(self.open, attribute, &ids, false);
            ids = found.targets;
            Resolution::Definition
        };
        for id in ids {
            self.send(id, expr.range(), resolution, call);
        }
    }

    /// The targets that a module has under another name, for a full name such as `socket.error`.
    fn renamed(&self, full_name: &str) -> Vec<usize> {
        let Some((module, name)) = full_name.rsplit_once('.') else {
            return Vec::new();
        };
        let held = self.resolver.held_by_module(self.open, module, name);
        let same_name = self.checker.names.symbols.get(name);
        held.iter()
            .copied()
            .filter(|id| same_name.is_none_or(|same| !same.contains(id)))
            .collect()
    }

    /// Whether ty finds nothing at any step of an expression such as `unittest.mock`, so that it may be
    /// a module that this file does not import.
    fn may_be_in_module(&self, object: &Expr) -> bool {
        let Expr::Attribute(attribute) = object else {
            return false;
        };
        let inner = &attribute.value;
        self.open.is_module(attribute, "").is_none()
            && (inner.is_name_expr() || self.may_be_in_module(inner))
    }

    /// Whether this is a name that only statements such as `import plots as p` bind.
    fn is_imported_module(&self, object: &Expr) -> bool {
        object.as_name_expr().is_some_and(|name| {
            matches!(
                self.open.bindings(name),
                Bindings::Known {
                    only_modules: true,
                    ..
                }
            )
        })
    }

    /// Looks for banned modules that are reached through their package, as in `os.path.join`.
    fn look_up_module(&mut self, expr: &'a Expr, attribute: &ExprAttribute, candidates: &[usize]) {
        let dotted = Dotted::read(expr);
        for &id in candidates {
            let banned = &self.checker.names.all[id];
            // `import os.path` was reported already.
            let reported = dotted.as_ref().is_some_and(|dotted| {
                self.imports
                    .get(dotted.name())
                    .into_iter()
                    .flatten()
                    .any(|import| {
                        covers_module(banned, &import.asks_for) && self.refers_to(dotted, import)
                    })
            });
            if reported {
                continue;
            }
            let found = self.open.is_module(attribute, banned).unwrap_or_else(|| {
                dotted
                    .as_ref()
                    .is_some_and(|dotted| self.is_imported(dotted, banned))
            });
            if found {
                self.send(id, expr.range(), Resolution::Definition, None);
            }
        }
    }

    /// The full names that code such as `rq.get`, after `import requests as rq`, can stand for,
    /// going by the text of the imports alone.
    fn imported_names<'s>(
        &'s self,
        dotted: &'s Dotted<'s>,
    ) -> impl Iterator<Item = (String, &'s Import)> {
        self.names_from_imports(dotted.name(), &dotted.rest)
    }

    /// The same for the first name and what follows it, such as `rq` and `.get`.
    fn names_from_imports<'s>(
        &'s self,
        name: &'s str,
        rest: &'s str,
    ) -> impl Iterator<Item = (String, &'s Import)> {
        let imports_of = |bound: &str| self.imports.get(bound).into_iter().flatten();
        let explicit =
            imports_of(name).map(move |import| (format!("{}{rest}", import.stands_for), import));
        let from_stars =
            imports_of("*").map(move |star| (format!("{}.{name}{rest}", star.stands_for), star));
        explicit.chain(from_stars)
    }

    /// The targets in packages that are not installed that the code can stand for, and the import
    /// that leads to them. Nothing asks here what the name refers to.
    fn missing_names<'s>(
        &'s self,
        dotted: &'s Dotted<'s>,
    ) -> impl Iterator<Item = (Rc<[usize]>, &'s Import)> {
        let by_import = &self.checker.names.by_import;
        let target = |name: &str| by_import.get(name).copied();
        // Without such targets, there is nothing to look for.
        let names = (!by_import.is_empty()).then(|| self.imported_names(dotted));
        names.into_iter().flatten().map(move |(name, import)| {
            let ids = target(&name).map_or_else(
                || {
                    let by_star = import.is_star();
                    self.resolver
                        .re_exported(self.open, name.clone(), by_star, &target)
                },
                |id| Rc::from([id]),
            );
            (ids, import)
        })
    }

    /// The same as [`Self::imported_names`], without asking what the name refers to, for code that
    /// ty did not read.
    fn names_by_text(&self, expr: &Expr) -> Vec<String> {
        Dotted::read(expr).map_or_else(Vec::new, |dotted| {
            let names = self.imported_names(&dotted);
            names.map(|(name, _)| name).collect()
        })
    }

    fn is_imported(&self, dotted: &Dotted<'a>, wanted: &str) -> bool {
        self.imported_names(dotted)
            .any(|(name, import)| name == wanted && self.refers_to(dotted, import))
    }

    /// Whether a name may refer to this import, rather than to a parameter or a variable with the
    /// same name.
    fn refers_to(&self, dotted: &Dotted<'a>, import: &Import) -> bool {
        if import.is_star() {
            return self.may_come_from(dotted, import, &|expr| self.never_ends(expr));
        }
        let refers = match self.bindings(dotted) {
            Bindings::Unknown
            | Bindings::Known {
                in_functions: true, ..
            } => true,
            Bindings::Known { imports, .. } => imports.iter().any(|range| {
                import
                    .ranges
                    .binary_search_by_key(&range.start(), Ranged::start)
                    .is_ok()
            }),
        };
        refers
            && !self
                .open
                .is_replaced(dotted.root, &import.ranges, self.read())
    }

    /// When the code that is being visited runs.
    fn read(&self) -> Read {
        if self.in_string {
            Read::Quoted
        } else if self.in_type {
            Read::AsType
        } else {
            Read::Here
        }
    }

    /// [`Self::refers_to`], for an import that leads to a package that is not installed.
    fn may_hold(&self, dotted: &Dotted<'a>, import: &Import) -> bool {
        if !import.is_star() || !self.resolver.reads_project(self.open, &import.stands_for) {
            return self.refers_to(dotted, import);
        }
        if let Bindings::Known { imports, .. } = self.bindings(dotted)
            && import.ranges.iter().any(|star| imports.contains(star))
        {
            return true;
        }
        // Star imports in the project can form a circle, and working out types there can take all
        // the memory.
        self.may_come_from(dotted, import, &|expr| {
            expr.as_call_expr().is_some_and(|call| is_exit(&call.func))
        })
    }

    /// Whether a name may come from `star`, an import such as `from package import *` that ty
    /// could not read. `never_ends` tells whether an expression never gives a value, such as `sys.exit()`.
    fn may_come_from(
        &self,
        dotted: &Dotted<'a>,
        star: &Import,
        never_ends: &dyn Fn(&Expr) -> bool,
    ) -> bool {
        let Bindings::Known {
            imports,
            others,
            at_top_level,
            ..
        } = self.bindings(dotted)
        else {
            return true;
        };
        if !at_top_level {
            return false;
        }
        if self.in_string {
            // It is read when something asks for the type, after the whole file has run.
            return star
                .ranges
                .iter()
                .any(|at| !self.is_replaced_after(*at, others, imports));
        }
        let mut bindings: Vec<TextSize> = imports.iter().chain(others).map(Ranged::start).collect();
        bindings.sort_unstable();
        let name = dotted.root;
        star.ranges.iter().any(|&at| {
            let mut known = self.reads_from_star.borrow_mut();
            let key = (name.id.as_str(), at.start(), bindings.clone());
            let reads = known.entry(key).or_insert_with(|| {
                let module = &self.file.module().body;
                reads_from_star(module, &name.id, at, &bindings, never_ends)
            });
            reads.contains(&name.start())
        })
    }

    fn never_ends(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else { return false };
        // In code that never runs here, ty says this of every call, so go by the name.
        self.open.is_unreachable(expr)
            && (!self.open.is_unreachable(&call.func) || is_exit(&call.func))
    }

    /// Whether a statement that always runs binds the name below `star`.
    fn is_replaced_after(
        &self,
        star: TextRange,
        others: &[TextRange],
        imports: &[TextRange],
    ) -> bool {
        self.file.module().body.iter().any(|stmt| {
            let always_runs = matches!(
                stmt,
                Stmt::ClassDef(_)
                    | Stmt::FunctionDef(_)
                    | Stmt::Assign(_)
                    | Stmt::Import(_)
                    | Stmt::ImportFrom(_)
            );
            always_runs
                && stmt.start() > star.start()
                && others
                    .iter()
                    .chain(imports)
                    .any(|binding| stmt.range().contains_range(*binding))
        })
    }

    fn bindings<'d>(&self, dotted: &'d Dotted) -> &'d Bindings {
        dotted
            .bindings
            .get_or_init(|| self.open.bindings(dotted.root))
    }
}

/// Whether this is a well-known function that never returns, going by its name.
fn is_exit(function: &Expr) -> bool {
    let name = match function {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute)
            if matches!(&*attribute.value, Expr::Name(module)
                if matches!(module.id.as_str(), "os" | "sys" | "typing" | "typing_extensions")) =>
        {
            attribute.attr.as_str()
        }
        _ => return false,
    };
    matches!(name, "exit" | "_exit" | "quit" | "abort" | "assert_never")
}

/// Where a name may hold what a star import gave it, by the name, where the import is, and what
/// else binds the name.
type ReadsFromStar<'a> = HashMap<(&'a str, TextSize, Vec<TextSize>), HashSet<TextSize>>;

/// A name and the attributes read from it: `rq` and `.api.get` in `rq.api.get`.
struct Dotted<'a> {
    root: &'a ExprName,
    rest: String,
    /// What the name refers to, once something asks.
    bindings: OnceCell<Bindings>,
}

impl<'a> Dotted<'a> {
    fn name(&self) -> &'a str {
        self.root.id.as_str()
    }

    fn read(expr: &'a Expr) -> Option<Self> {
        match expr {
            Expr::Name(root) => Some(Self {
                root,
                rest: String::new(),
                bindings: OnceCell::new(),
            }),
            Expr::Attribute(attribute) => {
                let mut dotted = Self::read(&attribute.value)?;
                dotted.rest.push('.');
                dotted.rest.push_str(attribute.attr.as_str());
                Some(dotted)
            }
            _ => None,
        }
    }
}

impl<'a> Visitor<'a> for Walk<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if self.checker.names.has_operators {
            for called in operators::in_stmt(stmt) {
                self.look_up_operators(called.object, vec![called]);
            }
            if let Stmt::AugAssign(assign) = stmt {
                let in_place = operators::in_place_method(assign.op);
                let mut methods = vec![in_place];
                if self.open.has_attribute(&assign.target, in_place) != Some(true) {
                    methods.push(operators::binary_method(assign.op));
                }
                let object = &*assign.target;
                // `a[b] += c` reads the item before it writes it.
                if let Expr::Subscript(item) = object {
                    let object = &*item.value;
                    let method = "__getitem__";
                    self.look_up_operators(&assign.target, vec![Called { object, method }]);
                }
                let called = methods.into_iter().map(|method| Called { object, method });
                self.look_up_operators(object, called.collect());
            }
        }
        for &rule in self.stmt_rules {
            self.checker.rules[rule]
                .rule
                .on_stmt(self.file, stmt, &mut self.reporters[rule]);
        }
        match stmt {
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    self.visit_decorator(decorator);
                }
                if let Some(params) = &class.type_params {
                    self.visit_type_params(params);
                }
                for base in class.bases() {
                    // In `class Box(list[Thing])`, only what is in the brackets is a type.
                    if base.is_subscript_expr() {
                        self.visit_type(base);
                    } else {
                        self.visit_expr(base);
                    }
                }
                for keyword in class.keywords() {
                    self.visit_keyword(keyword);
                }
                self.visit_body(&class.body);
            }
            Stmt::FunctionDef(function) => {
                self.in_setter = extended_property(function).or(self.in_setter);
                walk_stmt(self, stmt);
            }
            Stmt::TypeAlias(alias) => {
                self.visit_type(&alias.value);
                if let Some(params) = &alias.type_params {
                    self.visit_type_params(params);
                }
                self.visit_expr(&alias.name);
            }
            Stmt::AnnAssign(assign) if self.is_type_alias(&assign.annotation) => {
                if let Some(value) = &assign.value {
                    self.visit_type(value);
                }
                self.visit_annotation(&assign.annotation);
                self.visit_expr(&assign.target);
            }
            Stmt::With(with) if with.is_async => {
                for item in &with.items {
                    self.needs = Some((item.context_expr.range(), "__aenter__"));
                    self.visit_with_item(item);
                }
                self.visit_body(&with.body);
            }
            Stmt::For(inner) if inner.is_async => {
                // What it goes through is visited first.
                self.needs = Some((inner.iter.range(), "__aiter__"));
                walk_stmt(self, stmt);
            }
            // Text on its own, such as a docstring, is never a type.
            Stmt::Expr(text) if text.value.is_string_literal_expr() => self.run_rules(&text.value),
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_annotation(&mut self, expr: &'a Expr) {
        self.visit_type(expr);
    }

    fn visit_type_param(&mut self, param: &'a TypeParam) {
        let before = std::mem::replace(&mut self.in_type, true);
        walk_type_param(self, param);
        self.in_type = before;
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let call = self
            .call
            .take()
            .filter(|call| std::ptr::eq(&raw const *call.func, expr));
        if !self.checker.names.all.is_empty() {
            self.look_up(expr, call);
            if self.checker.names.has_operators {
                self.look_up_operators(expr, operators::in_expr(expr));
            }
            if let Expr::Call(call) = expr {
                self.see_import_call(call);
            }
            if let Expr::StringLiteral(string) = expr {
                self.look_in_string(string);
            }
        }
        self.run_rules(expr);
        match expr {
            Expr::Call(call) => self.call = Some(call),
            Expr::Await(awaited) => self.needs = Some((awaited.value.range(), "__await__")),
            _ => {}
        }
        self.walk_inside(expr);
    }
}

/// The name in `@size.setter`, `@size.deleter` or `@size.getter` on a function called `size`.
fn extended_property(function: &StmtFunctionDef) -> Option<TextRange> {
    function.decorator_list.iter().find_map(|decorator| {
        let attribute = decorator.expression.as_attribute_expr()?;
        let name = attribute.value.as_name_expr()?;
        let extends = ["setter", "deleter", "getter"].contains(&attribute.attr.as_str());
        (extends && name.id == function.name.id).then_some(name.range())
    })
}

/// The arguments that are types in calls to functions from `typing`.
struct TypesInCall {
    function: &'static str,
    positions: std::ops::Range<usize>,
    keywords: &'static [&'static str],
}

const TYPES_IN_CALLS: [TypesInCall; 4] = [
    TypesInCall {
        function: "cast",
        positions: 0..1,
        keywords: &["typ"],
    },
    TypesInCall {
        function: "assert_type",
        positions: 1..2,
        keywords: &["typ"],
    },
    TypesInCall {
        function: "NewType",
        positions: 1..2,
        keywords: &["tp"],
    },
    TypesInCall {
        function: "TypeVar",
        positions: 1..usize::MAX,
        keywords: &["bound", "default"],
    },
];

fn is_typing(module: &str) -> bool {
    ["typing", "typing_extensions"].contains(&module)
}

/// Whether a ban on `banned` covers importing `module`: the module itself or one inside it.
fn covers_module(banned: &str, module: &str) -> bool {
    module
        .strip_prefix(banned)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}
