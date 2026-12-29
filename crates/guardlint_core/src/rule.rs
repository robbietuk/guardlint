use anyhow::Result;
use serde::Deserialize;

use crate::TextRange;
use crate::ast::{Expr, ExprCall, PythonVersion, Stmt};
use crate::config::PluginConfig;
use crate::context::{FileContext, Reporter};
use crate::finding::Span;

/// A named group of rules.
pub trait Plugin {
    /// The first half of every rule's id, such as `attributes` in `attributes/no-dynamic-access`.
    fn name(&self) -> &str;

    /// The top-level sections of the settings that belong to it, such as `ban` for `[[ban]]`. It gets them
    /// from [`PluginConfig::section`].
    fn sections(&self) -> &'static [&'static str] {
        &[]
    }

    /// Builds the rules. Options for each rule are read from `config`.
    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>>;

    /// The names of rules that it had in an earlier version, each with a sentence that says what to
    /// use instead. Projects may still name them.
    fn removed(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }
}

/// What a rule is, for people and for `guardlint test`.
#[derive(Debug, Clone, Default)]
pub struct RuleInfo {
    /// The second half of the id, such as `no-dynamic-access`.
    pub name: String,
    /// One line that says what the rule forbids.
    pub summary: String,
    /// What to do instead. This is the instruction an agent acts on.
    pub help: String,
    /// Whether the rule runs when the configuration does not mention it.
    pub default: bool,
    /// The oldest Python that has what the rule asks for instead. In a project that supports an
    /// older one, the rule does not run.
    pub needs_python: Option<PythonVersion>,
    /// The first Python that does by itself what the rule asks for. In a project that supports no
    /// older one, the rule does not run.
    pub until_python: Option<PythonVersion>,
    /// Snippets the rule must flag. For a rule that [compares files](Rule::compares_files), one can hold
    /// several files, each after a line such as `# file: shop/cart.py`. For one that
    /// [compares versions](Rule::compares_versions), each has the code before and after a change, with the
    /// line [`crate::CHANGE`] between them.
    pub bad: Vec<String>,
    /// Snippets the rule must leave alone.
    pub good: Vec<String>,
}

/// A function, class, method or module that a rule wants to hear about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    /// The full name, such as `builtins.getattr` or `sqlite3.Connection.commit`.
    pub name: String,
    /// What to do with an attribute of the same name on an object with no known type, or with a Protocol as
    /// its type.
    pub unknown: UnknownObject,
    /// Whether the settings say that a library removed it, so that it is no mistake when it isn't there.
    pub is_removed: bool,
}

/// Which attributes of an object that may be something else are sent to a rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum UnknownObject {
    #[default]
    Ignore,
    /// Leave out what can hardly be the target: a function of a module, which is only meant if the
    /// module itself was passed around, and an awaited call when the target's result can't be awaited.
    Likely,
    Report,
}

impl Target {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            unknown: UnknownObject::Ignore,
            is_removed: false,
        }
    }
}

/// How sure the core is that a use refers to the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The use resolves to the same definition as the target.
    Definition,
    /// The target's package is not installed, so the import name was compared instead.
    ImportName,
    /// The object has no known type. See [`Target::unknown`].
    Unknown,
    /// The object is typed as a Protocol that the target's class fits. This also follows [`Target::unknown`].
    Protocol,
    /// The object is `self`, `cls` or `super()` in a class that doesn't have this, but a class that
    /// inherits from it may. This also follows [`Target::unknown`].
    MixedIn,
    /// Only some of the types that the object may have, going by a type variable, have the target.
    /// This also follows [`Target::unknown`].
    SomeTypes,
}

impl Resolution {
    /// Whether the use surely refers to the target, as far as the code says.
    #[must_use]
    pub const fn is_certain(self) -> bool {
        matches!(self, Self::Definition | Self::ImportName)
    }
}

/// Whether an `except` catches the error that a text names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Catch {
    /// Always, because it names this class or one that it inherits from.
    Always,
    /// Only when the error is of a class that inherits from it, such as `json.JSONDecodeError` for `ValueError`.
    Sometimes,
    Never,
    /// The type of one of them is not known.
    Unknown,
}

/// One use of a [`Target`] in the code.
#[derive(Debug, Clone, Copy)]
pub struct Use<'a> {
    pub target: &'a Target,
    pub range: TextRange,
    pub resolution: Resolution,
    /// The call, when the target is being called rather than passed around.
    pub call: Option<&'a ExprCall>,
    /// For a [`Resolution`] that is not certain, every target of the rule that this may be. Each of them is sent
    /// as a use of its own.
    pub candidates: &'a [&'a Target],
    /// Whether it says what something is, as in `x: object`, `list[object]` and `cast(object, x)`. A
    /// base class does not. Only known in full if [`Rule::wants_types`].
    pub is_type: bool,
}

/// Something a rule set aside in a file to decide on after every file has been read.
#[derive(Debug, Clone)]
pub struct Deferred {
    pub path: String,
    pub span: Span,
    pub payload: serde_json::Value,
}

/// A finding about something that was set aside.
#[derive(Debug, Clone, Deserialize)]
pub struct Decision {
    /// Its index in the list given to [`Rule::finish`].
    pub item: usize,
    /// Where to report it, when that is not where the item is.
    pub span: Option<Span>,
    pub message: String,
    /// See [`crate::Finding::certain`].
    #[serde(default = "yes")]
    pub certain: bool,
    /// The rule could not check the file, and the message says why.
    #[serde(default)]
    pub not_checked: bool,
}

fn yes() -> bool {
    true
}

/// One check. Implement only the hooks the rule needs.
pub trait Rule: Send + Sync {
    fn info(&self) -> &RuleInfo;

    /// Whether what the rule finds in one file depends on others, as with import cycles.
    ///
    /// Such a rule reads every file of the project, also when only some are checked, and also those that
    /// `only-in` and `allow-in` leave out. What it finds in those is dropped. So it should set aside what
    /// it needs with [`Reporter::defer`], compare in [`Rule::finish`], and report in every file that has a
    /// part in the problem: a run on one of them shows only what is reported there.
    fn compares_files(&self) -> bool {
        false
    }

    /// Whether a rule that [compares files](Rule::compares_files) reports that something is nowhere. That may be in a
    /// file that can't be read, so then nothing is reported.
    fn needs_every_file(&self) -> bool {
        false
    }

    /// Names to resolve. Each use is sent to [`Rule::on_use`].
    fn targets(&self) -> &[Target] {
        &[]
    }

    /// The full name of what to use instead, if the project named it. The advice then shows how to import and
    /// call it.
    fn replacement(&self) -> Option<&str> {
        None
    }

    /// For a rule that says what something must have: what that is, such as "function called `handle_*`". The rule tells
    /// with [`Reporter::meet`] that a file has one, so that `guardlint rules --without-findings` can say when
    /// none has.
    fn is_about(&self) -> Option<&str> {
        None
    }

    /// Full names of classes that the rule asks [`FileContext::may_be`] or [`FileContext::inherits`] about.
    fn classes(&self) -> &[String] {
        &[]
    }

    /// Whether the rule reads [`Use::is_type`].
    fn wants_types(&self) -> bool {
        false
    }

    fn on_use(&self, _file: &FileContext, _found: &Use, _report: &mut Reporter) {}

    /// Whether [`Rule::on_stmt`] should be called.
    fn wants_stmts(&self) -> bool {
        false
    }

    fn on_stmt(&self, _file: &FileContext, _stmt: &Stmt, _report: &mut Reporter) {}

    /// Whether [`Rule::on_expr`] should be called.
    fn wants_exprs(&self) -> bool {
        false
    }

    fn on_expr(&self, _file: &FileContext, _expr: &Expr, _report: &mut Reporter) {}

    fn on_file(&self, _file: &FileContext, _report: &mut Reporter) {}

    /// Whether the rule is about what a change does, and so works only when there is an older version to
    /// compare with. [`Rule::compare`] is then called in place of [`Rule::finish`]. Nothing says later
    /// that the change was made, so its exceptions are never reported as unused.
    fn compares_versions(&self) -> bool {
        false
    }

    /// Called once after every file, with what the rule set aside in every file that it checks (`now`), and in
    /// the older version of those that changed (`before`). The items of a renamed file have its new path in both.
    /// Decisions are about the items in `now`.
    ///
    /// A file in `now` that is not in `before` need not be new: it may be unchanged, or the rule set nothing
    /// aside in its older version. Files that are gone are in neither, nor are files outside the paths that
    /// guardlint was given. When the rule sets nothing aside in `now`, this is not called.
    fn compare(&self, _before: &[Deferred], _now: &[Deferred]) -> Result<Vec<Decision>> {
        Ok(Vec::new())
    }

    /// Called once after every file, with what the rule set aside through [`Reporter::defer`].
    fn finish(&self, _deferred: &[Deferred]) -> Result<Vec<Decision>> {
        Ok(Vec::new())
    }
}
