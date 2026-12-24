//! The only module that talks to ty.
//!
//! ty's libraries change without notice, so everything the rest of guardlint needs from
//! them goes through here: opening a project, resolving names, and naming types.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use ruff_db::Db as SourceDb;
use ruff_db::diagnostic::Diagnostic;
use ruff_db::files::{File, Files, system_path_to_file};
use ruff_db::parsed::{ParsedModuleRef, parsed_module};
use ruff_db::source::{SourceText, line_index, source_text};
use ruff_db::system::{OsSystem, System, SystemPath, SystemPathBuf};
use ruff_db::vendored::VendoredFileSystem;
use ruff_python_parser::Parsed;
use ruff_source_file::LineIndex;
use tempfile::TempDir;
use ty_module_resolver::{Db as ModuleDb, FallibleStrategy, SearchPathSettings};
use ty_python_core::platform::PythonPlatform;
use ty_python_core::program::ProgramSettings;
use ty_python_core::{Db as CoreDb, Program, ProgramFile};
use ty_python_semantic::dependency::DependencyMetadata;
use ty_python_semantic::lint::{LintRegistry, RuleSelection};
use ty_python_semantic::types::{SpecialFormType, Type};
use ty_python_semantic::{
    AnalysisSettings, Db as SemanticDb, HasType, ImportAliasResolution, PythonEnvironment,
    PythonVersionWithSource, ResolvedDefinition, SemanticModel, SysPrefixPathOrigin,
    default_lint_registry, definitions_for_attribute, definitions_for_imported_symbol,
    definitions_for_name,
};

use crate::Ranged;
use crate::ast::token::Tokens;
use crate::ast::{
    AnyNodeRef, AtomicNodeIndex, Expr, ExprAttribute, ExprContext, ExprName, ExprStringLiteral,
    Identifier, ModExpression, StmtImportFrom,
};
use crate::config::{Config, Environment};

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
        for (name, (kind, definitions)) in
            names.iter().zip(self.kinds.iter().zip(&resolver.targets))
        {
            if matches!(kind, TargetKind::Symbol(_)) && definitions.is_empty() {
                bail!(
                    "`{name}` does not exist, so a rule about it would never match. \
                     Check the spelling, and use the full name, such as `builtins.getattr`."
                );
            }
        }
        Ok(())
    }

    /// A handle to the same project for another thread.
    pub(crate) fn share(&self) -> Self {
        Self {
            db: self.db.clone(),
            probe: self.probe.clone(),
            kinds: self.kinds.clone(),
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
}

/// One thread's view of the project, with every target already resolved.
pub(crate) struct Resolver<'db> {
    db: &'db Database,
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
            add_definitions_of_value(&file.model, held, &mut found);
        }
        self.matching(&found, targets)
    }

    /// Like [`Self::name_is`], for a name inside a string that ty did not read as a type.
    pub(crate) fn name_in_string_is(
        &self,
        file: &OpenFile<'db>,
        name: &ExprName,
        string: &ExprStringLiteral,
        targets: &[usize],
    ) -> Vec<usize> {
        // ty knows the string, but not the name, so the string says where to look from.
        let found = definitions_for_name(
            &file.model,
            name.id.as_str(),
            AnyNodeRef::ExprStringLiteral(string),
            ImportAliasResolution::ResolveAliases,
        );
        self.matching(&found, targets)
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

/// What stands in the brackets of `thing[...]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Brackets {
    /// As in `list["Thing"]`.
    Types,
    /// As in `Annotated["Thing", "text"]`.
    TypeThenValues,
    /// As in `Literal["text"]` and `dictionary["key"]`.
    Values,
    Unknown,
}

impl<'db> OpenFile<'db> {
    pub(crate) fn tokens(&self) -> &Tokens {
        self.module.tokens(self.model.db())
    }

    /// Reads a string that ty takes for a type. The code in it is not part of the file's tree, so
    /// only the `OpenFile` that comes with it can answer questions about that code.
    pub(crate) fn enter_type(
        &self,
        string: &ExprStringLiteral,
    ) -> Option<(Parsed<ModExpression>, Self)> {
        let (inside, model) = self.model.enter_string_annotation(string)?;
        let file = Self {
            model,
            module: self.module.clone(),
            source: self.source.clone(),
            lines: self.lines.clone(),
        };
        Some((inside, file))
    }

    /// What the brackets after an expression hold.
    pub(crate) fn brackets(&self, expr: &Expr) -> Brackets {
        match expr.inferred_type(&self.model) {
            Some(Type::SpecialForm(SpecialFormType::Literal)) => Brackets::Values,
            Some(Type::SpecialForm(SpecialFormType::Annotated)) => Brackets::TypeThenValues,
            Some(Type::SpecialForm(_)) => Brackets::Types,
            // `Color["RED"]` is a member of an enum.
            Some(Type::ClassLiteral(_))
                if self.has_attribute(expr, "__members__") == Some(true) =>
            {
                Brackets::Values
            }
            Some(Type::ClassLiteral(_)) => Brackets::Types,
            // A dictionary, for example.
            Some(Type::NominalInstance(_)) => Brackets::Values,
            _ => Brackets::Unknown,
        }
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
        Some(found.display(self.model.db(), &environment).to_string())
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
