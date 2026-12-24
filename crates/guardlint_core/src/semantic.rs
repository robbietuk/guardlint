//! The only module that talks to ty.
//!
//! ty's libraries change without notice, so everything the rest of guardlint needs from
//! them goes through here: opening a project, resolving names, and naming types.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result, bail};
use regex::Regex;
use ruff_db::Db as SourceDb;
use ruff_db::diagnostic::Diagnostic;
use ruff_db::files::{File, Files, system_path_to_file};
use ruff_db::parsed::{ParsedModuleRef, parsed_module};
use ruff_db::source::{SourceText, line_index, source_text};
use ruff_db::system::{OsSystem, System, SystemPath, SystemPathBuf};
use ruff_db::vendored::VendoredFileSystem;
use ruff_source_file::LineIndex;
use tempfile::TempDir;
use ty_module_resolver::{Db as ModuleDb, FallibleStrategy, SearchPath, SearchPathSettings};
use ty_python_core::platform::PythonPlatform;
use ty_python_core::program::ProgramSettings;
use ty_python_core::{Db as CoreDb, Program, ProgramFile};
use ty_python_semantic::dependency::DependencyMetadata;
use ty_python_semantic::lint::{LintRegistry, RuleSelection};
use ty_python_semantic::types::Type;
use ty_python_semantic::{
    AnalysisSettings, Db as SemanticDb, HasType, ImportAliasResolution, PythonEnvironment,
    PythonVersionWithSource, ResolvedDefinition, SemanticModel, SysPrefixPathOrigin,
    default_lint_registry, definitions_for_attribute, definitions_for_imported_symbol,
    definitions_for_name,
};

use crate::Ranged;
use crate::ast::token::Tokens;
use crate::ast::{
    AnyNodeRef, AtomicNodeIndex, Expr, ExprAttribute, ExprContext, ExprName, Identifier,
    StmtImportFrom,
};
use crate::config::{Config, Environment};

/// ty's mark for a type that is defined by itself. Where it appears depends on which thread got
/// there first, so a rule that sees it could differ from run to run. A class of the user's own with
/// this exact name is not told apart.
static UNSETTLED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bDivergent\b").expect("the pattern is valid"));
/// The text in types such as `Literal["a"]`.
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'"#).expect("the pattern is valid")
});

#[salsa::db]
#[derive(Clone)]
struct Database {
    storage: salsa::Storage<Self>,
    files: Arc<Files>,
    system: OsSystem,
    vendored: VendoredFileSystem,
    lints: Arc<RuleSelection>,
    analysis: Arc<AnalysisSettings>,
    settings: Arc<ProgramSettings>,
    root: SystemPathBuf,
}

#[salsa::db]
impl salsa::Database for Database {}

#[salsa::db]
impl SourceDb for Database {
    fn vendored(&self) -> &VendoredFileSystem {
        &self.vendored
    }
    fn system(&self) -> &dyn System {
        &self.system
    }
    fn files(&self) -> &Files {
        &self.files
    }
}

#[salsa::db]
impl ModuleDb for Database {}

#[salsa::db]
impl CoreDb for Database {
    fn should_check_file(&self, _: File) -> bool {
        true
    }
}

#[salsa::db]
impl SemanticDb for Database {
    fn check_file(&self, _: File) -> Vec<Diagnostic> {
        Vec::new()
    }
    fn program_file(&self, file: File) -> ProgramFile<'_> {
        Program::from_settings(self, &self.settings).program_file(self, file)
    }
    fn project_root(&self, _: File) -> &SystemPath {
        &self.root
    }
    fn python_version_with_source(&self, _: File) -> &PythonVersionWithSource {
        &self.settings.python_version
    }
    fn rule_selection(&self, _: File) -> &RuleSelection {
        &self.lints
    }
    fn lint_registry(&self) -> &LintRegistry {
        default_lint_registry()
    }
    fn analysis_settings(&self, _: File) -> &AnalysisSettings {
        &self.analysis
    }
    fn dependency_metadata(&self, _: File) -> Option<&DependencyMetadata> {
        None
    }
    fn verbose(&self) -> bool {
        false
    }
    fn is_open_file(&self, _: File) -> bool {
        false
    }
    fn dyn_clone(&self) -> Box<dyn SemanticDb> {
        Box::new(self.clone())
    }
}

/// Finds the project's Python environment.
///
/// The project's own `.venv` comes before an activated one, because pre-commit runs its
/// hooks inside an activated environment that holds only the hook.
pub(crate) fn find_environment(
    config: &Config,
) -> Result<(Environment, Option<PythonEnvironment>)> {
    let system = OsSystem::new(utf8(&config.root)?);
    let open = |path: PathBuf, origin| -> Result<PythonEnvironment> {
        PythonEnvironment::new(utf8(&path)?, origin, &system)
            .map_err(|error| anyhow::anyhow!("{error}"))
            .with_context(|| format!("could not use the environment {}", path.display()))
    };
    let local = config.root.join(".venv");
    let found = if let Some(python) = &config.python {
        let path = crate::files::absolute(&config.root, python);
        Some(open(path, SysPrefixPathOrigin::PythonCliFlag)?)
    } else if local.is_dir()
        && let Ok(found) = open(local, SysPrefixPathOrigin::LocalVenv)
    {
        Some(found)
    } else {
        PythonEnvironment::discover(None, &system).unwrap_or_default()
    };
    let environment = Environment {
        root: config.root.clone(),
        prefix: found
            .as_ref()
            .filter(|found| found.is_virtual())
            .map(|found| found.sys_prefix().as_std_path().to_path_buf()),
    };
    Ok((environment, found))
}

/// What a target name turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    /// Compare definitions. Holds the statement in the probe file that names the target.
    Symbol(usize),
    /// Compare import statements.
    Module,
    /// The package is not installed, so compare import names.
    ImportName,
}

/// An open project, ready to be shared between threads by cloning the database.
pub(crate) struct Project {
    db: Database,
    probe: SystemPathBuf,
    pub kinds: Vec<TargetKind>,
    /// Targets in the standard library that a file of the project hides, as in a project with its
    /// own `operator.py`. They are compared by import name.
    pub hidden: Vec<String>,
    // Holds the probe file for as long as the project is open.
    probe_folder: Arc<TempDir>,
}

impl Project {
    /// Opens the project and works out what each target name refers to.
    ///
    /// The names are written to a small Python file and resolved by ty like any other code,
    /// so `requests.get` leads to the same definition here as it does in the user's files.
    pub(crate) fn open(
        config: &Config,
        environment: Option<PythonEnvironment>,
        names: &[&str],
    ) -> Result<Self> {
        let root = utf8(&config.root)?;
        let system = OsSystem::new(&root);
        let vendored = ty_vendored::file_system().clone();
        let mut roots = Vec::new();
        for path in config.source_roots()? {
            roots.push(utf8(&path)?);
        }
        let mut search = SearchPathSettings::new(roots);
        let mut version = PythonVersionWithSource::default();
        if let Some(environment) = &environment
            && let Ok(packages) = environment.site_packages_paths(&system)
        {
            if let Some(found) = environment
                .python_version_from_metadata()
                .cloned()
                .or_else(|| packages.python_version_from_layout())
            {
                version = found;
            }
            search.site_packages_paths = packages.into_vec();
        }
        let search_paths = search
            .to_search_paths(&system, &vendored, &FallibleStrategy)
            .map_err(|error| anyhow::anyhow!("{error}"))?;

        let folder = tempfile::tempdir().context("could not create a temporary folder")?;
        let probe = utf8(&folder.path().canonicalize()?)?.join("guardlint_probe.py");
        let db = Database {
            storage: salsa::Storage::new(None),
            files: Arc::new(Files::default()),
            system,
            vendored,
            lints: Arc::new(RuleSelection::from_registry(default_lint_registry())),
            analysis: Arc::new(AnalysisSettings::default()),
            settings: Arc::new(ProgramSettings {
                python_version: version,
                python_platform: PythonPlatform::default(),
                python_environment: Ok(environment),
                search_paths,
            }),
            root,
        };
        db.settings.search_paths.try_register_static_roots(&db);

        let mut project = Self {
            db,
            probe,
            kinds: Vec::new(),
            hidden: Vec::new(),
            probe_folder: Arc::new(folder),
        };
        project.write_probe(names)?;
        Ok(project)
    }

    fn write_probe(&mut self, names: &[&str]) -> Result<()> {
        // An empty file is enough to ask which part of each name is a module.
        let empty = utf8(&self.probe_folder.path().canonicalize()?)?.join("guardlint_modules.py");
        std::fs::write(empty.as_std_path(), "")?;
        let model = self.db.model(&empty)?;
        let mut source = String::new();
        let mut statements = 0;
        // Names without a module. Python finds builtins that way, but a target needs a module.
        let mut bare: Vec<(&str, usize)> = Vec::new();
        let mut kinds = Vec::with_capacity(names.len());
        for name in names {
            let parts: Vec<&str> = name.split('.').collect();
            if parts.iter().any(|part| !is_identifier(part)) {
                bail!("`{name}` is not a dotted Python name");
            }
            let module_parts = (1..=parts.len())
                .rev()
                .find(|&count| {
                    model
                        .resolve_module(Some(&parts[..count].join(".")), 0)
                        .is_some()
                })
                .unwrap_or(0);
            if module_parts == 0 && parts.len() == 1 {
                source += &format!("{name}\n");
                bare.push((*name, statements));
                statements += 1;
            }
            kinds.push(if module_parts == 0 {
                TargetKind::ImportName
            } else if module_parts == parts.len() {
                TargetKind::Module
            } else {
                source += &format!("import {}\n{name}\n", parts[..module_parts].join("."));
                statements += 2;
                TargetKind::Symbol(statements - 1)
            });
        }
        std::fs::write(self.probe.as_std_path(), source)?;
        self.kinds = kinds;

        let probe = self.db.model(&self.probe)?;
        let module = parsed_module(&self.db, probe.python_file()).load(&self.db);
        for (name, statement) in bare {
            if let Some(stmt) = module.syntax().body[statement].as_expr_stmt()
                && !definitions(&probe, &stmt.value).is_empty()
            {
                bail!("`{name}` needs its module. Write `builtins.{name}`.");
            }
        }

        let resolver = self.resolver()?;
        let mut hidden = Vec::new();
        for (index, (name, (kind, definitions))) in names
            .iter()
            .zip(self.kinds.iter().zip(&resolver.targets))
            .enumerate()
        {
            if matches!(kind, TargetKind::Symbol(_)) && definitions.is_empty() {
                if self.db.hides_standard_library(&model, name) {
                    hidden.push(index);
                    continue;
                }
                bail!(
                    "`{name}` does not exist, so a rule about it would never match. \
                     Check the spelling, and use the full name, such as `builtins.getattr`."
                );
            }
        }
        for index in hidden {
            self.kinds[index] = TargetKind::ImportName;
            self.hidden.push(names[index].to_string());
        }
        Ok(())
    }

    /// A handle to the same project for another thread.
    pub(crate) fn share(&self) -> Self {
        Self {
            db: self.db.clone(),
            probe: self.probe.clone(),
            kinds: self.kinds.clone(),
            hidden: self.hidden.clone(),
            probe_folder: self.probe_folder.clone(),
        }
    }

    pub(crate) fn resolver(&self) -> Result<Resolver<'_>> {
        let model = self.db.model(&self.probe)?;
        let module = parsed_module(&self.db, model.python_file()).load(&self.db);
        let body = &module.syntax().body;
        let targets = self
            .kinds
            .iter()
            .map(|kind| match kind {
                TargetKind::Symbol(index) => body[*index]
                    .as_expr_stmt()
                    .map_or_else(Vec::new, |stmt| definitions(&model, &stmt.value)),
                _ => Vec::new(),
            })
            .collect();
        Ok(Resolver {
            db: &self.db,
            probe: model,
            targets,
        })
    }
}

impl Database {
    fn model(&self, path: &SystemPath) -> Result<SemanticModel<'_>> {
        let file = system_path_to_file(self, path)
            .map_err(|error| anyhow::anyhow!("could not read {path}: {error}"))?;
        Ok(SemanticModel::new(self, self.program_file(file)))
    }

    /// Whether `name` is in the standard library, but its module has the same name as one of the
    /// project.
    fn hides_standard_library(&self, model: &SemanticModel, name: &str) -> bool {
        let first = name.split('.').next().unwrap_or(name);
        let is_own = model
            .resolve_module(Some(first), 0)
            .and_then(|module| module.search_path(self))
            .is_some_and(SearchPath::is_first_party);
        is_own && self.is_in_standard_library(name)
    }

    /// Goes by the text of the stub, since ty can't open a module that the project hides.
    fn is_in_standard_library(&self, name: &str) -> bool {
        let mut folder = "stdlib".to_string();
        let mut stub = None;
        for part in name.split('.') {
            let found = [
                format!("{folder}/{part}.pyi"),
                format!("{folder}/{part}/__init__.pyi"),
            ]
            .iter()
            .find_map(|path| self.vendored.read_to_string(path).ok());
            if found.is_none() {
                let words = |text: String| {
                    text.contains("import *")
                        || text
                            .split(|letter: char| letter != '_' && !letter.is_alphanumeric())
                            .any(|word| word == part)
                };
                return stub.is_some_and(words);
            }
            stub = found;
            folder = format!("{folder}/{part}");
        }
        true
    }
}

/// One thread's view of the project, with every target already resolved.
pub(crate) struct Resolver<'db> {
    db: &'db Database,
    probe: SemanticModel<'db>,
    targets: Vec<Vec<ResolvedDefinition<'db>>>,
}

/// One parsed file.
pub(crate) struct OpenFile<'db> {
    model: SemanticModel<'db>,
    pub module: ParsedModuleRef,
    pub source: SourceText,
    pub lines: LineIndex,
}

impl<'db> Resolver<'db> {
    pub(crate) fn open(&self, path: &Path) -> Result<OpenFile<'db>> {
        let model = self.db.model(&utf8(path)?)?;
        let source = source_text(self.db, model.file());
        if let Some(error) = source.read_error() {
            bail!("{error}");
        }
        Ok(OpenFile {
            module: parsed_module(self.db, model.python_file()).load(self.db),
            source,
            lines: line_index(self.db, model.file()),
            model,
        })
    }

    pub(crate) fn name_is(
        &self,
        file: &OpenFile<'db>,
        name: &ExprName,
        targets: &[usize],
    ) -> Vec<usize> {
        let mut found = definitions_of_name(&file.model, name);
        // Once a file assigns to `print`, that lookup gives only the assignment. The type still
        // tells what the name holds here, such as the builtin in `print = partial(print)`.
        if let Some(held) = name.inferred_type(&file.model) {
            if held == Type::Never {
                self.add_assigned(file, &mut found);
            }
            add_definitions_of_value(&file.model, held, &mut found);
        }
        self.matching(&found, targets)
    }

    /// Adds what the names in `found` were assigned. ty gives code that never runs no type, so
    /// there the assignments are all that says what a name may hold.
    fn add_assigned(&self, file: &OpenFile<'db>, found: &mut Vec<ResolvedDefinition<'db>>) {
        let mut next = 0;
        while let Some(resolved) = found.get(next) {
            next += 1;
            let Some(definition) = resolved.definition() else {
                continue;
            };
            if definition.program_file(self.db) != file.model.program_file() {
                continue;
            }
            let Some(value) = definition.kind(self.db).value(&file.module) else {
                continue;
            };
            let mut more = Vec::new();
            match (value, value.inferred_type(&file.model)) {
                (_, Some(held)) if held != Type::Never => {
                    add_definitions_of_value(&file.model, held, &mut more);
                }
                (Expr::Name(name), _) => {
                    more = definitions_of_name(&file.model, name);
                    // In `getattr = getattr`, the second one is the builtin.
                    if definition.name(self.db).as_deref() == Some(name.id.as_str()) {
                        more.extend(self.builtin(name));
                    }
                }
                _ => {}
            }
            for definition in more {
                if !found.contains(&definition) {
                    found.push(definition);
                }
            }
        }
    }

    /// The builtin with this name. The probe file assigns to no names, so it sees every builtin.
    fn builtin(&self, name: &ExprName) -> Vec<ResolvedDefinition<'db>> {
        let module = parsed_module(self.db, self.probe.python_file()).load(self.db);
        definitions_for_name(
            &self.probe,
            name.id.as_str(),
            AnyNodeRef::from(module.syntax()),
            ImportAliasResolution::ResolveAliases,
        )
    }

    pub(crate) fn attribute_is(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        targets: &[usize],
    ) -> Vec<usize> {
        self.matching(&definitions_for_attribute(&file.model, attribute), targets)
    }

    /// The full name of the module that `from ..a import b` reads from.
    pub(crate) fn module_name(
        &self,
        file: &OpenFile<'db>,
        import: &StmtImportFrom,
    ) -> Option<String> {
        let module = import.module.as_deref();
        let found = file.model.resolve_module(module, import.level)?;
        Some(found.name(self.db).to_string())
    }

    pub(crate) fn import_is(
        &self,
        file: &OpenFile<'db>,
        import: &StmtImportFrom,
        symbol: &str,
        targets: &[usize],
    ) -> Vec<usize> {
        let found = definitions_for_imported_symbol(
            &file.model,
            import,
            symbol,
            ImportAliasResolution::ResolveAliases,
        );
        self.matching(&found, targets)
    }

    fn matching(&self, found: &[ResolvedDefinition<'db>], targets: &[usize]) -> Vec<usize> {
        targets
            .iter()
            .copied()
            .filter(|&target| {
                self.targets[target]
                    .iter()
                    .any(|definition| found.contains(definition))
            })
            .collect()
    }
}

impl<'db> OpenFile<'db> {
    pub(crate) fn tokens(&self) -> &Tokens {
        self.module.tokens(self.model.db())
    }

    /// The type of an expression, unless ty knows nothing about it.
    fn known_type(&self, expr: &Expr) -> Option<Type<'db>> {
        expr.inferred_type(&self.model)
            .filter(|found| !matches!(found, Type::Dynamic(_)))
    }
}

/// Answers questions about types, without naming ty's own types.
pub(crate) trait FileTypeSource {
    fn type_name(&self, expr: &Expr) -> Option<String>;
    /// Whether an expression may be something that has no known type.
    fn is_unknown(&self, expr: &Expr) -> bool;
    /// Whether ty decided that this code never runs, and so gives it no type.
    fn is_unreachable(&self, expr: &Expr) -> bool;
    fn has_attribute(&self, expr: &Expr, name: &str) -> Option<bool>;
}

pub(crate) type FileTypes<'a> = &'a dyn FileTypeSource;

impl FileTypeSource for OpenFile<'_> {
    fn type_name(&self, expr: &Expr) -> Option<String> {
        let found = self.known_type(expr)?;
        let environment = self.model.program_environment();
        let shown = found.display(self.model.db(), &environment).to_string();
        (!UNSETTLED.is_match(&QUOTED.replace_all(&shown, ""))).then_some(shown)
    }

    fn is_unknown(&self, expr: &Expr) -> bool {
        expr.inferred_type(&self.model)
            .is_none_or(|found| may_be_dynamic(self.model.db(), found))
    }

    fn is_unreachable(&self, expr: &Expr) -> bool {
        matches!(expr.inferred_type(&self.model), Some(Type::Never))
    }

    fn has_attribute(&self, expr: &Expr, name: &str) -> Option<bool> {
        self.known_type(expr)?;
        // ty looks attributes up from code, so ask about `expr.name` as if it were written.
        let question = ExprAttribute {
            node_index: AtomicNodeIndex::NONE,
            range: expr.range(),
            value: Box::new(expr.clone()),
            attr: Identifier::new(name, expr.range()),
            ctx: ExprContext::Load,
        };
        Some(!definitions_for_attribute(&self.model, &question).is_empty())
    }
}

/// `if thing:` turns an unknown `thing` into an intersection, and a default of `None` into a
/// union. Part of each is still unknown.
fn may_be_dynamic<'db>(db: &'db dyn SemanticDb, found: Type<'db>) -> bool {
    match found {
        Type::Dynamic(_) => true,
        Type::Union(union) => union
            .elements(db)
            .iter()
            .any(|&part| may_be_dynamic(db, part)),
        Type::Intersection(both) => both.iter_positive(db).any(|part| may_be_dynamic(db, part)),
        _ => false,
    }
}

fn definitions<'db>(model: &SemanticModel<'db>, expr: &Expr) -> Vec<ResolvedDefinition<'db>> {
    match expr {
        Expr::Name(name) => definitions_of_name(model, name),
        Expr::Attribute(attribute) => definitions_for_attribute(model, attribute),
        _ => Vec::new(),
    }
}

fn definitions_of_name<'db>(
    model: &SemanticModel<'db>,
    name: &ExprName,
) -> Vec<ResolvedDefinition<'db>> {
    definitions_for_name(
        model,
        name.id.as_str(),
        AnyNodeRef::ExprName(name),
        ImportAliasResolution::ResolveAliases,
    )
}

/// Adds where a function or class was defined, or each one that `held` may be.
///
/// Other values are left out: the type of `int = 3` leads to `int`, but it is not that class.
fn add_definitions_of_value<'db>(
    model: &SemanticModel<'db>,
    held: Type<'db>,
    found: &mut Vec<ResolvedDefinition<'db>>,
) {
    let db = model.db();
    match held {
        Type::Union(union) => {
            for &element in union.elements(db) {
                add_definitions_of_value(model, element, found);
            }
        }
        Type::FunctionLiteral(_) | Type::ClassLiteral(_) => found.extend(
            held.definition(db, &model.program_environment())
                .and_then(|definition| definition.definition())
                .map(ResolvedDefinition::Definition),
        ),
        _ => {}
    }
}

fn is_identifier(text: &str) -> bool {
    let mut letters = text.chars();
    letters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && letters.all(|letter| letter == '_' || letter.is_alphanumeric())
}

fn utf8(path: &Path) -> Result<SystemPathBuf> {
    SystemPathBuf::from_path_buf(path.to_path_buf())
        .map_err(|path| anyhow::anyhow!("the path {} is not valid UTF-8", path.display()))
}
