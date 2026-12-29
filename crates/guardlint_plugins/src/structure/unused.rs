//! Functions that nothing needs any more.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use anyhow::Result;
use guardlint_core::ast::StmtFunctionDef;
use guardlint_core::{
    Decision, Deferred, FileContext, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize,
    TokenKind,
};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::copies::{Definitions, decision};
use crate::{describe, off_by_default};

/// A name with an underscore in front, in the text of a string or a notebook command. The one in `"\n_total()"` is no part of `n_total`.
static PRIVATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\W|\\[abfnrtv])(_\w+)").expect("the pattern is valid"));

/// What a file has for the comparison.
#[derive(Serialize, Deserialize)]
enum Part {
    /// A private function that its own file never uses.
    Unused(String),
    /// The names that a file may have from other ones.
    Mentions(BTreeSet<String>),
}

pub(super) struct UnusedPrivateFunction {
    info: RuleInfo,
}

impl UnusedPrivateFunction {
    pub(super) fn new() -> Self {
        let old = "def _old_total(rows):\n    return sum(rows)\n";
        let with = |rest: &str| format!("{old}{rest}\n");
        let used_in =
            |other: &str| format!("# file: shop/cart.py\n{old}# file: main.py\n{other}\n");
        Self {
            info: off_by_default(describe(
                "no-unused-private-function",
                "Bans functions of a module whose name starts with _ and that nothing uses.",
                "Delete it, and then what only it needed. But first look for the code that was meant to call it: if that does \
                 the same work itself, let it call this. If something finds it by its name that is not in a checked \
                 Python file, such as a settings file, a template or a test that is left out, say so in an exception. Taking the \
                 underscore away, or a mention of the name that uses nothing, is no fix.",
                &[
                    old,
                    &with("def total(rows):\n    return sum(rows)"),
                    // Only itself.
                    "async def _walk(node):\n    for part in node:\n        await _walk(part)\n",
                    // The other file has one of its own, such as when the function was moved there.
                    &used_in(&with("print(_old_total([1]))")),
                    &format!("if new:\n    {}", old.replace('\n', "\n    ").trim_end()),
                    &with("# _old_total was here before"),
                ],
                &[
                    &with("def total(rows):\n    return _old_total(rows)"),
                    &with("total = _old_total"),
                    &with("total: '_old_total'"),
                    &with("__all__ = ['_old_total']"),
                    &with("x = globals()['_old_' + kind]"),
                    &with("x = globals()[f'_old_{kind}']"),
                    &used_in("from shop.cart import _old_total as total"),
                    &used_in("from shop.cart import (\n    a,\n    _old_total,\n)"),
                    &used_in("from shop import cart\ncart._old_total([1])"),
                    &used_in("patch('shop.cart._old_total')"),
                    &used_in("run('from shop.cart import *\\n_old_total([1])')"),
                    // Something else finds these.
                    &format!("@app.command\n{old}"),
                    "def _jupyter_server_extension_points():\n    return []\n",
                    "def __getattr__(name):\n    return 1\n",
                    "def _(text):\n    return text\n",
                    "def _repr_(x):\n    return x\n",
                    // Not functions of a module.
                    "class A:\n    def _f(self):\n        return 1\n",
                    "def f():\n    def _g():\n        return 1\n",
                    "def total(rows):\n    return sum(rows)\n",
                    &format!("# file: shop/cart.pyi\n{old}"),
                ],
            )),
        }
    }
}

impl Rule for UnusedPrivateFunction {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn compares_files(&self) -> bool {
        true
    }

    fn needs_every_file(&self) -> bool {
        true
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let Mentions { own, others } = Mentions::of(file);
        // A stub describes the module beside it.
        let is_stub = Path::new(file.path())
            .extension()
            .is_some_and(|kind| kind == "pyi");
        if !is_stub {
            for (name, function) in Definitions::of(file).functions {
                let is_used = || {
                    let is_inside = |at: &TextSize| function.range().contains(*at);
                    own.meaning(&name)
                        .any(|(first, last)| !is_inside(first) || !is_inside(last))
                };
                if !is_found_elsewhere(function, &name) && !is_used() {
                    report.defer(&function.name, serde_json::json!(Part::Unused(name)));
                }
            }
        }
        if !others.is_empty() {
            let start = TextRange::empty(TextSize::default());
            report.defer(start, serde_json::json!(Part::Mentions(others)));
        }
    }

    fn finish(&self, deferred: &[Deferred]) -> Result<Vec<Decision>> {
        let parts: Vec<Part> = deferred
            .iter()
            .map(|item| serde_json::from_value(item.payload.clone()))
            .collect::<Result<_, _>>()?;
        // The files that mention each name.
        let mut mentions: Words<Vec<&str>> = Words::default();
        for (item, part) in deferred.iter().zip(&parts) {
            if let Part::Mentions(words) = part {
                for word in words {
                    mentions.0.entry(word).or_default().push(&item.path);
                }
            }
        }
        let mut found = Vec::new();
        for (index, (item, part)) in deferred.iter().zip(&parts).enumerate() {
            let Part::Unused(name) = part else {
                continue;
            };
            let mut files = mentions.meaning(name).flatten();
            if !files.any(|path| **path != item.path) {
                let message = format!("nothing in the project uses `{name}`");
                found.push(decision(index, message));
            }
        }
        Ok(found)
    }
}

/// Whether a function is no private one of a module, or may be called without a mention of its name.
fn is_found_elsewhere(function: &StmtFunctionDef, name: &str) -> bool {
    // `Cart.total` is in a class or function. `_` marks texts to translate, and Python or a tool looks for `__a__` and `_a_`.
    !name.starts_with('_')
        || name.starts_with("__")
        || name.ends_with('_')
        || name.contains('.')
        || !function.decorator_list.is_empty()
        // Jupyter asks a package for `_jupyter_server_extension_points` and the like.
        || name.contains("jupyter")
}

/// Something about each word that a file or the project mentions.
struct Words<'a, T>(BTreeMap<&'a str, T>);

impl<T> Default for Words<'_, T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T> Words<'_, T> {
    /// What there is about a name, and about each start that it may be put together from, as in `f"_run_{kind}"`.
    fn meaning<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s T> {
        // `_` alone could be the start of anything.
        let starts = name.match_indices('_').skip(1);
        let starts = starts.map(|(at, _)| &name[..=at]);
        starts.chain([name]).filter_map(|word| self.0.get(word))
    }
}

/// The names in a file that start with an underscore, without those behind a `def` and in comments.
#[derive(Default)]
struct Mentions<'a> {
    /// Where each one is first and last.
    own: Words<'a, (TextSize, TextSize)>,
    /// Those that may be from another file: imported, an attribute, or in a string.
    others: BTreeSet<String>,
}

impl<'a> Mentions<'a> {
    fn of(file: &FileContext<'a>) -> Self {
        let mut found = Self::default();
        let mut before = TokenKind::Newline;
        let mut in_import = false;
        for token in file.tokens() {
            let kind = token.kind();
            match kind {
                TokenKind::Import => in_import = true,
                TokenKind::Newline | TokenKind::Semi => in_import = false,
                TokenKind::Identifier if before != TokenKind::Def => {
                    let name = file.text(token);
                    if name.starts_with('_') {
                        found.add(name, token.start(), in_import || before == TokenKind::Dot);
                    }
                }
                // The last is a line of a notebook such as `%time _total()`.
                TokenKind::String
                | TokenKind::FStringMiddle
                | TokenKind::TStringMiddle
                | TokenKind::IpyEscapeCommand => {
                    for words in PRIVATE.captures_iter(file.text(token)) {
                        found.add(words.extract::<1>().1[0], token.start(), true);
                    }
                }
                _ => {}
            }
            before = kind;
        }
        found
    }

    fn add(&mut self, word: &'a str, at: TextSize, may_be_from_another: bool) {
        self.own.0.entry(word).or_insert((at, at)).1 = at;
        if may_be_from_another {
            self.others.insert(word.to_string());
        }
    }
}
