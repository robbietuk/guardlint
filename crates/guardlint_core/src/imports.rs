//! The imports of a file, going by their text.

use std::collections::{HashMap, HashSet};

use crate::ast::name::Name;
use crate::ast::visitor::source_order::{self, SourceOrderVisitor};
use crate::ast::visitor::{Visitor, walk_stmt};
use crate::ast::{Alias, Expr, Identifier, ModModule, Stmt, StmtImport, StmtImportFrom};
use crate::{Ranged, TextRange};

#[derive(Default)]
pub(crate) struct ImportFinder<'a> {
    pub plain: Vec<&'a StmtImport>,
    pub from: Vec<&'a StmtImportFrom>,
}

impl<'a> Visitor<'a> for ImportFinder<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Import(import) => self.plain.push(import),
            Stmt::ImportFrom(import) => self.from.push(import),
            _ => walk_stmt(self, stmt),
        }
    }

    // Imports are statements, so there is nothing to find inside an expression.
    fn visit_expr(&mut self, _: &'a Expr) {}
}

/// What the imports of a file could give each name in it, so that ty need not be asked about names
/// that no import binds.
pub(crate) struct Sources {
    /// By the name that is bound: the statement, and what it is called where it comes from.
    named: HashMap<Name, Vec<(Source, Name)>>,
    /// The same for `import a.b`: the full name of the module that the name stands for.
    modules: HashMap<Name, Vec<Name>>,
    /// The star imports, which can bind any name, and where they are.
    pub stars: Vec<(Source, TextRange)>,
}

/// The module that `from ..a import b` names.
#[derive(Clone)]
pub(crate) struct Source {
    pub module: Option<Name>,
    pub level: u32,
}

impl Sources {
    pub(crate) fn of(module: &ModModule) -> Self {
        let mut finder = ImportFinder::default();
        finder.visit_body(&module.body);
        let mut found = Self {
            named: HashMap::new(),
            modules: HashMap::new(),
            stars: Vec::new(),
        };
        for alias in finder.plain.iter().flat_map(|import| &import.names) {
            let (bound, stands_for) = binding(alias);
            let all = found.modules.entry(Name::new(bound)).or_default();
            all.push(Name::new(stands_for));
        }
        for import in finder.from {
            let source = Source {
                module: import.module.as_ref().map(|name| name.id.clone()),
                level: import.level,
            };
            for alias in &import.names {
                if alias.name.as_str() == "*" {
                    found.stars.push((source.clone(), import.range()));
                    continue;
                }
                let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                let all = found.named.entry(bound.id.clone()).or_default();
                all.push((source.clone(), alias.name.id.clone()));
            }
        }
        found
    }

    /// Every module that `import a.b` binds a name to.
    pub(crate) fn modules(&self) -> impl Iterator<Item = &Name> {
        self.modules.values().flatten()
    }

    /// Everything that `from a import b` asks for.
    pub(crate) fn named(&self) -> impl Iterator<Item = &(Source, Name)> {
        self.named.values().flatten()
    }

    /// The modules that `name` may be after `import a.b`.
    pub(crate) fn modules_of(&self, name: &Name) -> &[Name] {
        self.modules.get(name).map_or(&[], Vec::as_slice)
    }

    /// Where `name` may come from after `from a import b`, and what it is called there.
    pub(crate) fn named_of(&self, name: &Name) -> &[(Source, Name)] {
        self.named.get(name).map_or(&[], Vec::as_slice)
    }

    /// The same, also from star imports.
    pub(crate) fn of_name(&self, name: &Name) -> Vec<(Source, Name)> {
        let stars = self
            .stars
            .iter()
            .map(|(star, _)| (star.clone(), name.clone()));
        let named = self.named_of(name).iter().cloned();
        named.chain(stars).collect()
    }
}

/// What each name that an import binds stands for, going by the imports anywhere in the file.
pub(crate) type Imported = HashMap<String, Vec<String>>;

pub(crate) fn imported(module: &ModModule) -> Imported {
    let mut finder = ImportFinder::default();
    finder.visit_body(&module.body);
    let mut found = Imported::new();
    for alias in finder.plain.iter().flat_map(|import| &import.names) {
        let (bound, stands_for) = binding(alias);
        add(&mut found, bound, stands_for.to_string());
    }
    for import in finder.from.iter().filter(|import| import.level == 0) {
        let Some(module) = &import.module else {
            continue;
        };
        for alias in &import.names {
            let bound = alias.asname.as_ref().unwrap_or(&alias.name);
            add(&mut found, bound, format!("{module}.{}", alias.name));
        }
    }
    found
}

/// The name that a part of an `import` binds, and the full name of what it stands for: `import a.b`
/// binds `a`, and `import a.b as c` binds `a.b` as `c`.
pub(crate) fn binding(alias: &Alias) -> (&str, &str) {
    let full = alias.name.as_str();
    alias.asname.as_ref().map_or_else(
        || {
            let first = full.split('.').next().unwrap_or(full);
            (first, first)
        },
        |name| (name.as_str(), full),
    )
}

/// Many functions can import the same thing, so each is kept once.
fn add(found: &mut Imported, bound: &str, stands_for: String) {
    let all = found.entry(bound.to_string()).or_default();
    if !all.contains(&stands_for) {
        all.push(stands_for);
    }
}

/// The full names that `expr` can stand for.
pub(crate) fn imported_names(imported: &Imported, expr: &Expr) -> Vec<String> {
    let mut rest = String::new();
    let mut root = expr;
    while let Expr::Attribute(attribute) = root {
        rest = format!(".{}{rest}", attribute.attr);
        root = &attribute.value;
    }
    let Expr::Name(root) = root else {
        return Vec::new();
    };
    let names = imported.get(root.id.as_str()).into_iter().flatten();
    names.map(|name| format!("{name}{rest}")).collect()
}

/// What the names in a file may come from, found without parsing it.
#[derive(Debug)]
pub(crate) struct NamesInText {
    /// The words in its imports. `None` when they do not say enough.
    imported: Option<HashSet<String>>,
    /// The names that were assigned another name, and which ones.
    assigned: HashMap<Name, Vec<Name>>,
}

impl NamesInText {
    pub(crate) fn of(source: &str) -> Self {
        let mut assigned: HashMap<Name, Vec<Name>> = HashMap::new();
        for (name, value) in names_assigned_names(source) {
            let values = assigned.entry(Name::new(name)).or_default();
            values.push(Name::new(value));
        }
        let imported = words_in_imports(source);
        Self {
            imported: imported.map(|words| words.into_iter().map(str::to_string).collect()),
            assigned,
        }
    }

    /// Whether an import may bind `name`.
    pub(crate) fn may_import(&self, name: &str) -> bool {
        self.imported
            .as_ref()
            .is_none_or(|words| !name.is_ascii() || words.contains(name))
    }

    /// Every name that lines in the file may assign other names to, with those.
    pub(crate) fn assigned(&self) -> impl Iterator<Item = (&Name, &[Name])> {
        self.assigned
            .iter()
            .map(|(name, values)| (name, values.as_slice()))
    }

    /// The names that lines in the file may assign to `name`, as in `open = builtins.open`.
    pub(crate) fn assigned_to(&self, name: &str) -> &[Name] {
        self.assigned.get(name).map_or(&[], Vec::as_slice)
    }
}

/// Every word in what the imports of a file bring in, found without parsing it. Words in text
/// that only looks like an import are in there too. `None` when a star or an unusual letter means
/// that any name may be imported.
fn words_in_imports(source: &str) -> Option<HashSet<&str>> {
    let mut found = HashSet::new();
    for (at, import) in source.match_indices("import") {
        let after = &source[at + import.len()..];
        let in_brackets = after
            .trim_start_matches(|letter: char| letter == '\\' || letter.is_whitespace())
            .starts_with('(');
        for (number, line) in after.lines().enumerate() {
            let code = line.split('#').next().unwrap_or(line);
            // No real import is this long, and a lone `\r` ends a line in Python.
            if number > 1000 || !code.is_ascii() || code.contains('*') || line.contains('\r') {
                return None;
            }
            found.extend(words(code));
            let goes_on = if in_brackets {
                !code.contains(')')
            } else {
                line.ends_with('\\')
            };
            if !goes_on {
                break;
            }
        }
    }
    Some(found)
}

/// Every name that a line of a file assigns another name to, with that one, as in
/// `open = builtins.open`. Found without parsing the file, so a value in brackets or on several lines
/// is not seen.
fn names_assigned_names(source: &str) -> impl Iterator<Item = (&str, &str)> {
    let bytes = source.as_bytes();
    let may_be_in_name = |byte: u8| {
        byte.is_ascii_alphanumeric()
            || !byte.is_ascii()
            || matches!(byte, b'_' | b'.' | b' ' | b'\t')
    };
    // Where the comment ends that was seen last. Nothing up to there is code.
    let mut comment_ends = 0;
    // Going from one `=` to the next is much quicker than looking at each line.
    source
        .match_indices('=')
        .filter_map(move |(at, _)| {
            if at < comment_ends {
                return None;
            }
            // A line can be very long, so read no further than the name.
            let mut end = at + 1;
            while end < bytes.len() && may_be_in_name(bytes[end]) {
                end += 1;
            }
            match bytes.get(end) {
                None | Some(b'\n' | b'\r') => {}
                Some(b'#') => {
                    comment_ends = source[end..]
                        .find(['\n', '\r'])
                        .map_or(source.len(), |line| end + line);
                }
                Some(_) => return None,
            }
            let value = source[at + 1..end].trim();
            let is_name =
                value.split('.').all(is_identifier) && !matches!(value, "True" | "False" | "None");
            if !is_name {
                return None;
            }
            let start = source[..at].rfind(['\n', '\r']).map_or(0, |end| end + 1);
            let names = &source[start..at];
            (!names.contains('#')).then(|| words(names).map(move |name| (name, value)))
        })
        .flatten()
}

pub(crate) fn is_identifier(text: &str) -> bool {
    let mut letters = text.chars();
    letters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && letters.all(|letter| letter == '_' || letter.is_alphanumeric())
}

pub(crate) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| letter != '_' && !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

/// Every name in the file that is not only read. An attribute or a keyword argument counts too,
/// which is more than needed, but nothing that binds a name is missed.
pub(crate) fn names_that_may_be_bound(module: &ModModule) -> HashSet<&str> {
    #[derive(Default)]
    struct Finder<'a>(HashSet<&'a str>);

    impl<'a> SourceOrderVisitor<'a> for Finder<'a> {
        fn visit_identifier(&mut self, name: &'a Identifier) {
            // `import os.path` binds `os`.
            let name = name.as_str();
            self.0.insert(name.split('.').next().unwrap_or(name));
        }

        fn visit_expr(&mut self, expr: &'a Expr) {
            if let Expr::Name(name) = expr
                && !name.ctx.is_load()
            {
                self.0.insert(name.id.as_str());
            }
            source_order::walk_expr(self, expr);
        }
    }

    let mut finder = Finder::default();
    finder.visit_body(&module.body);
    finder.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::PySourceType;

    #[test]
    fn the_text_of_an_import_shows_what_it_binds() {
        let cases = [
            "from a import b as target",
            "import a, target",
            "import a; from b import target",
            "from a import (\n    b,  # not ) the end\n    target,\n)",
            "from a import \\\n    b, \\\n    target",
            "from a import(target)",
            "from a import \\\n(\nb, target)",
            "from a import b, \\\r\n    target",
            // These can't be told, so any name may be bound.
            "from a import *",
            "from a import (b, # c\r target)",
            "from a import é, target",
        ];
        for source in cases {
            let found = words_in_imports(source);
            assert!(
                found.is_none_or(|words| words.contains("target")),
                "{source}"
            );
        }
        let found = words_in_imports("from a import b\ntarget = 1\n").unwrap();
        assert_eq!(found, HashSet::from(["b"]));
    }

    #[test]
    fn the_text_of_an_assignment_shows_which_names_get_another_name() {
        let source = "a = b\nif c:\n    d = e = f.g  # = 1\r\nh: i = j\n";
        let found: Vec<_> = names_assigned_names(source).collect();
        assert_eq!(
            found,
            [
                ("a", "b"),
                ("d", "f.g"),
                ("e", "f.g"),
                ("h", "j"),
                ("i", "j")
            ]
        );
        let source = "a = 1\nb = True\nc = d()\ne = 'f'\ng = 1.5\nh =\ni\n# j = k\n";
        assert_eq!(names_assigned_names(source).count(), 0);
        let source = "a = b  # c = d\re = f#g=h\ni = j";
        let found: Vec<_> = names_assigned_names(source).collect();
        assert_eq!(found, [("a", "b"), ("e", "f"), ("i", "j")]);
        // Looking at the whole line for each `=` would take minutes.
        for line in ["=a#", "a=b=", "#=a#", "x="] {
            assert!(names_assigned_names(&line.repeat(1_000_000)).count() < 2);
        }
    }

    #[test]
    fn every_way_to_bind_a_name_is_seen() {
        let cases = [
            "target = 1",
            "target: int",
            "target += 1",
            "a, (*target, b) = c",
            "del target",
            "(target := 1)",
            "[1 for target in a]",
            "for target in a: ...",
            "with a as target: ...",
            "try: ...\nexcept A as target: ...",
            "import target.a",
            "import a as target",
            "from a import target",
            "def target(): ...",
            "class target: ...",
            "def f(target): ...",
            "def f(*target): ...",
            "def f(**target): ...",
            "lambda target: 1",
            "def f():\n    global target",
            "def f[target](): ...",
            "type target = int",
            "match a:\n    case target: ...",
            "match a:\n    case [*target]: ...",
            "match a:\n    case {**target}: ...",
            "match a:\n    case A() as target: ...",
        ];
        for source in cases {
            let parsed = ruff_python_parser::parse_unchecked_source(source, PySourceType::Python);
            assert!(parsed.errors().is_empty(), "{source}");
            assert!(
                names_that_may_be_bound(parsed.syntax()).contains("target"),
                "{source}"
            );
        }
        let parsed = ruff_python_parser::parse_unchecked_source("f(target)", PySourceType::Python);
        assert!(!names_that_may_be_bound(parsed.syntax()).contains("target"));
    }
}
