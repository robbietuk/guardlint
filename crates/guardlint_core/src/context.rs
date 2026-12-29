use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use ruff_source_file::{LineIndex, UniversalNewlines};
use ruff_text_size::TextLen;

use crate::ast::token::Tokens;
use crate::ast::{
    Expr, ExprName, ExprStringLiteral, Identifier, ModModule, PythonVersion, Stmt, StmtClassDef,
};
use crate::files;
use crate::finding::Span;
use crate::ignores;
use crate::imports::{Imported, imported, imported_names};
use crate::pattern::Tree;
use crate::rule::Catch;
use crate::semantic::{self, FileTypes};
use crate::{Ranged, TextRange, TextSize};

/// Whether an expression may be an instance of a class, by the full name of the class.
pub(crate) type MayBe<'a> = &'a dyn Fn(&Expr, &str) -> bool;

/// See [`FileContext::catches`].
pub(crate) type Catches<'a> = &'a dyn Fn(Option<&Expr>, &str, &ExprStringLiteral) -> Catch;

/// See [`FileContext::inherits`].
pub(crate) type Inherits<'a> = &'a dyn Fn(&StmtClassDef, &[String]) -> Option<bool>;

/// See [`FileContext::defines`].
pub(crate) type Defines<'a> = &'a dyn Fn(&Identifier, &str) -> bool;

/// See [`FileContext::holds`].
pub(crate) type Holds<'a> = &'a dyn Fn(&ExprName, &str) -> bool;

/// What answers a rule's questions about types.
#[derive(Clone, Copy)]
pub(crate) struct Types<'a> {
    pub of_file: FileTypes<'a>,
    pub may_be: MayBe<'a>,
    pub catches: Catches<'a>,
    pub inherits: Inherits<'a>,
    pub defines: Defines<'a>,
    pub holds: Holds<'a>,
}

/// Everything a rule can see about one file.
pub struct FileContext<'a> {
    /// The project's root folder.
    root: &'a Path,
    path: &'a str,
    source: &'a str,
    module: &'a ModModule,
    tokens: &'a Tokens,
    lines: LineIndex,
    types: Types<'a>,
    /// The rules that check this file.
    active: Vec<&'a str>,
    tree: OnceCell<Tree>,
    imported: OnceCell<Imported>,
    /// See [`Self::mentions`].
    mentioned: RefCell<BTreeMap<&'static str, bool>>,
}

impl<'a> FileContext<'a> {
    #[expect(clippy::too_many_arguments, reason = "each is a field")]
    pub(crate) fn new(
        root: &'a Path,
        path: &'a str,
        source: &'a str,
        module: &'a ModModule,
        tokens: &'a Tokens,
        lines: LineIndex,
        types: Types<'a>,
        active: Vec<&'a str>,
    ) -> Self {
        Self {
            root,
            path,
            source,
            module,
            tokens,
            lines,
            types,
            active,
            tree: OnceCell::new(),
            imported: OnceCell::new(),
            mentioned: RefCell::default(),
        }
    }

    pub(crate) fn active(&self) -> Vec<&'a str> {
        self.active.clone()
    }

    /// Whether a rule, given as `plugin/rule`, runs on this file.
    pub fn is_checked_by(&self, rule: &str) -> bool {
        self.active.contains(&rule)
    }

    /// Whether a word is anywhere in the file. That is quick to ask again, and saves asking more.
    pub fn mentions(&self, word: &'static str) -> bool {
        let mut known = self.mentioned.borrow_mut();
        *known
            .entry(word)
            .or_insert_with(|| self.source.contains(word))
    }

    /// The path relative to the project root, with forward slashes.
    pub fn path(&self) -> &'a str {
        self.path
    }

    pub fn source(&self) -> &'a str {
        self.source
    }

    /// Where the text of the file is: all of it, except for a byte order mark.
    pub fn text_range(&self) -> TextRange {
        let mark = if self.source.starts_with('\u{feff}') {
            '\u{feff}'.text_len()
        } else {
            TextSize::default()
        };
        TextRange::new(mark, self.source.text_len())
    }

    pub fn module(&self) -> &'a ModModule {
        self.module
    }

    pub fn tokens(&self) -> &'a Tokens {
        self.tokens
    }

    pub fn text(&self, ranged: impl Ranged) -> &'a str {
        &self.source[ranged.range()]
    }

    /// A comment without its exception for guardlint. The reason in it is listed for review, so it
    /// is not a comment about the code. An exception for rules that do not check this file is
    /// left in, since nothing would tell that it is useless.
    pub fn without_exception<'t>(&self, comment: &'t str) -> &'t str {
        ignores::without_exception(comment, &self.active)
    }

    /// The type of an expression as ty would print it, or `None` when it is not known.
    pub fn type_name(&self, expr: &Expr) -> Option<String> {
        self.types.of_file.type_name(expr)
    }

    /// Whether a value may be an instance of a class or of one that inherits from it, going by its
    /// type. The rule has to name the class in [`crate::Rule::classes`]. False when the type is
    /// not known.
    pub fn may_be(&self, expr: &Expr, class: &str) -> bool {
        (self.types.may_be)(expr, class)
    }

    /// Whether `except caught:`, or a bare `except:` for `None`, catches the error that `named` means in the text of
    /// `docstring`, such as `ValueError` or `shop.errors.SoldOut`. Something that is no error is never caught.
    pub fn catches(
        &self,
        caught: Option<&Expr>,
        named: &str,
        docstring: &ExprStringLiteral,
    ) -> Catch {
        (self.types.catches)(caught, named, docstring)
    }

    /// Whether a class of this file is one of `classes` or inherits from one, directly or not. The rule has to name
    /// them in [`crate::Rule::classes`]. `None` when it may, because something that it inherits from has no known type.
    pub fn inherits(&self, class: &StmtClassDef, classes: &[String]) -> Option<bool> {
        (self.types.inherits)(class, classes)
    }

    /// Whether the function or class with this name in its header is `target`, one of [`crate::Rule::targets`].
    pub fn defines(&self, name: &Identifier, target: &str) -> bool {
        (self.types.defines)(name, target)
    }

    /// Whether a name may hold `target`, one of [`crate::Rule::targets`], also after `name = target` in this file.
    /// [`crate::Rule::on_use`] only gets that assignment, and not what comes after it.
    pub fn holds(&self, name: &ExprName, target: &str) -> bool {
        (self.types.holds)(name, target)
    }

    /// Whether a value or class has an attribute, set anywhere in it or in what it inherits
    /// from. `None` when its type is not known.
    pub fn has_attribute(&self, expr: &Expr, name: &str) -> Option<bool> {
        self.types.of_file.has_attribute(expr, name)
    }

    /// Whether an expression may be something that has no known type, such as a parameter without a
    /// type and with `None` as its default.
    pub fn may_be_unknown(&self, expr: &Expr) -> bool {
        self.types.of_file.is_unknown(expr)
    }

    /// The full names of what a name or attribute refers to, such as `dataclasses.dataclass` for
    /// `dc` after `from dataclasses import dataclass as dc`. There can be several, or none. For a
    /// package that is not installed, they are what the imports say.
    pub fn full_names(&self, expr: &Expr) -> Vec<String> {
        let found = self.types.of_file.full_names(expr);
        if found.is_empty() {
            imported_names(self.imported.get_or_init(|| imported(self.module)), expr)
        } else {
            found
        }
    }

    /// Where this file defines what a name or attribute may refer to: the whole `def` for a function,
    /// and `None` for each definition in another file. Empty when nothing is known.
    pub fn defined_at(&self, expr: &Expr) -> Vec<Option<TextRange>> {
        self.types.of_file.defined_at(expr)
    }

    /// The files of the project that an import statement runs, for each part of it that names some: the
    /// place of the part, and the files, relative to the project root. The file that it asks for comes first,
    /// and then the `__init__.py` of the packages around that one, unless this file is in them too.
    ///
    /// `from shop import cart` leads to `shop/cart.py` if that is there, and to `shop/__init__.py` for
    /// what that defines. If neither is found, the `__init__.py` files are all there is. A stub never runs, so
    /// none is in the list.
    pub fn imported_files(&self, import: &Stmt) -> Vec<(TextRange, Vec<String>)> {
        let shown = |found: semantic::ImportedFiles| {
            let files = found.files.iter();
            let files = files.filter(|file| file.starts_with(self.root));
            let files = files.map(|file| files::display_path(self.root, file));
            (found.range, files.collect::<Vec<_>>())
        };
        let found = self.types.of_file.imported_files(import).into_iter();
        found
            .map(shown)
            .filter(|(_, files)| !files.is_empty())
            .collect()
    }

    /// Whether `import module`, or `from module import name`, works in every Python from `oldest` on,
    /// on every system, because it is in the standard library. `false` when that is not sure.
    pub fn always_in_standard_library(
        &self,
        module: &str,
        name: Option<&str>,
        oldest: PythonVersion,
    ) -> bool {
        semantic::always_in_standard_library(module, name, oldest)
    }

    pub fn line_count(&self) -> usize {
        self.source.universal_newlines().count()
    }

    pub fn span(&self, range: TextRange) -> Span {
        let start = self.lines.line_column(range.start(), self.source);
        let end = self.lines.line_column(range.end(), self.source);
        Span {
            line: start.line.get(),
            column: start.column.get(),
            end_line: end.line.get(),
            end_column: end.column.get(),
        }
    }

    /// The file as a plain tree, built once and shared by every pattern.
    pub(crate) fn tree(&self) -> &Tree {
        self.tree
            .get_or_init(|| Tree::of_module(self.module, self.source))
    }
}

#[derive(PartialEq)]
pub(crate) struct Reported {
    pub range: TextRange,
    pub message: String,
    pub certain: bool,
}

/// Collects what one rule finds in one file.
#[derive(Default)]
pub struct Reporter {
    pub(crate) findings: Vec<Reported>,
    pub(crate) deferred: Vec<(TextRange, serde_json::Value)>,
    /// The places of the first findings, as many as [`Self::has_reported`] has looked at.
    places: HashSet<TextRange>,
    looked_at: usize,
    /// See [`Self::remember`].
    remembered: HashSet<TextRange>,
    pub(crate) has_met: bool,
}

impl Reporter {
    /// Reports a finding. Saying the same about the same place twice in a row is one finding, as when
    /// two targets of a rule are one thing: `typing_extensions.TypeVar` is often `typing.TypeVar`.
    pub fn report(&mut self, at: impl Ranged, message: impl Into<String>) {
        self.add(at, message, true);
    }

    /// Reports what may be something else, so that someone can judge it.
    pub fn report_possible(&mut self, at: impl Ranged, message: impl Into<String>) {
        self.add(at, message, false);
    }

    fn add(&mut self, at: impl Ranged, message: impl Into<String>, certain: bool) {
        let finding = Reported {
            range: at.range(),
            message: message.into(),
            certain,
        };
        if self.findings.last() != Some(&finding) {
            self.findings.push(finding);
        }
    }

    /// Whether the rule reported something in exactly this place already.
    pub fn has_reported(&mut self, at: impl Ranged) -> bool {
        let new = self.findings[self.looked_at..].iter();
        self.places.extend(new.map(|found| found.range));
        self.looked_at = self.findings.len();
        self.places.contains(&at.range())
    }

    /// Keeps a place in mind, from [`crate::Rule::on_use`] for [`crate::Rule::on_file`], which comes after it.
    pub fn remember(&mut self, at: impl Ranged) {
        self.remembered.insert(at.range());
    }

    pub fn remembers(&self, at: impl Ranged) -> bool {
        self.remembered.contains(&at.range())
    }

    /// Notes that the file has something that the rule [is about](crate::Rule::is_about), with or without a finding.
    pub fn meet(&mut self) {
        self.has_met = true;
    }

    /// Sets something aside for [`crate::Rule::finish`].
    pub fn defer(&mut self, at: impl Ranged, payload: serde_json::Value) {
        self.deferred.push((at.range(), payload));
    }
}
