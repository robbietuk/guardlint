//! Rules written in the configuration file: `[[ban]]`, `[[require]]`, `[[pattern]]`, `[[text]]` and `[[layer]]`.

use anyhow::{Context, Result, bail};
use guardlint_core::ast::helpers::map_callable;
use guardlint_core::ast::token::TokenKind;
use guardlint_core::ast::visitor::{Visitor, walk_stmt};
use guardlint_core::ast::{Decorator, Expr, Identifier, Stmt, StmtClassDef};
use guardlint_core::{
    FileContext, Importable, Layer, Pattern, Plugin, PluginConfig, Ranged, Reporter, Resolution,
    Rule, RuleInfo, Target, TextRange, UnknownObject, Use,
};
use regex::Regex;
use serde::Deserialize;

use crate::{range_in, size};

/// How many letters of the code a message shows.
const LONGEST_SHOWN: usize = 60;

pub(crate) struct Local;

impl Plugin for Local {
    fn name(&self) -> &'static str {
        "local"
    }

    fn sections(&self) -> &'static [&'static str] {
        &["ban", "require", "pattern", "text"]
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let mut rules: Vec<Box<dyn Rule>> = Vec::new();
        for ban in config.section::<Vec<Ban>>("ban")?.unwrap_or_default() {
            rules.push(Box::new(ban.into_rule()?));
        }
        for require in config
            .section::<Vec<Require>>("require")?
            .unwrap_or_default()
        {
            rules.push(Box::new(require.into_rule()?));
        }
        for pattern in config
            .section::<Vec<PatternConfig>>("pattern")?
            .unwrap_or_default()
        {
            let rule = pattern.into_rule()?;
            if rule.patterns.is_empty() {
                config.note(format!(
                    "`match` of the pattern `{}` is empty, so it never finds anything",
                    rule.info.name
                ));
            }
            rules.push(Box::new(rule));
        }
        for text in config
            .section::<Vec<TextConfig>>("text")?
            .unwrap_or_default()
        {
            rules.push(Box::new(text.into_rule()?));
        }
        for layer in layer_rules(config)? {
            rules.push(Box::new(layer));
        }
        Ok(rules)
    }
}

fn info(
    id: String,
    summary: String,
    help: String,
    bad: Vec<String>,
    good: Vec<String>,
) -> Result<RuleInfo> {
    if help.trim().is_empty() {
        bail!("the `message` of `{id}` is empty: say what to do instead");
    }
    Ok(RuleInfo {
        name: id,
        summary,
        help,
        default: true,
        needs_python: None,
        until_python: None,
        bad,
        good,
    })
}

fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("`{id}` is not a rule id: use letters, digits and dashes");
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Ban {
    id: String,
    names: Vec<String>,
    message: String,
    /// The full name of what to use instead.
    #[serde(rename = "use")]
    replacement: Option<String>,
    /// Whether a library no longer has these names.
    #[serde(default)]
    removed: bool,
    /// What to do when the type of the object is not known.
    #[serde(default)]
    unknown: Unknown,
    #[serde(default)]
    bad: Vec<String>,
    #[serde(default)]
    good: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
enum Unknown {
    Ignore,
    /// Report it as possible, so that someone can judge it, unless it can hardly be the target.
    #[default]
    Likely,
    /// Report every one.
    Report,
}

impl Ban {
    fn into_rule(self) -> Result<BanRule> {
        check_id(&self.id)?;
        if self.names.is_empty() {
            bail!("the ban `{}` has no names", self.id);
        }
        let summary = format!("Bans `{}`.", self.names.join("`, `"));
        let unknown = match self.unknown {
            Unknown::Ignore => UnknownObject::Ignore,
            Unknown::Likely => UnknownObject::Likely,
            Unknown::Report => UnknownObject::Report,
        };
        Ok(BanRule {
            targets: self
                .names
                .into_iter()
                .map(|name| Target {
                    name,
                    unknown,
                    is_removed: self.removed,
                })
                .collect(),
            replacement: self.replacement,
            info: info(self.id, summary, self.message, self.bad, self.good)?,
        })
    }
}

struct BanRule {
    info: RuleInfo,
    targets: Vec<Target>,
    replacement: Option<String>,
}

impl Rule for BanRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn replacement(&self) -> Option<&str> {
        self.replacement.as_deref()
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        if found.resolution.is_certain() {
            report.report(found.range, format!("`{}` is banned", found.target.name));
            return;
        }
        // One finding for all that it may be.
        if found.candidates.first() == Some(&found.target) {
            let doubt = match found.resolution {
                Resolution::MixedIn => {
                    "this class doesn't define it, but one that inherits from it may have it"
                }
                Resolution::Protocol => "its class fits the Protocol that the object is typed as",
                Resolution::SomeTypes => "not every type that it may be has it",
                _ => "the object, or a class it inherits from, has no known type",
            };
            let names: Vec<&str> = found.candidates.iter().map(|it| it.name.as_str()).collect();
            report.report_possible(
                found.range,
                format!(
                    "this may be `{}`, which is banned: {doubt}",
                    names.join("` or `")
                ),
            );
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Require {
    id: String,
    /// The names of the functions or classes that the rule is about, one of the two.
    functions: Option<OneOrMany>,
    classes: Option<OneOrMany>,
    /// The full names of what they must have, one of the two. Any of several will do.
    decorator: Option<OneOrMany>,
    base: Option<OneOrMany>,
    message: String,
    #[serde(default)]
    bad: Vec<String>,
    #[serde(default)]
    good: Vec<String>,
}

impl Require {
    fn into_rule(self) -> Result<RequireRule> {
        check_id(&self.id)?;
        let id = &self.id;
        let (of_classes, chosen) = match (self.functions, self.classes) {
            (Some(names), None) => (false, names.into_vec()),
            (None, Some(names)) => (true, names.into_vec()),
            _ => bail!(
                "`{id}` needs either `functions` or `classes`, with the names that it is about"
            ),
        };
        let (decorators, bases) = match (self.decorator, self.base) {
            (Some(names), None) => (names.into_vec(), Vec::new()),
            (None, Some(names)) => (Vec::new(), names.into_vec()),
            _ => bail!(
                "`{id}` needs either `decorator` or `base`, with the full name of what must be there"
            ),
        };
        if !of_classes && !bases.is_empty() {
            bail!(
                "`{id}` asks for a `base`, which only classes can have. Use `classes` instead of `functions`"
            );
        }
        if chosen.is_empty() || (decorators.is_empty() && bases.is_empty()) {
            bail!("`{id}` has an empty list, so it would never find anything");
        }
        let patterns = chosen
            .iter()
            .map(|text| name_pattern(text))
            .collect::<Result<_>>()
            .with_context(|| format!("in `{id}`"))?;
        let kind = if of_classes { "class" } else { "function" };
        let about = format!("{kind} called `{}`", chosen.join("` or `"));
        let missing = if bases.is_empty() {
            let names: Vec<&str> = decorators
                .iter()
                .map(|name| name.strip_prefix("builtins.").unwrap_or(name))
                .collect();
            format!("must have the decorator `@{}`", names.join("` or `@"))
        } else {
            format!("must inherit from `{}`", bases.join("` or `"))
        };
        let summary = format!("Every {about} {missing}.");
        // An object without a known type may have the decorator as an attribute.
        let targets = decorators.into_iter().map(|name| Target {
            name,
            unknown: UnknownObject::Report,
            is_removed: false,
        });
        Ok(RequireRule {
            of_classes,
            patterns,
            about,
            missing,
            targets: targets.collect(),
            bases,
            info: info(self.id, summary, self.message, self.bad, self.good)?,
        })
    }
}

/// Reads `handle_*` or `*View.get`. A `*` at the start leaves out names that start with `_`, as a shell leaves out hidden
/// files.
fn name_pattern(text: &str) -> Result<Regex> {
    let mut regex = String::from("^");
    for (index, part) in text.split('.').enumerate() {
        let is_name = |letter: char| letter.is_alphanumeric() || letter == '_' || letter == '*';
        if part.is_empty() || !part.chars().all(is_name) {
            bail!(
                "`{text}` is not a name such as `handle_*` or `*View.get`, in which `*` stands for any part of a name"
            );
        }
        if index > 0 {
            regex.push_str(r"\.");
        }
        let rest = part.trim_start_matches('*');
        if rest.len() < part.len() {
            regex.push_str(if rest.is_empty() {
                r"[^_.][^.]*"
            } else {
                r"([^_.][^.]*)?"
            });
        }
        regex.push_str(&rest.replace('*', "[^.]*"));
    }
    regex.push('$');
    Ok(Regex::new(&regex)?)
}

struct RequireRule {
    info: RuleInfo,
    /// Whether it is about classes, and not about functions.
    of_classes: bool,
    /// The names of what it is about, from the top level of the file down.
    patterns: Vec<Regex>,
    /// See [`Rule::is_about`].
    about: String,
    /// What is said about one that does not have it.
    missing: String,
    /// The decorators.
    targets: Vec<Target>,
    bases: Vec<String>,
}

impl RequireRule {
    /// Whether what is required is there, or may be.
    fn is_met(
        &self,
        file: &FileContext,
        name: &Identifier,
        decorators: &[Decorator],
        class: Option<&StmtClassDef>,
        report: &Reporter,
    ) -> bool {
        if let Some(class) = class
            && !self.bases.is_empty()
        {
            return file.inherits(class, &self.bases) != Some(false);
        }
        let is_required = |decorator: &Decorator| {
            // The core sent the uses of what is required before this.
            let made_by = map_callable(&decorator.expression);
            report.remembers(made_by)
                || made_by
                    .as_name_expr()
                    .is_some_and(|name| self.targets.iter().any(|it| file.holds(name, &it.name)))
        };
        decorators.iter().any(is_required)
            || decorators.iter().any(|it| is_overload(file, &it.expression))
            // It can't decorate itself.
            || self.targets.iter().any(|it| file.defines(name, &it.name))
    }
}

/// `@overload` only describes one way to call the function that follows.
fn is_overload(file: &FileContext, decorator: &Expr) -> bool {
    file.mentions("overload")
        && file.full_names(decorator).iter().any(|name| {
            matches!(
                name.as_str(),
                "typing.overload" | "typing_extensions.overload"
            )
        })
}

impl Rule for RequireRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn is_about(&self) -> Option<&str> {
        Some(&self.about)
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn classes(&self) -> &[String] {
        &self.bases
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        report.remember(found.range);
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let mut search = Definitions {
            rule: self,
            file,
            report,
            inside: String::new(),
        };
        search.visit_body(&file.module().body);
    }
}

/// Goes through the functions and classes of a file, but not into functions.
struct Definitions<'r, 'a> {
    rule: &'r RequireRule,
    file: &'r FileContext<'a>,
    report: &'r mut Reporter,
    /// The classes around this place, each with a dot after it.
    inside: String,
}

impl Definitions<'_, '_> {
    fn look_at(
        &mut self,
        name: &Identifier,
        decorators: &[Decorator],
        class: Option<&StmtClassDef>,
    ) {
        let full = format!("{}{name}", self.inside);
        if class.is_some() != self.rule.of_classes
            || !self.rule.patterns.iter().any(|it| it.is_match(&full))
        {
            return;
        }
        self.report.meet();
        if !self
            .rule
            .is_met(self.file, name, decorators, class, self.report)
        {
            let message = format!("`{full}` {}", self.rule.missing);
            self.report.report(name, message);
        }
    }
}

impl<'a> Visitor<'a> for Definitions<'_, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                self.look_at(&function.name, &function.decorator_list, None);
            }
            Stmt::ClassDef(class) => {
                self.look_at(&class.name, &class.decorator_list, Some(class));
                let before = self.inside.len();
                self.inside.push_str(&class.name);
                self.inside.push('.');
                self.visit_body(&class.body);
                self.inside.truncate(before);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, _: &'a Expr) {}
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct PatternConfig {
    id: String,
    #[serde(rename = "match")]
    pattern: OneOrMany,
    message: String,
    #[serde(default)]
    bad: Vec<String>,
    #[serde(default)]
    good: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(text) => vec![text],
            Self::Many(texts) => texts,
        }
    }
}

impl PatternConfig {
    fn into_rule(self) -> Result<PatternRule> {
        check_id(&self.id)?;
        let texts = self.pattern.into_vec();
        let patterns = texts
            .iter()
            .map(|text| Pattern::parse(text))
            .collect::<Result<_>>()
            .with_context(|| format!("in the pattern `{}`", self.id))?;
        let first = texts.first().map_or("", |text| text.trim());
        let shown = first.lines().next().unwrap_or_default();
        let more = if texts.len() > 1 || first.contains('\n') {
            " …"
        } else {
            ""
        };
        let summary = format!("Bans code shaped like `{shown}{more}`.");
        Ok(PatternRule {
            patterns,
            info: info(self.id, summary, self.message, self.bad, self.good)?,
        })
    }
}

struct PatternRule {
    info: RuleInfo,
    patterns: Vec<Pattern>,
}

impl Rule for PatternRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let mut matches: Vec<_> = self.patterns.iter().flat_map(|it| it.find(file)).collect();
        // Code that fits several of the patterns is one finding, and a certain one if any of them is.
        matches.sort_by_key(|it| (it.range.start(), it.range.end(), !it.certain));
        matches.dedup_by_key(|it| it.range);
        for found in matches {
            let text = file.text(found.range);
            let mut shown: String = text
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(LONGEST_SHOWN)
                .collect();
            if shown.len() < text.len() {
                shown.push_str(" …");
            }
            if found.certain {
                report.report(found.range, format!("`{shown}` has a banned shape"));
            } else {
                report.report_possible(
                    found.range,
                    format!(
                        "`{shown}` may have a banned shape: it can be compared with the \
                             pattern in too many ways to try them all"
                    ),
                );
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct TextConfig {
    id: String,
    regex: String,
    #[serde(rename = "in", default)]
    place: Place,
    message: String,
    #[serde(default)]
    bad: Vec<String>,
    #[serde(default)]
    good: Vec<String>,
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Place {
    /// The whole file, as text.
    #[default]
    File,
    Comments,
    /// String literals, docstrings included.
    Strings,
}

impl TextConfig {
    fn into_rule(self) -> Result<TextRule> {
        check_id(&self.id)?;
        // `^` and `$` mean the ends of a line, on Windows too, which is what a rule about text expects.
        let regex = Regex::new(&format!("(?mR){}", self.regex))
            .with_context(|| format!("in the text rule `{}`", self.id))?;
        if regex.is_match("") {
            bail!("the regex of `{}` matches empty text", self.id);
        }
        let place = match self.place {
            Place::File => "text",
            Place::Comments => "comments",
            Place::Strings => "strings",
        };
        let summary = format!("Bans {place} matching `{}`.", self.regex);
        Ok(TextRule {
            regex,
            place: self.place,
            info: info(self.id, summary, self.message, self.bad, self.good)?,
        })
    }
}

struct TextRule {
    info: RuleInfo,
    regex: Regex,
    place: Place,
}

impl TextRule {
    fn search(&self, file: &FileContext, range: TextRange, report: &mut Reporter) {
        for found in self.regex.find_iter(file.text(range)) {
            let shown = found.as_str().trim();
            if shown.is_empty() {
                let mut letters = found.as_str().chars();
                let shown: String = letters
                    .by_ref()
                    .take(LONGEST_SHOWN)
                    .flat_map(char::escape_debug)
                    .collect();
                let more = if letters.next().is_some() { " …" } else { "" };
                let message = if found.is_empty() {
                    "this place is banned: the regex matches here without taking any text"
                        .to_string()
                } else {
                    format!("the white space `{shown}{more}` is banned")
                };
                report.report(range_in(range, found), message);
                continue;
            }
            // `^\s*` also takes the empty lines above, and the finding is not about those.
            let start = found.end() - found.as_str().trim_start().len();
            let place = TextRange::new(size(start), size(found.end())) + range.start();
            let first = shown.lines().next().unwrap_or_default();
            let more = if first.len() < shown.len() {
                " …"
            } else {
                ""
            };
            report.report(place, format!("`{first}{more}` is banned text"));
        }
    }
}

impl Rule for TextRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if self.place == Place::File {
            self.search(file, file.text_range(), report);
            return;
        }
        for token in file.tokens() {
            let wanted = match token.kind() {
                TokenKind::Comment => self.place == Place::Comments,
                TokenKind::String | TokenKind::FStringMiddle | TokenKind::TStringMiddle => {
                    self.place == Place::Strings
                }
                _ => false,
            };
            if wanted {
                self.search(file, token.range(), report);
            }
        }
    }
}

/// The rule of each layer that may not import all the others.
fn layer_rules(config: &mut PluginConfig) -> Result<Vec<LayerRule>> {
    let layers = config.layers().to_vec();
    let mut modules: Vec<Vec<Importable>> = Vec::new();
    for (index, layer) in layers.iter().enumerate() {
        check_id(&layer.id)?;
        if layers[..index].iter().any(|other| other.id == layer.id) {
            bail!("two layers are called `{}`", layer.id);
        }
        if layer.paths.is_empty() {
            bail!("the layer `{}` has no paths", layer.id);
        }
        for name in &layer.may_import {
            if !layers.iter().any(|other| other.id == *name) {
                bail!(
                    "the layer `{}` may import `{name}`, which is not a layer",
                    layer.id
                );
            }
        }
        let mut own: Vec<Importable> = Vec::new();
        for path in &layer.paths {
            let part = config
                .importable(path)
                .with_context(|| format!("in the layer `{}`", layer.id))?;
            // A folder says enough about what is in it.
            if !own.iter().any(|it| is_inside(&part.path, &it.path, '/')) {
                own.retain(|it| !is_inside(&it.path, &part.path, '/'));
                own.push(part);
            }
        }
        for (other, theirs) in layers.iter().zip(&modules) {
            let theirs: Vec<&String> = theirs.iter().flat_map(|it| &it.names).collect();
            let shared = own.iter().flat_map(|it| &it.names).find(|mine| {
                theirs
                    .iter()
                    .any(|it| is_inside(it, mine, '.') || is_inside(mine, it, '.'))
            });
            if let Some(module) = shared {
                bail!(
                    "the layers `{}` and `{}` overlap at `{module}`, so nobody can tell which one it is in",
                    other.id,
                    layer.id
                );
            }
        }
        modules.push(own);
    }
    let mut rules = Vec::new();
    for layer in &layers {
        let others = || layers.iter().zip(&modules);
        let (refused, allowed): (Vec<_>, Vec<_>) = others()
            .filter(|(other, _)| other.id != layer.id)
            .partition(|(other, _)| layer.refuses(other));
        if refused.is_empty() {
            continue;
        }
        rules.push(LayerRule::new(layer, &refused, &allowed)?);
    }
    if rules.is_empty() && !layers.is_empty() {
        bail!("every layer may import all the others, so `[[layer]]` would never find anything");
    }
    Ok(rules)
}

/// Whether `inner` is `outer` or in it, for modules with a dot between their parts, or paths with a slash.
fn is_inside(inner: &str, outer: &str, between: char) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(between))
}

/// Where `from ..model import page` in the file `path` looks: `src/app/model` for `src/app/view/window.py`.
fn folder_of_import(path: &str, level: u32, module: Option<&str>) -> Option<String> {
    let mut folder: Vec<&str> = path.split('/').collect();
    for _ in 0..level {
        folder.pop()?;
    }
    folder.extend(module.iter().flat_map(|module| module.split('.')));
    Some(folder.join("/"))
}

/// A layer, and what is in it.
type Members<'a> = (&'a Layer, &'a Vec<Importable>);

struct LayerRule {
    info: RuleInfo,
    /// What the layers have that this one may not import.
    refused: Vec<Refused>,
    /// Every name of each of them.
    targets: Vec<Target>,
}

struct Refused {
    layer: String,
    part: Importable,
}

impl LayerRule {
    fn new(layer: &Layer, refused: &[Members], allowed: &[Members]) -> Result<Self> {
        let names = |layers: &[Members]| {
            let names: Vec<&str> = layers.iter().map(|(it, _)| it.id.as_str()).collect();
            format!("`{}`", names.join("`, `"))
        };
        let imports = |layers: &[Members]| {
            let parts = layers.iter().flat_map(|(_, parts)| parts.iter());
            parts
                .map(|part| format!("import {}", part.names[0]))
                .collect()
        };
        let summary = format!("Keeps `{}` from importing {}.", layer.id, names(refused));
        let may = if allowed.is_empty() {
            "import none of the others".to_string()
        } else {
            format!("only import {}", names(allowed))
        };
        let help = format!(
            "The layer `{}` may {may}. Move the code to the layer it belongs in, or have the caller \
             pass in what this needs.",
            layer.id
        );
        let info = info(
            layer.id.clone(),
            summary,
            help,
            imports(refused),
            imports(allowed),
        )?;
        let refused: Vec<Refused> = refused
            .iter()
            .flat_map(|(other, parts)| {
                parts.iter().map(|part| Refused {
                    layer: other.id.clone(),
                    part: part.clone(),
                })
            })
            .collect();
        Ok(Self {
            info,
            targets: refused
                .iter()
                .flat_map(|it| it.part.names.iter().map(Target::new))
                .collect(),
            refused,
        })
    }

    fn by_path(&self, path: &str) -> Option<&Refused> {
        self.refused
            .iter()
            .find(|it| is_inside(path, &it.part.path, '/'))
    }

    fn report(&self, at: impl Ranged, refused: &Refused, report: &mut Reporter) {
        report.report(
            at,
            format!(
                "`{}` is in the layer `{}`, which `{}` may not import",
                refused.part.names[0], refused.layer, self.info.name
            ),
        );
    }
}

impl Rule for LayerRule {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        let refused = self
            .refused
            .iter()
            .find(|it| it.part.names.contains(&found.target.name));
        if let Some(refused) = refused {
            self.report(found.range, refused, report);
        }
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    /// Finds relative imports that go above the folders in `src`, which have no full name and lead to no target.
    fn on_stmt(&self, file: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::ImportFrom(import) = stmt else {
            return;
        };
        if import.level == 0 {
            return;
        }
        let module = import.module.as_deref();
        let Some(from) = folder_of_import(file.path(), import.level, module) else {
            return;
        };
        let mut found = Vec::new();
        if let Some(refused) = self.by_path(&from) {
            found.push((import.range(), refused));
        } else {
            // From the root itself, there is nothing before the name.
            let before = if from.is_empty() {
                String::new()
            } else {
                format!("{from}/")
            };
            found.extend(import.names.iter().filter_map(|alias| {
                let path = format!("{before}{}", alias.name);
                Some((alias.range(), self.by_path(&path)?))
            }));
        }
        for (range, refused) in found {
            if !report.has_reported(range) {
                self.report(range, refused, report);
            }
        }
    }
}
