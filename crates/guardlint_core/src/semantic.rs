//! The only module that talks to ty.
//!
//! ty's libraries change without notice, so everything the rest of guardlint needs from
//! them goes through here: opening a project, resolving names, and naming types.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result, bail};
use regex::Regex;
use ruff_db::Db as SourceDb;
use ruff_db::diagnostic::Diagnostic;
use ruff_db::files::{File, FileRange, Files, system_path_to_file};
use ruff_db::parsed::{ParsedModuleRef, parsed_module};
use ruff_db::source::{SourceText, SourceTextError, line_index, source_text};
use ruff_db::system::{OsSystem, System, SystemPath, SystemPathBuf};
use ruff_db::vendored::VendoredFileSystem;
use ruff_python_parser::Parsed;
use ruff_source_file::LineIndex;
use tempfile::TempDir;
use ty_module_resolver::{
    Db as ModuleDb, FallibleStrategy, Module, ModuleName, SearchPath, SearchPathSettings,
    file_to_module, resolve_real_module,
};
use ty_python_core::definition::{Definition, DefinitionKind};
use ty_python_core::place::{PlaceExpr, ScopedPlaceId};
use ty_python_core::platform::PythonPlatform;
use ty_python_core::program::ProgramSettings;
use ty_python_core::reachability_constraints::ScopedReachabilityConstraintId;
use ty_python_core::scope::{NodeWithScopeKind, NodeWithScopeRef, ScopeKind};
use ty_python_core::static_dunder_all::static_dunder_all;
use ty_python_core::symbol::{ScopedSymbolId, Symbol};
use ty_python_core::{
    BindingWithConstraintsIterator, Db as CoreDb, EnclosingSnapshotResult, FileScopeId, Program,
    ProgramFile, SemanticIndex, receiver_attribute_places, semantic_index,
};
use ty_python_semantic::dependency::DependencyMetadata;
use ty_python_semantic::lint::{LintRegistry, RuleSelection};
use ty_python_semantic::types::ide_support::{
    UnreachableKind, static_member_type_for_attribute, unreachable_ranges,
};
use ty_python_semantic::types::list_members::all_members;
use ty_python_semantic::types::{
    IntersectionType, KnownClass, SpecialFormType, Type, TypeDefinition, TypeDetail, TypeVarKind,
    UnionType,
};
use ty_python_semantic::{
    AnalysisSettings, Db as SemanticDb, HasType, ImportAliasResolution, PythonEnvironment,
    PythonVersionWithSource, ResolvedDefinition, SemanticModel, SysPrefixPathOrigin,
    default_lint_registry, definitions_for_attribute, definitions_for_imported_symbol,
    definitions_for_name, map_stub_definition,
};

use crate::ast::find_node::covering_node;
use crate::ast::helpers::map_callable;
use crate::ast::name::Name;
use crate::ast::token::Tokens;
use crate::ast::visitor::{Visitor, walk_stmt};
use crate::ast::{
    AnyNodeRef, AtomicNodeIndex, Decorator, Expr, ExprAttribute, ExprBinOp, ExprContext, ExprName,
    ExprNoneLiteral, ExprStringLiteral, Identifier, ModExpression, Operator, PythonVersion, Stmt,
    StmtImportFrom,
};
use crate::before::Before;
use crate::config::{Config, Environment};
use crate::imports::{
    Sources, binding, is_identifier, names_assigned_names, words, words_in_imports,
};
use crate::rule::{Catch, Resolution};
use crate::source::PythonFiles;
use crate::{Ranged, TextRange, TextSize, standard_library};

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
    system: PythonFiles,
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

/// Where to look for the packages that the project uses.
#[derive(Default)]
pub(crate) struct Packages {
    python: Option<PythonEnvironment>,
    /// The active conda environment, for what is not in `python`, when that is pre-commit's own.
    conda: Option<PythonEnvironment>,
}

impl Packages {
    /// The folder of the conda environment that is used besides the first one.
    pub(crate) fn conda_prefix(&self) -> Option<&Path> {
        let conda = self.conda.as_ref()?;
        Some(conda.sys_prefix().as_std_path())
    }
}

/// The conda environment that was active when pre-commit started guardlint in one of its own.
///
/// Conda's `base` does not count, because it is often active by chance.
fn conda_behind_pre_commit(
    own: &PythonEnvironment,
    system: &OsSystem,
) -> Option<PythonEnvironment> {
    if *own.origin() != SysPrefixPathOrigin::VirtualEnvVar
        || std::env::var_os("PRE_COMMIT").is_none()
    {
        return None;
    }
    // A hook can also run in an environment that the user activated or that `uv run` chose. That is
    // the right one. pre-commit gives its own this name, and prek, which does the same, this file.
    let folder = own.sys_prefix().as_std_path();
    let made_for_hook = folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("py_env-"))
        || folder.join(".prek-hook.json").is_file();
    if !made_for_hook {
        return None;
    }
    let prefix = system.env_var("CONDA_PREFIX").ok()?;
    let is = |variable, value: &str| system.env_var(variable).is_ok_and(|found| found == value);
    if prefix.is_empty()
        || is("_CONDA_ROOT", &prefix)
        || is("CONDA_DEFAULT_ENV", "base")
        || is("CONDA_DEFAULT_ENV", "root")
    {
        return None;
    }
    let conda = PythonEnvironment::new(prefix, SysPrefixPathOrigin::CondaPrefixVar, system).ok()?;
    // One without Python only holds tools.
    conda.site_packages_paths(system).ok()?;
    Some(conda)
}

/// Finds the project's Python environment.
///
/// The project's own `.venv` comes before an activated one, because pre-commit runs its
/// hooks inside an activated environment that holds only the hook.
pub(crate) fn find_environment(config: &Config) -> Result<(Environment, Packages)> {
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
            // Any that the project names is its own. Otherwise, one that belongs to the system is
            // only there by chance.
            .filter(|found| {
                config.python.is_some()
                    || found.is_virtual()
                    || *found.origin() == SysPrefixPathOrigin::CondaPrefixVar
            })
            .map(|found| found.sys_prefix().as_std_path().to_path_buf()),
        program: config
            .python
            .as_ref()
            .map(|python| crate::files::absolute(&config.root, python))
            .filter(|python| python.is_file()),
    };
    let conda = found
        .as_ref()
        .and_then(|own| conda_behind_pre_commit(own, &system));
    let packages = Packages {
        python: found,
        conda,
    };
    Ok((environment, packages))
}

/// What Python calls on the result of a call for `await`, `async with` and `async for`.
pub(crate) const WAITED_FOR: [&str; 3] = ["__await__", "__aenter__", "__aiter__"];

/// What a target name turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    /// Compare definitions.
    Symbol {
        /// The statement in the probe file that names the target.
        statement: usize,
        /// Whether it is an attribute of something in a module, rather than of the module.
        in_class: bool,
    },
    /// Compare import statements.
    Module,
    /// The package is not installed, so compare import names.
    ImportName,
}

/// An open project, ready to be shared between threads by cloning the database.
pub(crate) struct Project {
    /// Never dropped: guardlint opens a few projects at most, and ends, and the system frees it all at once.
    db: ManuallyDrop<Database>,
    probe: SystemPathBuf,
    /// A file with a function for each target, which calls it and asks for each of [`WAITED_FOR`].
    calls: SystemPathBuf,
    pub kinds: Vec<TargetKind>,
    /// Targets in the standard library that a file of the project hides, as in a project with its
    /// own `operator.py`. They are compared by import name.
    pub hidden: Vec<String>,
    /// Targets for which there is only a folder without a module, such as `docker/` with a
    /// Dockerfile in it. They are compared by import name, as if nothing was installed.
    pub only_folders: Vec<String>,
    /// Targets that their module may make with a `__getattr__` of its own. They are compared by import
    /// name.
    pub on_demand: Vec<String>,
    // Holds the probe file for as long as the project is open.
    probe_folder: Arc<TempDir>,
    /// See [`Resolver::for_any_version`]. All threads share the first, once one of them needs it.
    shared_any_version: Arc<Mutex<Option<ManuallyDrop<Database>>>>,
    any_version: OnceCell<Box<Project>>,
}

impl Project {
    /// Opens the project and works out what each target name refers to.
    ///
    /// The names are written to a small Python file and resolved by ty like any other code,
    /// so `requests.get` leads to the same definition here as it does in the user's files.
    ///
    /// With `before`, this is the project as it was then. A name that did not exist yet is no error.
    pub(crate) fn open(
        config: &Config,
        packages: Packages,
        names: &[&str],
        before: Option<Arc<Before>>,
    ) -> Result<Self> {
        let is_old = before.is_some();
        let then = before.as_ref().and_then(|before| before.settings(config));
        let root = utf8(&config.root)?;
        let system = PythonFiles::new(&root, before);
        let vendored = ty_vendored::file_system().clone();
        let mut roots = Vec::new();
        let was_dir = |path: &Path| {
            SystemPath::from_std_path(path).is_some_and(|path| system.is_directory(path))
        };
        let source_roots =
            |config: &Config| config.source_roots(|path| path.is_dir() || was_dir(path));
        // The settings may have named other folders then.
        let mut folders = then
            .and_then(|then| source_roots(&then).ok())
            .unwrap_or_default();
        folders.extend(source_roots(config)?);
        for path in folders {
            let path = utf8(&path)?;
            // One that is new was not there in an old project, which is no mistake in the settings.
            if system.is_directory(&path) && !roots.contains(&path) {
                roots.push(path);
            }
        }
        // In a package that is itself called `src`, `src/web/page.py` is `src.web.page`. ty names a
        // file after the first folder that holds it, and as `web.page` its `from ..db import x`
        // would lead nowhere.
        let package = root.join("src");
        if config.src.is_empty()
            && (package.join("__init__.py").as_std_path().is_file()
                || names.iter().any(|name| name.starts_with("src.")))
        {
            roots.sort_by_key(|path| *path == package);
        }
        let mut search = SearchPathSettings::new(roots);
        let mut version = PythonVersionWithSource::default();
        let Packages {
            python: environment,
            conda,
        } = packages;
        if let Some(environment) = &environment
            && let Ok(folders) = environment.site_packages_paths(&system)
        {
            if let Some(found) = environment
                .python_version_from_metadata()
                .cloned()
                .or_else(|| folders.python_version_from_layout())
            {
                version = found;
            }
            search.site_packages_paths = folders.into_vec();
        }
        if let Some(conda) = conda
            && let Ok(folders) = conda.site_packages_paths(&system)
        {
            search.site_packages_paths.extend(folders.into_vec());
        }
        let search_paths = search
            .to_search_paths(&system, &vendored, &FallibleStrategy)
            .map_err(|error| anyhow::anyhow!("{error}"))?;

        let folder = tempfile::tempdir().context("could not create a temporary folder")?;
        let inside = utf8(&folder.path().canonicalize()?)?;
        let probe = inside.join("guardlint_probe.py");
        let calls = inside.join("guardlint_calls.py");
        let db = Database {
            storage: salsa::Storage::new(None),
            files: Arc::new(Files::default()),
            system,
            vendored,
            lints: Arc::new(RuleSelection::from_registry(default_lint_registry())),
            analysis: Arc::new(AnalysisSettings::default()),
            settings: Arc::new(ProgramSettings {
                python_version: version,
                // The code for each system is checked on all of them, so that a result does not depend on
                // where guardlint runs.
                python_platform: PythonPlatform::All,
                python_environment: Ok(environment),
                search_paths,
            }),
            root,
        };
        db.settings.search_paths.try_register_static_roots(&db);

        let mut project = Self {
            db: ManuallyDrop::new(db),
            probe,
            calls,
            kinds: Vec::new(),
            hidden: Vec::new(),
            only_folders: Vec::new(),
            on_demand: Vec::new(),
            probe_folder: Arc::new(folder),
            shared_any_version: Arc::default(),
            any_version: OnceCell::new(),
        };
        project.write_probe(names, is_old)?;
        Ok(project)
    }

    fn write_probe(&mut self, names: &[&str], is_old: bool) -> Result<()> {
        // An empty file is enough to ask which part of each name is a module.
        let empty = utf8(&self.probe_folder.path().canonicalize()?)?.join("guardlint_modules.py");
        std::fs::write(empty.as_std_path(), "")?;
        let model = self.db.model(&empty)?;
        let mut source = String::new();
        // In functions, because nothing runs after a call to something like `sys.exit`.
        let mut calls = String::new();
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
            calls += "def _():\n    ";
            if module_parts == 0 {
                calls += "pass\n";
            } else {
                calls += &format!("import {}\n", parts[..module_parts].join("."));
                for method in WAITED_FOR {
                    calls += &format!("    {name}(...).{method}\n");
                }
                if parts.len() > module_parts + 1 {
                    let class = parts[..parts.len() - 1].join(".");
                    calls += &format!("    def _(object_with: {class}): object_with\n");
                }
            }
            kinds.push(if module_parts == 0 {
                TargetKind::ImportName
            } else if module_parts == parts.len() {
                TargetKind::Module
            } else {
                source += &format!("import {}\n{name}\n", parts[..module_parts].join("."));
                statements += 2;
                TargetKind::Symbol {
                    statement: statements - 1,
                    in_class: parts.len() > module_parts + 1,
                }
            });
        }
        std::fs::write(self.probe.as_std_path(), source)?;
        std::fs::write(self.calls.as_std_path(), calls)?;
        self.kinds = kinds;

        let probe = self.db.model(&self.probe)?;
        let module = parsed_module(&*self.db, probe.python_file()).load(&*self.db);
        for (name, statement) in bare {
            // An old project may lack a module of its own that has the name of a builtin.
            if !is_old
                && let Some(stmt) = module.syntax().body[statement].as_expr_stmt()
                && !definitions(&probe, &stmt.value).is_empty()
            {
                bail!("`{name}` needs its module. Write `builtins.{name}`.");
            }
        }

        let resolver = self.resolver()?;
        let mut hidden = Vec::new();
        let mut only_folders = Vec::new();
        let mut on_demand = Vec::new();
        for (index, (name, (kind, definitions))) in names
            .iter()
            .zip(self.kinds.iter().zip(&resolver.targets))
            .enumerate()
        {
            if matches!(kind, TargetKind::Symbol { .. }) && definitions.is_empty() {
                if self.db.hides_standard_library(&model, name) {
                    hidden.push(index);
                    continue;
                }
                if is_old || self.db.is_only_a_folder(&model, name) {
                    only_folders.push(index);
                    continue;
                }
                if self.db.may_make_on_demand(&model, name) {
                    on_demand.push(index);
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
        for index in only_folders {
            self.kinds[index] = TargetKind::ImportName;
            self.only_folders.push(names[index].to_string());
        }
        for index in on_demand {
            self.kinds[index] = TargetKind::ImportName;
            self.on_demand.push(names[index].to_string());
        }
        Ok(())
    }

    /// A handle to the same project for another thread.
    pub(crate) fn share(&self) -> Self {
        Self {
            db: self.db.clone(),
            probe: self.probe.clone(),
            calls: self.calls.clone(),
            kinds: self.kinds.clone(),
            hidden: self.hidden.clone(),
            only_folders: self.only_folders.clone(),
            on_demand: self.on_demand.clone(),
            probe_folder: self.probe_folder.clone(),
            shared_any_version: self.shared_any_version.clone(),
            any_version: OnceCell::new(),
        }
    }

    /// See [`Resolver::for_any_version`].
    fn for_any_version(&self) -> &Self {
        self.any_version.get_or_init(|| {
            let mut shared = self
                .shared_any_version
                .lock()
                .expect("no thread panics here");
            let db = shared
                .get_or_insert_with(|| ManuallyDrop::new(self.db.for_any_version(&self.probe)));
            Box::new(Self {
                db: db.clone(),
                ..self.share()
            })
        })
    }

    pub(crate) fn resolver(&self) -> Result<Resolver<'_>> {
        let model = self.db.model(&self.probe)?;
        let module = parsed_module(&*self.db, model.python_file()).load(&*self.db);
        let body = &module.syntax().body;
        let targets: Vec<Vec<ResolvedDefinition>> = self
            .kinds
            .iter()
            .map(|kind| match kind {
                TargetKind::Symbol { statement, .. } => {
                    let mut found = body[*statement]
                        .as_expr_stmt()
                        .map_or_else(Vec::new, |stmt| definitions(&model, &stmt.value));
                    self.db.add_beside_stubs(&mut found);
                    found
                }
                _ => Vec::new(),
            })
            .collect();
        let twins = self
            .kinds
            .iter()
            .zip(&targets)
            .map(|(kind, found)| match kind {
                // `typing.Mapping.get` is the same function as `collections.abc.Mapping.get`.
                TargetKind::Symbol {
                    statement,
                    in_class: false,
                } if may_have_twin(&*self.db, found) => body[*statement]
                    .as_expr_stmt()
                    .map_or_else(Vec::new, |stmt| twins_of(&model, &stmt.value)),
                _ => Vec::new(),
            })
            .collect();
        let definitions: Option<Vec<_>> = targets
            .iter()
            .flatten()
            .map(ResolvedDefinition::definition)
            .collect();
        let homes = definitions.map(|definitions| {
            let named = definitions.into_iter().filter_map(|definition| {
                let name = symbol_name(&*self.db, definition)?;
                Some((definition.program_file(&*self.db), name))
            });
            named.collect()
        });
        let mut resolver = Resolver {
            project: self,
            any_version: OnceCell::new(),
            db: &self.db,
            program: Program::from_settings(&*self.db, &self.db.settings),
            probe: model,
            calls: self.db.model(&self.calls)?,
            kinds: &self.kinds,
            targets,
            twins,
            homes,
            sources: RefCell::default(),
            imported: RefCell::default(),
            assigned: RefCell::default(),
            may_hold: RefCell::default(),
            renaming_modules: RefCell::default(),
            builtins: RefCell::default(),
            held: RefCell::default(),
            re_exported: RefCell::default(),
            passed_on: RefCell::default(),
            may_pass_on: RefCell::default(),
            starred: RefCell::default(),
            own_modules: RefCell::default(),
            lacks: RefCell::default(),
            may_give: RefCell::default(),
            ancestors: RefCell::default(),
            classes: RefCell::default(),
        };
        let probe = resolver.open(self.probe.as_std_path())?;
        for (id, kind) in self.kinds.iter().enumerate() {
            if let TargetKind::Symbol { statement, .. } = kind
                && let Some(stmt) = body[*statement].as_expr_stmt()
                && let Expr::Attribute(attribute) = &*stmt.value
            {
                let mut found = std::mem::take(&mut resolver.targets[id]);
                resolver.add_generated_target(&probe, attribute, &mut found);
                resolver.targets[id] = found;
            }
        }
        Ok(resolver)
    }
}

impl Database {
    /// The same project without anything known about its files yet. See [`PythonFiles::for_any_version`].
    fn for_any_version(&self, probe: &SystemPath) -> Self {
        let own = probe.parent().unwrap_or(probe);
        let db = Self {
            storage: salsa::Storage::new(None),
            files: Arc::default(),
            system: self.system.for_any_version(own),
            ..self.clone()
        };
        db.settings.search_paths.try_register_static_roots(&db);
        db
    }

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

    /// Whether the nearest thing to `name` is a folder without an `__init__.py`. Python can import
    /// that, so it does not show that the package is installed: other parts of it may not be.
    fn is_only_a_folder(&self, model: &SemanticModel, name: &str) -> bool {
        let ends = name.match_indices('.').map(|(end, _)| end);
        ends.rev()
            .find_map(|end| model.resolve_module(Some(&name[..end]), 0))
            .is_some_and(|module| module.file(self).is_none())
    }

    /// Adds what the module beside a stub defines under the same name. An import leads to the stub,
    /// and code in the module itself to that.
    fn add_beside_stubs<'db>(&'db self, found: &mut Vec<ResolvedDefinition<'db>>) {
        let file_of = |resolved: &ResolvedDefinition<'db>| {
            let file = resolved.definition()?.program_file(self).file(self);
            Some(file.path(self).as_system_path()?.to_path_buf())
        };
        let mut beside = Vec::new();
        for resolved in &*found {
            let Some(stub) = file_of(resolved).filter(|path| path.extension() == Some("pyi"))
            else {
                continue;
            };
            let module = stub.with_extension("py");
            let same = map_stub_definition(self, resolved, None).unwrap_or_default();
            beside.extend(
                same.into_iter()
                    .filter(|other| file_of(other).as_ref() == Some(&module)),
            );
        }
        found.extend(beside);
    }

    /// Whether the module that would hold `name` has a `__getattr__` and mentions the name. Python
    /// calls that function for a name that is not there, so a package can import it only when needed.
    fn may_make_on_demand(&self, model: &SemanticModel, name: &str) -> bool {
        let ends = name.match_indices('.').map(|(end, _)| end);
        let Some((file, rest)) = ends.rev().find_map(|end| {
            let module = model.resolve_module(Some(&name[..end]), 0)?;
            Some((module.file(self)?, &name[end + 1..]))
        }) else {
            return false;
        };
        let first = rest.split('.').next().unwrap_or(rest);
        let source = source_text(self, file);
        if !source.contains("__getattr__") || !words(&source).any(|word| word == first) {
            return false;
        }
        let file = self.program_file(file);
        let index = semantic_index(self, file);
        let table = index.place_table(FileScopeId::global());
        let is_bound = |name: &str| {
            let symbol = table.symbol_id(name);
            symbol.is_some_and(|symbol| table.symbol(symbol).is_bound())
        };
        is_bound("__getattr__") && !is_bound(first)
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
    project: &'db Project,
    any_version: OnceCell<Option<Box<Resolver<'db>>>>,
    db: &'db Database,
    /// The settings that go with every file. Making it from them for each file takes time.
    program: Program<'db>,
    probe: SemanticModel<'db>,
    calls: SemanticModel<'db>,
    kinds: &'db [TargetKind],
    targets: Vec<Vec<ResolvedDefinition<'db>>>,
    /// Which of two objects with one definition each target is. Empty when that makes no difference.
    twins: Vec<Vec<Twin>>,
    /// The file that defines each target, and its name there. `None` when one of them has no definition of
    /// its own.
    homes: Option<HashSet<(ProgramFile<'db>, Name)>>,
    /// The imports of each file that was asked about.
    sources: RefCell<HashMap<ProgramFile<'db>, Rc<Sources>>>,
    /// The words in those imports. `None` when they do not say enough.
    imported: RefCell<HashMap<ProgramFile<'db>, Option<HashSet<String>>>>,
    /// The names in those files that were assigned another name, and which ones.
    assigned: RefCell<HashMap<ProgramFile<'db>, HashMap<Name, Vec<Name>>>>,
    /// The answers of [`Self::may_hold_target`] so far.
    may_hold: RefCell<HashMap<(ProgramFile<'db>, Name), bool>>,
    /// The answers of [`Self::renaming_module`] so far, for each file that asked.
    renaming_modules: RefCell<HashMap<ProgramFile<'db>, HashMap<String, Option<ProgramFile<'db>>>>>,
    /// What each builtin is, once it was asked for.
    builtins: RefCell<HashMap<Name, Rc<[ResolvedDefinition<'db>]>>>,
    /// The answers of [`Self::held_in`] so far.
    held: RefCell<HashMap<Origin<'db>, Rc<[usize]>>>,
    /// The answers of [`Self::re_exported`] so far, by the file with the imports.
    re_exported: RefCell<KnownExports<'db>>,
    /// The same for what a module of the project passes on, whichever file asks.
    passed_on: RefCell<KnownExports<'db>>,
    /// The answers of [`Self::may_pass_on`] so far.
    may_pass_on: RefCell<KnownExports<'db>>,
    /// The answers of [`Self::starred`] so far.
    starred: RefCell<HashMap<ProgramFile<'db>, Rc<Starred<'db>>>>,
    /// Whether the modules inside a top-level one may be part of the project, for each file.
    own_modules: RefCell<HashMap<ProgramFile<'db>, HashMap<String, bool>>>,
    /// The answers of [`Self::lacks`] so far.
    lacks: RefCell<HashMap<(usize, &'static str), bool>>,
    /// The answers of [`Self::may_give`] so far.
    may_give: RefCell<HashMap<(Definition<'db>, usize), bool>>,
    /// The classes that each class looks in, once they are worked out.
    ancestors: RefCell<HashMap<Definition<'db>, Rc<[Ancestor<'db>]>>>,
    /// The answers of [`Self::classes_of`] so far.
    classes: RefCell<HashMap<usize, Rc<[Definition<'db>]>>>,
}

/// A name such as `api.get` in a module.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Export<'db> {
    module: ProgramFile<'db>,
    name: String,
    /// Whether a star import asks for it, which gets only what the module exports.
    by_star: bool,
}

impl Export<'_> {
    /// `api` and `.get` for `api.get`.
    fn split(&self) -> (Name, &str) {
        let dot = self.name.find('.').unwrap_or(self.name.len());
        let (root, rest) = self.name.split_at(dot);
        (Name::new(root), rest)
    }
}

/// What a module may import under a name.
#[derive(Default)]
struct Onward<'db> {
    /// The targets among them.
    targets: Vec<usize>,
    /// Those that are from a module of the project.
    exports: Vec<Export<'db>>,
}

/// Where the star imports of a module lead, one after the other.
#[derive(Default)]
struct Starred<'db> {
    /// The module itself, and those of the project.
    own: Vec<ProgramFile<'db>>,
    /// The full names of others, such as packages that are not installed.
    others: Vec<String>,
}

/// The targets that names lead to.
type KnownExports<'db> = HashMap<Export<'db>, Rc<[usize]>>;

/// Where a name gets its value.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Origin<'db> {
    /// A name of a module, once all of the module has run.
    Global(ProgramFile<'db>, Name),
    Definition(Definition<'db>),
    Builtin(Name),
}

/// How to find the targets that a [`Origin`] holds.
struct Step {
    /// The targets that it is itself.
    own: Vec<usize>,
    /// The numbers of the places that may give it its value.
    onward: Vec<usize>,
    /// Whether it holds only what all of those hold. Type stubs say what a name is on each system,
    /// as in `if sys.platform == "win32": TemporaryFile = NamedTemporaryFile`. It is surely that one
    /// if it is on all of them.
    needs_all: bool,
}

impl Step {
    /// For a place that is one of `targets`, and leads nowhere else.
    fn to(targets: Vec<usize>) -> Self {
        Self {
            own: targets,
            onward: Vec::new(),
            needs_all: false,
        }
    }

    /// For a place that holds what others in `file` do.
    fn through<'db>(file: ProgramFile<'db>, db: &'db dyn SemanticDb) -> Self {
        Self {
            needs_all: file.file(db).is_stub(db),
            ..Self::to(Vec::new())
        }
    }

    /// Its targets, when `held` has those of each place so far.
    fn targets(&self, held: &[BTreeSet<usize>]) -> BTreeSet<usize> {
        let mut onward = self.onward.iter().map(|&next| &held[next]);
        let mut found: BTreeSet<usize> = if self.needs_all {
            let first = onward.next().cloned().unwrap_or_default();
            onward.fold(first, |found, held| &found & held)
        } else {
            onward.flatten().copied().collect()
        };
        found.extend(&self.own);
        found
    }
}

/// A class that another one gets its attributes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ancestor<'db> {
    Known(Definition<'db>),
    /// A base class with no known type.
    Unknown,
}

/// Python makes `typing.Mapping` out of `collections.abc.Mapping`, so they are two objects, but the
/// type stubs define them once. The same goes for a few names in `re` and `contextlib`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Twin {
    InTyping,
    Original,
}

/// What an attribute turned out to be.
#[derive(Default)]
pub(crate) struct AttributeUse {
    pub targets: Vec<usize>,
    /// Nothing known defines it, but a base class with no known type may.
    pub may_be_inherited: bool,
    /// Code reads it from `self`, `cls` or `super()`, but the class doesn't have it. In a mixin, a
    /// class that inherits from it and from another one brings it.
    pub may_be_mixed_in: bool,
    /// For a value that a type variable may stand for, the targets in each of its types. Checks may have
    /// ruled out some of those.
    pub in_types: Vec<Vec<usize>>,
}

impl AttributeUse {
    /// Those of `targets` that at least one of the types has.
    pub(crate) fn in_some_types(&self, targets: &[usize]) -> Vec<usize> {
        let is_there = |id: &usize| self.in_types.iter().any(|ids| ids.contains(id));
        targets.iter().copied().filter(is_there).collect()
    }
}

/// A comparison such as `__eq__` that the objects of a class have.
#[derive(Default)]
struct Comparison<'db> {
    /// Nothing when it is that of `object`.
    found: Vec<ResolvedDefinition<'db>>,
    /// Whether `@dataclass` wrote it.
    is_generated: bool,
    /// Whether a base class with no known type comes before it.
    may_be_other: bool,
}

/// What the code in a file binds a name to.
pub(crate) enum Bindings {
    /// ty can't tell, or nothing binds it.
    Unknown,
    Known {
        /// Where the imports are that bind it.
        imports: Vec<TextRange>,
        /// Where anything else does.
        others: Vec<TextRange>,
        /// Whether a function assigns to it, with `global` or `nonlocal`.
        in_functions: bool,
        /// Whether these are at the top level of the module.
        at_top_level: bool,
        /// Whether all of them are imports of a module, as in `import plots as p`.
        only_modules: bool,
    },
}

/// One parsed file.
pub(crate) struct OpenFile<'db> {
    model: SemanticModel<'db>,
    pub module: ParsedModuleRef,
    pub source: SourceText,
    pub lines: LineIndex,
    known: Rc<KnownBindings<'db>>,
    /// See [`Resolver::for_any_version`].
    any_version: OnceCell<Option<Box<OpenFile<'db>>>>,
}

/// What was worked out about the names that a file binds more than once.
#[derive(Default)]
struct KnownBindings<'db> {
    blocks: OnceCell<Blocks>,
    /// Whether the file has the word `version_info`.
    names_version: OnceCell<bool>,
    /// See [`OpenFile::bound`].
    bound: RefCell<HashMap<(FileScopeId, ScopedSymbolId), AllBound<'db>>>,
    /// See [`OpenFile::all_named`].
    named: OnceCell<HashMap<Name, Named<'db>>>,
    /// What is in each module that [`OpenFile::standard_member`] looked at.
    members: RefCell<HashMap<Type<'db>, HashMap<Name, Type<'db>>>>,
}

/// Everything in a file that gives a name something.
#[derive(Default)]
struct Named<'db> {
    by: Vec<Definition<'db>>,
    /// The type, if all of them give it the same one. See [`OpenFile::type_by_name`].
    held: OnceCell<Option<Type<'db>>>,
}

/// What [`OpenFile::bound`] gives.
type AllBound<'db> = Option<Rc<[Bound<'db>]>>;

/// With more definitions than this, what a name holds counts as uncertain. Looking at each one for
/// each use would take long.
const MOST_DEFINITIONS: usize = 50;

/// The most types of one type variable that are looked at to tell which of them a check such as
/// `isinstance` leaves. Each is compared with all the others, which takes too long for hundreds.
const MOST_NARROWED: usize = 32;

/// One place that binds a name.
#[derive(Clone, Copy)]
struct Bound<'db> {
    definition: Definition<'db>,
    range: TextRange,
    /// The statement of the module that surely binds it, unless something further down unbinds it.
    sure: Option<TextRange>,
    /// Whether ty takes it for code that never runs, such as in `if not TYPE_CHECKING:`. It then
    /// leaves it out of what may reach a use.
    is_left_out: bool,
}

/// Places in a file where ty does not know everything that a name may hold.
#[derive(Default)]
struct Blocks {
    /// The `finally` blocks. There, ty leaves out what the code before it did if an exception ended
    /// it.
    last: Vec<TextRange>,
    /// Where the last star import is. ty leaves out one from a package that is not installed.
    star: Option<TextSize>,
}

impl Blocks {
    fn of(module: &ParsedModuleRef) -> Self {
        let mut blocks = Self::default();
        blocks.visit_body(&module.syntax().body);
        blocks
    }

    fn has_star_after(&self, at: TextSize) -> bool {
        self.star.is_some_and(|star| star > at)
    }
}

impl<'a> Visitor<'a> for Blocks {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Try(attempt) => {
                if let [first, .., last] | [first @ last] = &*attempt.finalbody {
                    self.last.push(first.range().cover(last.range()));
                }
            }
            Stmt::ImportFrom(import) if import.names.iter().any(|alias| &alias.name == "*") => {
                self.star = self.star.max(Some(stmt.start()));
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, _: &'a Expr) {}
}

impl<'db> Resolver<'db> {
    pub(crate) fn open(&self, path: &Path) -> Result<OpenFile<'db>> {
        let model = self.db.model(&utf8(path)?)?;
        let source = source_text(self.db, model.file());
        if let Some(error) = source.read_error() {
            match error {
                SourceTextError::FailedToReadFile(why) => bail!("{why}"),
                SourceTextError::FailedToReadNotebook(_) => bail!("{error}"),
            }
        }
        Ok(OpenFile {
            module: parsed_module(self.db, model.python_file()).load(self.db),
            source,
            lines: line_index(self.db, model.file()),
            known: Rc::default(),
            any_version: OnceCell::new(),
            model,
        })
    }

    /// A second look for code that never runs, which ty gives no type: this file in the project as it is
    /// when the version of Python is not known. `None` when that does not help, as after a `return`.
    ///
    /// Only for what the first look leaves in doubt. A name that is imported from one place for old versions
    /// and from another for new ones is either of them here, so this knows less about it.
    ///
    /// Not for the code inside a string.
    pub(crate) fn for_any_version<'a>(
        &'a self,
        file: &'a OpenFile<'db>,
        object: &Expr,
        targets: &[usize],
    ) -> Option<(&'a Self, &'a OpenFile<'db>)> {
        if !file.may_be_for_another_version(object) {
            return None;
        }
        let resolver = self
            .any_version
            .get_or_init(|| Some(Box::new(self.project.for_any_version().resolver().ok()?)))
            .as_deref()?;
        let open = file
            .any_version
            .get_or_init(|| {
                let path = file.model.file().path(self.db).as_system_path()?;
                let open = resolver.open(path.as_std_path()).ok()?;
                // Someone may have changed the file since. Then its nodes are not the same.
                let is_same = *open.source == *PythonFiles::hide_version(&file.source);
                is_same.then(|| Box::new(open))
            })
            .as_deref()?;
        // A target that is itself called `version_info` can't be found there.
        let has_all = targets
            .iter()
            .all(|&id| resolver.targets[id].is_empty() == self.targets[id].is_empty());
        // Something else than the version may hide it too, such as `if not TYPE_CHECKING:`. Then it is code
        // that runs here, or never does, and what holds for other versions says nothing about it.
        let is_hidden = open.is_unreachable(object) || open.never_runs(object).is_some();
        (has_all && !is_hidden).then_some((resolver, open))
    }

    /// Whether ty may know only a part of what `object` is, although it has a type for it: a class with a base
    /// of no known type, or `type[Color]` when nothing is known of `Color`.
    pub(crate) fn is_partly_unknown(&self, file: &OpenFile<'db>, object: &Expr) -> bool {
        let Some(held) = object.inferred_type(&file.model) else {
            return true;
        };
        let has_unknown_base = |class| self.ancestors(class).contains(&Ancestor::Unknown);
        if let Type::BoundSuper(bound) = held {
            let pivot = || class_of(&file.model, Type::from(bound.pivot_class(self.db)));
            return file
                .class_around(object)
                .or_else(pivot)
                .is_some_and(has_unknown_base);
        }
        let elements = file.elements_of(held);
        let mut parts = elements.iter().flat_map(|element| {
            let others = element.others.iter().copied();
            element.parts.iter().map(|part| part.held).chain(others)
        });
        parts.any(|part| {
            let own = || file.class_of_any_self(object, part);
            match class_definition(&file.model, part).or_else(own) {
                Some(class) => has_unknown_base(class),
                None => matches!(part, Type::SubclassOf(_)),
            }
        })
    }

    /// Whether what a call to a target gives is known, and does not have `method`, which is one of
    /// [`WAITED_FOR`].
    pub(crate) fn lacks(&self, target: usize, method: &'static str) -> bool {
        let find = || {
            let module = parsed_module(self.db, self.calls.python_file()).load(self.db);
            let function = module.syntax().body[target].as_function_def_stmt()?;
            let asked = function.body.iter().find_map(|stmt| {
                let attribute = stmt.as_expr_stmt()?.value.as_attribute_expr()?;
                (attribute.attr.as_str() == method).then_some(attribute)
            })?;
            let given = asked.value.inferred_type(&self.calls)?;
            let is_known = given != Type::Never && !may_be_dynamic(self.db, given);
            // A base class that is not known may have it, and so may whatever an `object` is.
            let is_missing = static_member_type_for_attribute(&self.calls, asked).is_none();
            Some(is_known && is_missing && !is_object(&self.calls, given))
        };
        *self
            .lacks
            .borrow_mut()
            .entry((target, method))
            .or_insert_with(|| find().unwrap_or(false))
    }

    pub(crate) fn name_is(
        &self,
        file: &OpenFile<'db>,
        name: &ExprName,
        targets: &[usize],
        read: Read,
        is_bound: impl FnOnce() -> bool,
    ) -> Vec<usize> {
        // Working out the scopes of a file is slow. A name that nothing in it binds needs none:
        // it is the builtin everywhere.
        if !is_bound() {
            let matched = self.matching(&self.builtin(&name.id), targets);
            if matched.len() == targets.len() {
                return matched;
            }
        }
        let mut found = definitions_of_name(&file.model, name);
        let mut matched = self.matching_or_held(file, &found, targets);
        // Once a file assigns to `print`, that lookup gives only the assignment. The type still
        // tells what the name holds here, such as the builtin in `print = partial(print)`. Working
        // it out is slow, and has nothing to add when every target matched already.
        if matched.len() == targets.len() {
            return self.without_replaced(file, name, matched, read);
        }
        if let Some(held) = name.inferred_type(&file.model) {
            let known = found.len();
            if held == Type::Never {
                self.add_assigned(file, &mut found);
            }
            add_definitions_of_value(&file.model, held, &mut found);
            if found.len() > known {
                matched = self.matching_or_held(file, &found, targets);
            }
        }
        self.without_replaced(file, name, matched, read)
    }

    /// Leaves out the targets that a name had before something else surely took it.
    fn without_replaced(
        &self,
        file: &OpenFile<'db>,
        name: &ExprName,
        mut matched: Vec<usize>,
        read: Read,
    ) -> Vec<usize> {
        if matched.is_empty() {
            return matched;
        }
        let reaching = file.reaching(name, read);
        if let Some(reaching) = &reaching {
            matched.retain(|&target| {
                let mut reaching = reaching.iter();
                reaching.any(|&definition| {
                    let known = self.may_give.borrow().get(&(definition, target)).copied();
                    known.unwrap_or_else(|| {
                        let may_give = self.may_give(definition, target);
                        let mut known = self.may_give.borrow_mut();
                        known.insert((definition, target), may_give);
                        may_give
                    })
                })
            });
        }
        self.without_twins(matched, || {
            reaching
                .and_then(|reaching| self.twins_of_imports(file, name, &reaching))
                .unwrap_or_else(|| twins_of_name(&file.model, name, name.into()))
        })
    }

    /// Which [`Twin`] each of these definitions of `name` gives. `None` unless each one is an import
    /// that tells.
    fn twins_of_imports(
        &self,
        file: &OpenFile<'db>,
        name: &ExprName,
        reaching: &[Definition<'db>],
    ) -> Option<Vec<Twin>> {
        let mut found = Vec::new();
        for &definition in reaching {
            let mut search = TwinSearch::new(self.db);
            search.add_definitions(file.model.program_file(), &name.id, [definition]);
            let is_import = matches!(definition.kind(self.db), DefinitionKind::ImportFrom(_));
            if !is_import || search.found.is_empty() {
                return None;
            }
            found.extend(search.found);
        }
        Some(found)
    }

    /// Whether a name may be `target` after `definition`. Also true when that is not certain.
    fn may_give(&self, definition: Definition<'db>, target: usize) -> bool {
        let is_target =
            |definition| self.targets[target].contains(&ResolvedDefinition::Definition(definition));
        !gives_new_object(self.db, definition, &is_target, &mut HashSet::new())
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
        self.without_twins(self.matching_or_held(file, &found, targets), || {
            twins_of_name(&file.model, name, string.into())
        })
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
                        more.extend(self.builtin(&name.id).iter().cloned());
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
    fn builtin(&self, name: &Name) -> Rc<[ResolvedDefinition<'db>]> {
        if let Some(known) = self.builtins.borrow().get(name) {
            return known.clone();
        }
        let module = parsed_module(self.db, self.probe.python_file()).load(self.db);
        let found: Rc<[ResolvedDefinition]> = definitions_for_name(
            &self.probe,
            name.as_str(),
            AnyNodeRef::from(module.syntax()),
            ImportAliasResolution::ResolveAliases,
        )
        .into();
        self.builtins
            .borrow_mut()
            .insert(name.clone(), found.clone());
        found
    }

    /// Whether `name` in a module can lead to a target, going by the imports of each file on the
    /// way, and by the names that it assigns. ty would work out the scopes of all those files to tell,
    /// which is slow.
    fn may_hold_target(&self, file: ProgramFile<'db>, name: &Name) -> bool {
        let Some(homes) = &self.homes else {
            return true;
        };
        let first = (file, name.clone());
        if let Some(&known) = self.may_hold.borrow().get(&first) {
            return known;
        }
        let mut seen = HashSet::from([first.clone()]);
        let mut waiting = vec![first.clone()];
        let mut found = false;
        while let Some(place) = waiting.pop() {
            if homes.contains(&place) {
                found = true;
                break;
            }
            let onward = self.may_come_from(place.0, &place.1);
            waiting.extend(onward.into_iter().filter(|next| seen.insert(next.clone())));
        }
        let mut known = self.may_hold.borrow_mut();
        if found {
            known.insert(first, true);
        } else {
            known.extend(seen.into_iter().map(|place| (place, false)));
        }
        found
    }

    /// The names in modules that `name` in this file may come from: those that it assigns or imports.
    fn may_come_from(&self, file: ProgramFile<'db>, name: &Name) -> Vec<(ProgramFile<'db>, Name)> {
        let model = SemanticModel::new(self.db, file);
        let file_of = |module: Option<&str>, level: u32| {
            // Without a file, the name can only be a module, and no target is one.
            let module = model.resolve_module(module, level)?;
            Some(self.program_file(module.file(self.db)?))
        };
        let mut found = Vec::new();
        for value in self.values_of(file, name) {
            let Some((module, name)) = value.rsplit_once('.') else {
                let builtins = self.file_of_module("builtins");
                found.extend(builtins.map(|file| (self.program_file(file), value.clone())));
                found.push((file, value));
                continue;
            };
            let (root, rest) = module.split_at(module.find('.').unwrap_or(module.len()));
            let root = Name::new(root);
            // Without an import, it is an attribute of something else than a module.
            if !self.may_import(file, &root) {
                continue;
            }
            let sources = self.sources(file);
            let modules = sources.modules_of(&root).iter().map(ToString::to_string);
            let named = sources.named_of(&root).iter().filter_map(|(source, name)| {
                let module = absolute_module(&model, source.module.as_deref(), source.level)?;
                Some(format!("{module}.{name}"))
            });
            // Many functions can import the same module.
            let modules: BTreeSet<String> = modules.chain(named).collect();
            let files = modules
                .into_iter()
                .filter_map(|module| file_of(Some(&(module + rest)), 0));
            found.extend(files.map(|file| (file, Name::new(name))));
        }
        if self.may_import(file, name) {
            let sources = self.sources(file).of_name(name);
            found.extend(sources.into_iter().filter_map(|(source, name)| {
                Some((file_of(source.module.as_deref(), source.level)?, name))
            }));
        }
        found
    }

    /// Whether an import in the file may bind `name`. This only reads the text, since most files
    /// are not worth parsing.
    fn may_import(&self, file: ProgramFile<'db>, name: &Name) -> bool {
        let mut known = self.imported.borrow_mut();
        let words = known.entry(file).or_insert_with(|| {
            let source = source_text(self.db, file.file(self.db));
            let words = words_in_imports(source.as_str())?;
            Some(words.into_iter().map(str::to_string).collect())
        });
        words
            .as_ref()
            .is_none_or(|words| !name.is_ascii() || words.contains(name.as_str()))
    }

    /// The names that lines in the file may assign to `name`, as in `open = builtins.open`. This only
    /// reads the text, like [`Self::may_import`].
    fn values_of(&self, file: ProgramFile<'db>, name: &Name) -> Vec<Name> {
        let mut known = self.assigned.borrow_mut();
        let values = known.entry(file).or_insert_with(|| {
            let source = source_text(self.db, file.file(self.db));
            let mut values: HashMap<Name, Vec<Name>> = HashMap::new();
            for (name, value) in names_assigned_names(source.as_str()) {
                values
                    .entry(Name::new(name))
                    .or_default()
                    .push(Name::new(value));
            }
            values
        });
        values.get(name).cloned().unwrap_or_default()
    }

    fn sources(&self, file: ProgramFile<'db>) -> Rc<Sources> {
        let mut known = self.sources.borrow_mut();
        let read = || {
            let module = parsed_module(self.db, file.python_file(self.db)).load(self.db);
            Rc::new(Sources::of(module.syntax()))
        };
        known.entry(file).or_insert_with(read).clone()
    }

    /// The targets in packages that are not installed that `name` leads to through modules of the
    /// project, such as `requests.get` for `compat.get`. `name` is the full name that the imports in
    /// `file` give, and `by_star` tells whether that was a star import. `target` finds a target by
    /// its name.
    ///
    /// ty can't follow these, because there is no definition at the end.
    pub(crate) fn re_exported(
        &self,
        file: &OpenFile<'db>,
        name: String,
        by_star: bool,
        target: &dyn Fn(&str) -> Option<usize>,
    ) -> Rc<[usize]> {
        if !self.may_be_own(&file.model, &name) {
            return Rc::default();
        }
        let asked = Export {
            module: file.model.program_file(),
            name,
            by_star,
        };
        if let Some(known) = self.re_exported.borrow().get(&asked) {
            return known.clone();
        }
        let export = self.export(&file.model, &asked.name, by_star);
        let found = export.map_or_else(Rc::default, |export| self.passed_on(export, target));
        self.re_exported.borrow_mut().insert(asked, found.clone());
        found
    }

    /// Whether `module` is a file of the project.
    pub(crate) fn reads_project(&self, file: &OpenFile<'db>, module: &str) -> bool {
        // What the name is does not matter here.
        self.may_be_own(&file.model, module)
            && self
                .export(&file.model, &format!("{module}.*"), true)
                .is_some_and(|export| export.name == "*")
    }

    /// Whether `full_name` may be from a module of the project. Most names stop here.
    fn may_be_own(&self, model: &SemanticModel<'db>, full_name: &str) -> bool {
        let first = full_name.split('.').next().unwrap_or(full_name);
        let mut known = self.own_modules.borrow_mut();
        let known = known.entry(model.program_file()).or_default();
        if let Some(&is_own) = known.get(first) {
            return is_own;
        }
        let module = model.resolve_module(Some(first), 0);
        let is_own = module.is_some_and(|module| {
            // A folder without an `__init__.py` has no search path. Several can share a name.
            let path = module.search_path(self.db);
            path.is_none_or(SearchPath::is_first_party)
        });
        known.insert(first.to_string(), is_own);
        is_own
    }

    /// The module of the project that has what `full_name` stands for, and what it is called there.
    fn export(
        &self,
        model: &SemanticModel<'db>,
        full_name: &str,
        by_star: bool,
    ) -> Option<Export<'db>> {
        let (module, name) = full_name
            .rmatch_indices('.')
            .map(|(dot, _)| (&full_name[..dot], &full_name[dot + 1..]))
            .find_map(|(module, name)| Some((model.resolve_module(Some(module), 0)?, name)))?;
        // Reading installed packages takes time, and they seldom need one that is not installed.
        if !module.search_path(self.db)?.is_first_party() {
            return None;
        }
        Some(Export {
            module: self.program_file(module.file(self.db)?),
            name: name.to_string(),
            by_star,
        })
    }

    /// The targets that a name in a module leads to.
    fn passed_on(&self, first: Export<'db>, target: &dyn Fn(&str) -> Option<usize>) -> Rc<[usize]> {
        follow(&self.passed_on, first, |export| {
            let mut found = Onward::default();
            // Working out the scopes of a file is slow, so go by the text of all the imports first.
            if self.may_pass_on(export.clone(), target).is_empty() {
                return found;
            }
            let model = SemanticModel::new(self.db, export.module);
            for (full_name, by_star) in self.imported_as(&model, export) {
                if let Some(id) = target(&full_name) {
                    found.targets.push(id);
                } else {
                    let next = self.export(&model, &full_name, by_star);
                    found.exports.extend(next);
                }
            }
            found
        })
    }

    /// The same, going by the text of the imports alone. It may find too many, but never too few.
    fn may_pass_on(
        &self,
        first: Export<'db>,
        target: &dyn Fn(&str) -> Option<usize>,
    ) -> Rc<[usize]> {
        follow(&self.may_pass_on, first, |export| {
            let (root, rest) = export.split();
            let starred = self.starred(export.module);
            let full_names = starred.others.iter();
            let full_names = full_names.map(|module| format!("{module}.{root}{rest}"));
            let mut found = Onward {
                targets: full_names.filter_map(|name| target(&name)).collect(),
                exports: Vec::new(),
            };
            for &file in &starred.own {
                if !self.may_import(file, &root) {
                    continue;
                }
                let model = SemanticModel::new(self.db, file);
                let sources = self.sources(file);
                let modules = sources.modules_of(&root).iter().map(ToString::to_string);
                let named = sources.named_of(&root).iter().filter_map(|(source, name)| {
                    let module = absolute_module(&model, source.module.as_deref(), source.level)?;
                    Some(format!("{module}.{name}"))
                });
                for full_name in modules.chain(named) {
                    let full_name = full_name + rest;
                    found.targets.extend(target(&full_name));
                    // The star imports are all in `starred`, so what else asks makes no difference.
                    found.exports.extend(self.export(&model, &full_name, false));
                }
            }
            found
        })
    }

    /// Where the star imports of a module lead, going by the text.
    fn starred(&self, first: ProgramFile<'db>) -> Rc<Starred<'db>> {
        if let Some(known) = self.starred.borrow().get(&first) {
            return known.clone();
        }
        let mut found = Starred::default();
        let mut seen = HashSet::from([first]);
        let mut waiting = vec![first];
        while let Some(file) = waiting.pop() {
            found.own.push(file);
            // Without a star in the text, there is no need to parse the file.
            if self.may_import(file, &Name::new_static("*")) {
                let model = SemanticModel::new(self.db, file);
                for (star, _) in &self.sources(file).stars {
                    let module = absolute_module(&model, star.module.as_deref(), star.level);
                    let Some(module) = module else { continue };
                    // What the name is does not matter here.
                    match self.export(&model, &format!("{module}.*"), true) {
                        Some(export) if seen.insert(export.module) => waiting.push(export.module),
                        Some(_) => {}
                        None => found.others.push(module),
                    }
                }
            }
        }
        let found = Rc::new(found);
        self.starred.borrow_mut().insert(first, found.clone());
        found
    }

    /// The full names of what a module imports under a name that it passes on, and whether that was a
    /// star import.
    fn imported_as(&self, model: &SemanticModel<'db>, export: &Export<'db>) -> Vec<(String, bool)> {
        let db = self.db;
        let file = export.module;
        let (root, rest) = export.split();
        if export.by_star {
            let is_exported = static_dunder_all(db, file)
                .map_or_else(|| !root.starts_with('_'), |names| names.contains(&root));
            if !is_exported {
                return Vec::new();
            }
        }
        let from = |module: Option<&str>, level: u32, name: &str| {
            let module = absolute_module(model, module, level)?;
            Some(format!("{module}.{name}{rest}"))
        };
        let parsed = parsed_module(db, file.python_file(db)).load(db);
        let index = semantic_index(db, file);
        let global = FileScopeId::global();
        let uses = index.use_def_map(db, global);
        let at_the_end: Vec<_> = index
            .place_table(global)
            .symbol_id(root.as_str())
            .into_iter()
            .flat_map(|symbol| uses.end_of_scope_symbol_bindings(symbol))
            .map(|binding| binding.binding)
            .collect();
        let definitions = at_the_end.iter().filter_map(|state| state.definition());
        let mut found: Vec<(String, bool)> = definitions
            .filter_map(|definition| match definition.kind(db) {
                DefinitionKind::Import(import) => {
                    let (_, stands_for) = binding(import.alias(&parsed));
                    Some(format!("{stands_for}{rest}"))
                }
                DefinitionKind::ImportFrom(import) => {
                    let name = &import.alias(&parsed).name;
                    let import = import.import(&parsed);
                    from(import.module.as_deref(), import.level, name)
                }
                _ => None,
            })
            .map(|full_name| (full_name, false))
            .collect();
        // ty does not know what a star import brings from a package that is not installed.
        for (star, range) in &self.sources(file).stars {
            let may_last = at_the_end.is_empty()
                || at_the_end.iter().any(|state| {
                    state.is_undefined_or(|definition| {
                        definition.kind(db).target_range(&parsed).start() < range.end()
                    })
                });
            if may_last && let Some(full_name) = from(star.module.as_deref(), star.level, &root) {
                found.push((full_name, true));
            }
        }
        found
    }

    pub(crate) fn attribute_is(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        targets: &[usize],
        by_operator: bool,
    ) -> AttributeUse {
        let model = &file.model;
        let receiver = attribute.value.inferred_type(model);
        if let Some(Type::BoundSuper(bound)) = receiver {
            let pivot = Type::from(bound.pivot_class(self.db));
            return self.super_attribute_is(file, attribute, pivot, targets);
        }
        let mut found = definitions_for_attribute(model, attribute);
        let mut may_be_other = false;
        if let Some(receiver) = receiver {
            self.add_overlooked(file, attribute, receiver, &mut found);
            may_be_other = self.add_generated(file, attribute, receiver, &mut found)
                && targets.iter().any(|&target| self.is_generated(target))
                && self.matching(&found, targets).is_empty();
        }
        if let Some(receiver) = receiver {
            let elements = file.elements_of(receiver);
            // ty finds what a variable has that stands for a single class of objects.
            let is_overlooked =
                |it: &Element| found.is_empty() || !it.is_sure || !it.others.is_empty();
            let has_variable = elements.iter().any(|it| it.has_variable);
            // ty finds the methods of a class also for an operator on it.
            let is_of_class = |it: &Element| {
                let mut kinds = it.parts.iter().map(|part| part.kind(self.db));
                by_operator && kinds.any(|kind| kind != Kind::Object)
            };
            if has_variable && elements.iter().any(is_overlooked)
                || elements.iter().any(is_of_class)
            {
                return self.used_in_elements(
                    file,
                    attribute,
                    &elements,
                    by_operator,
                    &found,
                    targets,
                );
            }
        }
        let mut used = self.found_is(file, attribute, receiver, &found, targets);
        used.may_be_inherited |= may_be_other;
        used
    }

    /// The targets that an attribute may be besides those that surely are what it is, going by what was
    /// `found` there, and why nothing is sure.
    pub(crate) fn may_also_be(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        found: &AttributeUse,
        targets: &[usize],
    ) -> (Vec<usize>, Resolution) {
        let object = &attribute.value;
        if found.may_be_mixed_in && !found.may_be_inherited {
            return (targets.to_vec(), Resolution::MixedIn);
        }
        if found.may_be_inherited
            || file.is_unreachable(object)
            || file.is_unknown(object)
            || file.is_known_by_hasattr(object)
        {
            return (targets.to_vec(), Resolution::Unknown);
        }
        let in_types = found.in_some_types(targets);
        let behind_protocol = self.through_protocol(file, attribute, targets);
        let doubt = if in_types.is_empty() {
            Resolution::Protocol
        } else {
            Resolution::SomeTypes
        };
        let either = |id: &usize| in_types.contains(id) || behind_protocol.contains(id);
        (targets.iter().copied().filter(either).collect(), doubt)
    }

    /// Which targets are among what defines an attribute.
    fn found_is(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        receiver: Option<Type<'db>>,
        found: &[ResolvedDefinition<'db>],
        targets: &[usize],
    ) -> AttributeUse {
        let model = &file.model;
        let class = receiver.and_then(|receiver| file.class_of_object(attribute, receiver));
        if found.is_empty() {
            let may_be_inherited = !matches!(receiver, Some(Type::ModuleLiteral(_)))
                && static_member_type_for_attribute(model, attribute)
                    .is_some_and(|held| may_be_unknown(self.db, held));
            return match class {
                // This knows more than ty about a class in code that never runs here.
                Some(class) if may_be_inherited => {
                    self.search(&self.ancestors(class), attribute, targets, true)
                }
                _ => AttributeUse {
                    may_be_inherited,
                    may_be_mixed_in: receiver
                        .is_some_and(|held| file.may_be_mixed_in(attribute, held)),
                    ..AttributeUse::default()
                },
            };
        }
        self.defined_is(file, attribute, class, found, targets)
    }

    /// Which targets an object of `class` uses, if `found` is what defines the attribute there.
    fn defined_is(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        class: Option<Definition<'db>>,
        found: &[ResolvedDefinition<'db>],
        targets: &[usize],
    ) -> AttributeUse {
        let targets_here = if attribute.ctx.is_load() {
            self.matching_or_held(file, found, targets)
        } else {
            self.matching(found, targets)
        };
        if targets_here.is_empty() {
            return self.assigned_over(file, attribute, class, found, targets);
        }
        // The assignment that creates the attribute is what the target's name refers to.
        if attribute.ctx.is_store() && file.creates(found, attribute) {
            return AttributeUse::default();
        }
        AttributeUse {
            targets: self
                .without_twins(targets_here, || twins_of_attribute(&file.model, attribute)),
            ..AttributeUse::default()
        }
    }

    /// The targets that an attribute may be because the object is typed as a Protocol that their class
    /// fits, as in `db.commit()` with `db: Store`.
    fn through_protocol(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        targets: &[usize],
    ) -> Vec<usize> {
        let mut protocols = Vec::new();
        if let Some(held) = attribute.value.inferred_type(&file.model) {
            file.add_protocols(held, &mut protocols);
        }
        if protocols.is_empty() {
            return Vec::new();
        }
        let environment = file.model.program_environment();
        let is_one = |&target: &usize| {
            self.object_with(target).is_some_and(|object| {
                let class = class_definition(&self.calls, object);
                let classes = class.map(|class| self.ancestors(class));
                protocols.iter().any(|held| {
                    let mut fits = held.fits.iter();
                    fits.all(|&part| object.is_assignable_to(self.db, &environment, part))
                        && !classes.iter().flat_map(|classes| classes.iter()).any(|class| {
                            matches!(class, Ancestor::Known(class) if held.is_not.contains(class))
                        })
                })
            })
        };
        targets.iter().copied().filter(is_one).collect()
    }

    /// The type of an object of the class that has the target, such as `sqlite3.Connection`.
    fn object_with(&self, target: usize) -> Option<Type<'db>> {
        let module = parsed_module(self.db, self.calls.python_file()).load(self.db);
        let function = module.syntax().body[target].as_function_def_stmt()?;
        let holder = function.body.last()?.as_function_def_stmt()?;
        let object = holder.body.first()?.as_expr_stmt()?;
        let held = match object.value.inferred_type(&self.calls)? {
            // The hint `float` also takes an `int`, and `complex` both. The class itself comes last.
            Type::Union(union) => *union.elements(self.db).last()?,
            held => held,
        };
        matches!(held, Type::NominalInstance(_)).then_some(held)
    }

    /// Adds the definitions in the classes that ty's own lookup passes over.
    fn add_overlooked(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        receiver: Type<'db>,
        found: &mut Vec<ResolvedDefinition<'db>>,
    ) {
        let mut classes = Vec::new();
        file.add_overlooked_classes(&attribute.value, receiver, false, &mut classes);
        for (class, on_instance) in classes {
            let place = self.defined_in(class, attribute.attr.as_str(), on_instance);
            found.extend(place.definitions);
        }
    }

    /// Where an attribute is defined in the first class that has it, of a class and those it inherits
    /// from.
    fn defined_in(&self, class: Definition<'db>, name: &str, on_instance: bool) -> Place<'db> {
        let mut place = Place {
            class,
            first: class,
            definitions: Vec::new(),
            may_be_inherited: false,
        };
        for ancestor in self.ancestors(class).iter() {
            let Ancestor::Known(first) = *ancestor else {
                place.may_be_inherited = true;
                continue;
            };
            (place.definitions, _) = self.defined_by(first, name, on_instance);
            if !place.definitions.is_empty() {
                place.first = first;
                break;
            }
        }
        place
    }

    /// Decides which targets an attribute is by looking it up in each type that the value may have.
    /// ty's own answer in `found` doesn't say which of them has it, and leaves out a type variable
    /// that stands for several. A check on a tag may leave fewer types than ty can tell, so a use on
    /// such a variable is only certain if it is one in each type.
    fn used_in_elements(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        elements: &[Element<'db>],
        by_operator: bool,
        found: &[ResolvedDefinition<'db>],
        targets: &[usize],
    ) -> AttributeUse {
        let name = attribute.attr.as_str();
        // Every class inherits from `object`, and none has to say so.
        let object = self.builtin(&Name::new_static("object"));
        let object = object.iter().find_map(ResolvedDefinition::definition);
        let in_object = object.map_or_default(|it| own_definitions(self.db, it, name, true));
        let mut looked_up = Vec::new();
        for element in elements {
            for part in &element.parts {
                looked_up.push((element, self.look_in_part(file, attribute, element, part)));
            }
        }
        // What is left comes from a metaclass, or from a type that has no class here.
        let mut left = found.to_vec();
        left.retain(|it| {
            // What `@dataclass` writes belongs to one class, which may be ruled out here.
            if COMPARISONS.contains(&name) && matches!(it, ResolvedDefinition::FileWithRange(_)) {
                return false;
            }
            let mut places = looked_up.iter().flat_map(|(_, part)| &part.places);
            in_object.contains(it) || !places.any(|place| place.definitions.contains(it))
        });

        let has_variable = elements.iter().any(|it| it.has_variable);
        let mut used = AttributeUse::default();
        if has_variable && found.is_empty() {
            used = self.found_is(file, attribute, None, found, targets);
        }
        // An operator on `cls` needs a method of its metaclass, which no subclass brings.
        let may_have_it = |it: &Element| {
            !by_operator
                || it
                    .parts
                    .iter()
                    .any(|part| part.kind(self.db) == Kind::Object)
        };
        used.may_be_mixed_in = found.is_empty()
            && elements
                .iter()
                .any(|it| may_have_it(it) && file.may_be_mixed_in(attribute, it.held));
        for (element, mut part) in looked_up {
            // An operator uses the method of an object's class, so none of a class itself.
            let asks_its_class =
                part.kind == Kind::ClassOfClass || by_operator && part.kind == Kind::Class;
            let mut is_unknown = part.is_unknown;
            let mut here = Vec::new();
            if !asks_its_class {
                self.leave_out_replaced(&mut part.places);
                for place in &part.places {
                    is_unknown |= place.may_be_inherited;
                    if place.definitions.is_empty() {
                        continue;
                    }
                    let class = Some(place.class);
                    let own = self.defined_is(file, attribute, class, &place.definitions, targets);
                    is_unknown |= own.may_be_inherited;
                    here.extend(own.targets);
                }
            }
            if asks_its_class || part.places.iter().all(|it| it.definitions.is_empty()) {
                let may_be_left =
                    element.is_sure || part.kind != Kind::Object || part.places.is_empty();
                let in_metaclass: Vec<_> = part
                    .places
                    .iter()
                    .filter(|_| asks_its_class && part.kind == Kind::Class)
                    .filter_map(|place| self.metaclass(place.class))
                    .flat_map(|made_by| self.defined_in(made_by, name, true).definitions)
                    .collect();
                let rest = if !in_metaclass.is_empty() {
                    &in_metaclass
                } else if may_be_left && (asks_its_class || !left.is_empty()) {
                    &left
                } else if part.is_dynamic {
                    &Vec::new()
                } else {
                    &in_object
                };
                here = self
                    .defined_is(file, attribute, None, rest, targets)
                    .targets;
            }
            here.sort_unstable();
            here.dedup();
            if element.is_sure {
                // What ty finds in a single class counts, also when that class has an unknown base.
                is_unknown &= here.is_empty();
                used.targets.extend(&here);
            }
            if is_unknown && has_variable {
                used.may_be_inherited = true;
                used.in_types.push(Vec::new());
            }
            used.in_types.push(here);
        }
        used.targets.sort_unstable();
        used.targets.dedup();
        if elements.iter().all(|it| it.is_sure) {
            used.in_types.clear();
        }
        used
    }

    /// Looks up an attribute in the classes of one type that a value may have.
    fn look_in_part(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        element: &Element<'db>,
        part: &Part<'db>,
    ) -> InPart<'db> {
        let kind = part.kind(self.db);
        let mut classes = Vec::new();
        file.add_overlooked_classes(&attribute.value, part.held, true, &mut classes);
        if classes.is_empty() && kind == Kind::Class {
            let class = file.class_of_any_self(&attribute.value, part.held);
            classes.extend(class.map(|class| (class, false)));
        }
        // `type[Any]` is a class, but nothing tells which.
        let is_dynamic = may_be_dynamic(self.db, part.held);
        let is_unknown = is_dynamic || classes.is_empty() && kind != Kind::Object;
        // After `isinstance(thing, Child)` it is a `Child` too.
        for &other in &element.others {
            let is_class = holds_class(self.db, other);
            if kind != Kind::ClassOfClass && is_class == (kind == Kind::Class) {
                file.add_overlooked_classes(&attribute.value, other, true, &mut classes);
            }
        }
        let name = attribute.attr.as_str();
        let on_instance = kind == Kind::Object;
        let mut places: Vec<Place> = classes
            .into_iter()
            .map(|(class, _)| self.defined_in(class, name, on_instance))
            .collect();
        if kind != Kind::Object {
            // An operator on a class may use the methods of its metaclass.
            let any_class = self.builtin(&Name::new_static("type"));
            let any_class = any_class.iter().find_map(ResolvedDefinition::definition);
            places.retain(|place| {
                let ancestors = self.ancestors(place.class);
                !any_class.is_some_and(|it| ancestors.contains(&Ancestor::Known(it)))
            });
        }
        InPart {
            kind,
            places,
            is_dynamic,
            is_unknown,
        }
    }

    /// Of several classes that one object has, leaves out what a class replaces that inherits from it.
    fn leave_out_replaced(&self, places: &mut Vec<Place<'db>>) {
        let defining: Vec<_> = places
            .iter()
            .filter(|place| !place.definitions.is_empty())
            .map(|place| place.first)
            .collect();
        places.retain(|place| {
            !defining.iter().any(|&other| {
                other != place.first
                    && self
                        .ancestors(other)
                        .contains(&Ancestor::Known(place.first))
            })
        });
    }

    /// Adds the comparisons that `@dataclass` writes. ty finds that of a parent instead, such as `object.__eq__`.
    /// Gives whether a base class with no known type may have another one.
    fn add_generated(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        receiver: Type<'db>,
        found: &mut Vec<ResolvedDefinition<'db>>,
    ) -> bool {
        let name = attribute.attr.as_str();
        if !COMPARISONS.contains(&name) {
            return false;
        }
        let mut classes = Vec::new();
        let knows_all = if let Some(class) = class_of(&file.model, receiver) {
            classes.push(class);
            true
        } else {
            let seen = &mut HashSet::new();
            file.add_all_classes(&attribute.value, receiver, seen, &mut classes)
        };
        self.add_comparisons(&classes, name, knows_all, found)
    }

    /// The same for a banned name. It may stand for several classes, as after an import in `try` and another
    /// in `except`.
    fn add_generated_target(
        &self,
        probe: &OpenFile<'db>,
        attribute: &ExprAttribute,
        found: &mut Vec<ResolvedDefinition<'db>>,
    ) {
        let name = attribute.attr.as_str();
        if !COMPARISONS.contains(&name) {
            return;
        }
        let Some(held) = attribute.value.inferred_type(&probe.model) else {
            return;
        };
        let parts = match held {
            Type::Union(union) => union.elements(self.db).to_vec(),
            held => vec![held],
        };
        let mut classes = Vec::new();
        let mut knows_all = true;
        for part in parts {
            if let Some(class) = class_of(&probe.model, part) {
                classes.push(class);
            // What is not installed has no method that the name could mean.
            } else if !may_be_unknown(self.db, part) {
                let seen = &mut HashSet::new();
                knows_all &= probe.add_all_classes(&attribute.value, part, seen, &mut classes);
            }
        }
        let mut places = classes
            .into_iter()
            .map(ResolvedDefinition::Definition)
            .collect();
        self.db.add_beside_stubs(&mut places);
        let classes: Vec<_> = places
            .iter()
            .filter_map(ResolvedDefinition::definition)
            .collect();
        self.add_comparisons(&classes, name, knows_all, found);
    }

    /// Adds the comparisons of these classes to those that ty found, if `@dataclass` wrote one of them. They
    /// replace what ty found when it is clear what each class has. Gives the same as [`Self::add_generated`].
    fn add_comparisons(
        &self,
        classes: &[Definition<'db>],
        name: &str,
        knows_all: bool,
        found: &mut Vec<ResolvedDefinition<'db>>,
    ) -> bool {
        let all: Vec<_> = classes
            .iter()
            .map(|&class| self.comparison(&self.ancestors(class), name))
            .collect();
        if all.iter().any(|one| one.is_generated) {
            if knows_all && all.iter().all(|one| !one.found.is_empty()) {
                found.clear();
            }
            found.extend(all.iter().flat_map(|one| one.found.iter().cloned()));
        }
        all.iter().any(|one| one.may_be_other)
    }

    /// The first comparison `name` in `classes`, also when `@dataclass` wrote it.
    fn comparison(&self, classes: &[Ancestor<'db>], name: &str) -> Comparison<'db> {
        let mut comparison = Comparison::default();
        if !COMPARISONS.contains(&name) {
            return comparison;
        }
        for ancestor in classes {
            let Ancestor::Known(class) = *ancestor else {
                comparison.may_be_other = true;
                continue;
            };
            (comparison.found, comparison.is_generated) = self.defined_by(class, name, true);
            if !comparison.found.is_empty() {
                break;
            }
        }
        comparison
    }

    /// Where a class itself defines `name`, and whether `@dataclass` wrote it there.
    fn defined_by(
        &self,
        class: Definition<'db>,
        name: &str,
        on_instance: bool,
    ) -> (Vec<ResolvedDefinition<'db>>, bool) {
        let own = own_definitions(self.db, class, name, on_instance);
        if own.is_empty()
            && COMPARISONS.contains(&name)
            && let Some(made) = made_by_dataclass(self.db, class, name)
        {
            return (vec![made], true);
        }
        (own, false)
    }

    /// Whether a target is a comparison that `@dataclass` writes.
    fn is_generated(&self, target: usize) -> bool {
        self.targets[target]
            .iter()
            .any(|place| matches!(place, ResolvedDefinition::FileWithRange(_)))
    }

    /// Finds a method of the class of a class, such as `EnumMeta.__getitem__` for `Color["RED"]`. For
    /// `type[T]`, it looks at the class of each type that `T` stands for.
    pub(crate) fn metaclass_attribute_is(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        targets: &[usize],
    ) -> AttributeUse {
        let held = attribute.value.inferred_type(&file.model);
        let parts = held.map_or_default(|held| file.elements_of(held));
        let mut found: Vec<AttributeUse> = parts
            .iter()
            .flat_map(|element| &element.parts)
            .map(|part| {
                if part.kind(self.db) != Kind::Class {
                    return AttributeUse::default();
                }
                let own = || file.class_of_any_self(&attribute.value, part.held);
                let class = class_definition(&file.model, part.held).or_else(own);
                self.in_metaclass(class, attribute.attr.as_str(), targets)
            })
            .collect();
        if found.len() == 1 {
            return found.remove(0);
        }
        AttributeUse {
            may_be_inherited: found.iter().any(|it| it.may_be_inherited),
            in_types: found.into_iter().map(|it| it.targets).collect(),
            ..AttributeUse::default()
        }
    }

    /// [`Self::metaclass_attribute_is`] for a name that surely is a class, or a form such as `List` or
    /// `Union` from `typing`. `None` when only ty can tell what it is: see [`OpenFile::type_by_name`].
    pub(crate) fn metaclass_attribute_by_name(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        targets: &[usize],
    ) -> Option<AttributeUse> {
        match file.type_by_name(&attribute.value)? {
            Type::SpecialForm(_) => Some(AttributeUse::default()),
            held @ Type::ClassLiteral(_) => {
                let class = class_definition(&file.model, held);
                Some(self.in_metaclass(class, attribute.attr.as_str(), targets))
            }
            _ => None,
        }
    }

    /// Which targets the class of a class defines as `name`, or one that it inherits from.
    /// `may_be_inherited` says that a class with no known type may have it.
    fn in_metaclass(
        &self,
        class: Option<Definition<'db>>,
        name: &str,
        targets: &[usize],
    ) -> AttributeUse {
        // Working out the bases of a class asks ty about all that is around it, which can take forever.
        if !targets.iter().any(|&target| self.is_of_metaclass(target)) {
            return AttributeUse::default();
        }
        let Some(made_by) = class.and_then(|class| self.metaclass(class)) else {
            return AttributeUse {
                may_be_inherited: true,
                ..AttributeUse::default()
            };
        };
        let place = self.defined_in(made_by, name, true);
        AttributeUse {
            targets: self.matching(&place.definitions, targets),
            may_be_inherited: place.may_be_inherited,
            ..AttributeUse::default()
        }
    }

    /// The class of a class: the first `metaclass=...` among those it inherits from, or `type`.
    fn metaclass(&self, class: Definition<'db>) -> Option<Definition<'db>> {
        for ancestor in self.ancestors(class).iter() {
            let Ancestor::Known(class) = *ancestor else {
                return None;
            };
            let module = parsed_module(self.db, class.python_file(self.db)).load(self.db);
            let node = class.kind(self.db).as_class()?.node(&module);
            let arguments = node.arguments.as_deref();
            if let Some(given) = arguments.and_then(|all| all.find_keyword("metaclass")) {
                let model = SemanticModel::new(self.db, class.program_file(self.db));
                return class_of(&model, given.value.inferred_type(&model)?);
            }
        }
        self.type_itself()
    }

    /// Where `type` is defined.
    fn type_itself(&self) -> Option<Definition<'db>> {
        let made = KnownClass::Type.to_instance(self.db, &self.probe.program_environment());
        class_definition(&self.probe, made)
    }

    /// Whether the class of a class may have this target. `false` for a method of a class such as `list`,
    /// which does not inherit from `type`.
    pub(crate) fn is_of_metaclass(&self, target: usize) -> bool {
        let type_itself = self.type_itself().map(Ancestor::Known);
        self.targets[target].iter().any(|found| {
            let class = found.definition().and_then(|definition| {
                let index = semantic_index(self.db, definition.program_file(self.db));
                let scope = index.scope(definition.file_scope(self.db));
                let class = scope.node().as_class()?;
                Some(index.expect_single_definition(self.db, class))
            });
            class.is_none_or(|class| {
                let ancestors = self.ancestors(class);
                let mut ancestors = ancestors.iter().copied();
                ancestors.any(|it| matches!(it, Ancestor::Unknown) || Some(it) == type_itself)
            })
        })
    }

    /// Looks past `self.name = value` in a subclass, to the classes it inherits `name` from.
    fn assigned_over(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        object: Option<Definition<'db>>,
        found: &[ResolvedDefinition<'db>],
        targets: &[usize],
    ) -> AttributeUse {
        let class = found
            .iter()
            .filter_map(ResolvedDefinition::definition)
            .filter(|&definition| is_member(self.db, definition))
            .find_map(|definition| {
                semantic_index(self.db, definition.program_file(self.db))
                    .class_definition_of_method(self.db, definition.file_scope(self.db))
            });
        let Some(class) = class else {
            return AttributeUse::default();
        };
        let classes = self.after(class, object.unwrap_or(class));
        let mut found = self.search(&classes, attribute, targets, true);
        if attribute.ctx.is_load() {
            // The assignment says what the object holds, and was reported itself.
            found.may_be_inherited = false;
            // After `self.save = other`, reading `self.save` gives `other`, not the method.
            if !found.targets.is_empty()
                && static_member_type_for_attribute(&file.model, attribute)
                    .is_some_and(|held| is_function(self.db, held))
            {
                found.targets.clear();
            }
        }
        found
    }

    /// The classes that come after `class` for an object of the class `object`.
    fn after(&self, class: Definition<'db>, object: Definition<'db>) -> Vec<Ancestor<'db>> {
        let classes = self.ancestors(object);
        let at = classes
            .iter()
            .position(|&other| other == Ancestor::Known(class));
        match at {
            Some(at) => classes[at + 1..].to_vec(),
            None => self.ancestors(class)[1..].to_vec(),
        }
    }

    /// Resolves an attribute of `super()`, which looks in the classes that come after `pivot`.
    fn super_attribute_is(
        &self,
        file: &OpenFile<'db>,
        attribute: &ExprAttribute,
        pivot: Type<'db>,
        targets: &[usize],
    ) -> AttributeUse {
        let model = &file.model;
        let mut found = AttributeUse::default();
        if let Some(pivot) = class_of(model, pivot) {
            // `super(Parent, self)` goes by the classes of `self`.
            let object = file.class_around(&attribute.value).unwrap_or(pivot);
            let classes = self.after(pivot, object);
            let comparison = self.comparison(&classes, attribute.attr.as_str());
            if comparison.is_generated {
                found.targets = self.matching(&comparison.found, targets);
                found.may_be_inherited = comparison.may_be_other;
                return found;
            }
            found = self.search(&classes, attribute, targets, false);
            // ty knows no type for what is missing. A base that is written as `Any` gives `Any`.
            found.may_be_mixed_in = attribute.ctx.is_load()
                && attribute
                    .inferred_type(model)
                    .is_some_and(|held| held.is_unknown())
                && file.can_have_subclass(object)
                && !classes.iter().any(|class| match *class {
                    Ancestor::Known(class) => {
                        !own_definitions(self.db, class, attribute.attr.as_str(), false).is_empty()
                    }
                    Ancestor::Unknown => false,
                });
        }
        // `object`, and classes made by a call, are not among those.
        if found.targets.is_empty()
            && let Some(held @ (Type::FunctionLiteral(_) | Type::BoundMethod(_))) =
                attribute.inferred_type(model)
            && let Some(definition) = held
                .definition(self.db, &model.program_environment())
                .and_then(|definition| definition.definition())
        {
            return AttributeUse {
                targets: self.matching(&[ResolvedDefinition::Definition(definition)], targets),
                ..AttributeUse::default()
            };
        }
        found
    }

    /// Finds the first of `classes` that has the attribute. An assignment such as
    /// `self.name = value` in one of them does not hide the classes after it.
    fn search(
        &self,
        classes: &[Ancestor<'db>],
        attribute: &ExprAttribute,
        targets: &[usize],
        on_instance: bool,
    ) -> AttributeUse {
        let mut may_be_inherited = false;
        for class in classes {
            let Ancestor::Known(class) = *class else {
                may_be_inherited = true;
                continue;
            };
            let found = own_definitions(self.db, class, attribute.attr.as_str(), on_instance);
            let targets = self.matching(&found, targets);
            if !targets.is_empty() {
                return AttributeUse {
                    targets,
                    ..AttributeUse::default()
                };
            }
            let hides = found
                .iter()
                .filter_map(ResolvedDefinition::definition)
                .any(|definition| !is_member(self.db, definition));
            if hides {
                return AttributeUse::default();
            }
        }
        AttributeUse {
            may_be_inherited,
            ..AttributeUse::default()
        }
    }

    /// A class and those it inherits from, in the order in which Python looks through them.
    fn ancestors(&self, class: Definition<'db>) -> Rc<[Ancestor<'db>]> {
        if let Some(known) = self.ancestors.borrow().get(&class) {
            return known.clone();
        }
        let mut order = vec![Ancestor::Known(class)];
        // For a class that inherits from itself, which is an error in Python.
        self.ancestors
            .borrow_mut()
            .insert(class, order.clone().into());
        let bases = bases_of(self.db, class);
        let mut queues: Vec<Vec<Ancestor>> = bases
            .iter()
            .map(|base| match base {
                Ancestor::Known(base) => self.ancestors(*base).to_vec(),
                Ancestor::Unknown => vec![Ancestor::Unknown],
            })
            .collect();
        queues.push(bases);
        loop {
            queues.retain(|queue| !queue.is_empty());
            // Python takes the first class that no other base puts later.
            let next = queues
                .iter()
                .map(|queue| queue[0])
                .find(|first| !queues.iter().any(|queue| queue[1..].contains(first)))
                .or_else(|| queues.first().map(|queue| queue[0]));
            let Some(next) = next else { break };
            for queue in &mut queues {
                queue.retain(|&class| class != next);
            }
            order.push(next);
        }
        let order: Rc<[Ancestor]> = order.into();
        self.ancestors.borrow_mut().insert(class, order.clone());
        order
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

    /// Whether importing `module` in this file imports the banned module `banned`, or one inside it,
    /// under another name, such as `db` for the `shop/db.py` beside the file.
    pub(crate) fn is_other_name(&self, file: &OpenFile<'db>, module: &str, banned: &str) -> bool {
        let file_of = |name: &str| file.model.resolve_module(Some(name), 0)?.file(self.db);
        // Both names end like the path of the file.
        let last = banned.rsplit('.').next().unwrap_or(banned);
        let mut end = 0;
        module.split('.').any(|part| {
            end += part.len() + 1;
            part == last
                && file_of(&module[..end - 1])
                    .is_some_and(|found| Some(found) == self.file_of_module(banned))
        })
    }

    fn program_file(&self, file: File) -> ProgramFile<'db> {
        self.program.program_file(self.db, file)
    }

    fn file_of_module(&self, name: &str) -> Option<File> {
        self.probe.resolve_module(Some(name), 0)?.file(self.db)
    }

    pub(crate) fn import_is(
        &self,
        file: &OpenFile<'db>,
        import: &StmtImportFrom,
        symbol: &str,
        targets: &[usize],
    ) -> Vec<usize> {
        // Without a file, the symbol can only be a module, and no target is one.
        let module = file
            .model
            .resolve_module(import.module.as_deref(), import.level)
            .and_then(|module| module.file(self.db));
        if !module.is_some_and(|module| {
            self.may_hold_target(self.program_file(module), &Name::new(symbol))
        }) {
            return Vec::new();
        }
        let found = definitions_for_imported_symbol(
            &file.model,
            import,
            symbol,
            ImportAliasResolution::ResolveAliases,
        );
        self.matching_or_held(file, &found, targets)
    }

    /// The targets that the module with this full name holds under `name`, if it belongs to the project or
    /// the standard library and does not define a target under that name itself.
    pub(crate) fn held_by_module(
        &self,
        file: &OpenFile<'db>,
        module: &str,
        name: &str,
    ) -> Rc<[usize]> {
        let Some(module) = self.renaming_module(file, module) else {
            return Rc::default();
        };
        let place = (module, Name::new(name));
        // Most of the names that lead to a target are where it is defined. The engine finds those by name.
        let homes = self.homes.as_ref();
        if homes.is_some_and(|homes| homes.contains(&place))
            || !self.may_hold_target(place.0, &place.1)
        {
            return Rc::default();
        }
        self.held_in(&Origin::Global(place.0, place.1))
    }

    /// The file of a module that may give a target another name. Following the names in installed packages
    /// takes too much time.
    fn renaming_module(&self, file: &OpenFile<'db>, module: &str) -> Option<ProgramFile<'db>> {
        let importing = file.model.program_file();
        let mut known = self.renaming_modules.borrow_mut();
        let known = known.entry(importing).or_default();
        if let Some(&found) = known.get(module) {
            return found;
        }
        let found = file.model.resolve_module(Some(module), 0);
        let found = found.filter(|found| {
            let path = found.search_path(self.db);
            path.is_none_or(|path| path.is_first_party() || path.is_standard_library())
        });
        let found = found.and_then(|found| Some(self.program_file(found.file(self.db)?)));
        known.insert(module.to_string(), found);
        found
    }

    /// Like [`Self::matching`], but also finds what a module holds under a name that it assigned, as
    /// in `open = builtins.open`. What this file assigns is in the types.
    fn matching_or_held(
        &self,
        file: &OpenFile<'db>,
        found: &[ResolvedDefinition<'db>],
        targets: &[usize],
    ) -> Vec<usize> {
        let mut matched = self.matching(found, targets);
        if matched.len() == targets.len() {
            return matched;
        }
        let mut last = None;
        for definition in found.iter().filter_map(ResolvedDefinition::definition) {
            let from = definition.program_file(self.db);
            let is_assigned = matches!(
                definition.kind(self.db),
                DefinitionKind::Assignment(_) | DefinitionKind::AnnotatedAssignment(_)
            );
            if !is_assigned
                || from == file.model.program_file()
                || !definition.file_scope(self.db).is_global()
            {
                continue;
            }
            let Some(name) = symbol_name(self.db, definition) else {
                continue;
            };
            let place = Origin::Global(from, name.clone());
            // A module may assign to one name many times.
            if last.as_ref() != Some(&place) && self.may_hold_target(from, &name) {
                matched.extend_from_slice(&self.held_in(&place));
                last = Some(place);
            }
        }
        targets
            .iter()
            .copied()
            .filter(|target| matched.contains(target))
            .collect()
    }

    /// The targets that a name in a module may hold when all of the module has run.
    ///
    /// This follows imports and assignments of names by what they say. Asking ty for the type of a
    /// value is no option: it works out the whole module for that, which can take a second.
    fn held_in(&self, first: &Origin<'db>) -> Rc<[usize]> {
        if let Some(known) = self.held.borrow().get(first) {
            return known.clone();
        }
        let mut places = vec![first.clone()];
        let mut numbers = HashMap::from([(first.clone(), 0)]);
        // What each place leads to, the ones that lead to it, and the targets found for it.
        let mut steps: Vec<Step> = Vec::new();
        let mut led_from: Vec<Vec<usize>> = vec![Vec::new()];
        while let Some(place) = places.get(steps.len()) {
            let known = self.held.borrow().get(place).cloned();
            let (step, onward) = match known {
                Some(known) => (Step::to(known.to_vec()), Vec::new()),
                None => self.step(place),
            };
            let number = steps.len();
            steps.push(step);
            for place in onward {
                let next = *numbers.entry(place).or_insert_with_key(|place| {
                    places.push(place.clone());
                    led_from.push(Vec::new());
                    places.len() - 1
                });
                steps[number].onward.push(next);
                led_from[next].push(number);
            }
        }
        // Names can lead to each other in a circle, so go on until nothing changes.
        let mut held: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); steps.len()];
        let mut waiting: Vec<usize> = (0..steps.len()).collect();
        while let Some(number) = waiting.pop() {
            let found = steps[number].targets(&held);
            if found != held[number] {
                held[number] = found;
                waiting.extend_from_slice(&led_from[number]);
            }
        }
        let mut known = self.held.borrow_mut();
        for (place, held) in places.into_iter().zip(held) {
            known.insert(place, held.into_iter().collect());
        }
        known[first].clone()
    }

    /// The targets that a place is itself, and the places that say what else it holds.
    fn step(&self, place: &Origin<'db>) -> (Step, Vec<Origin<'db>>) {
        let db = self.db;
        let definition = match place {
            Origin::Builtin(name) => {
                // `IOError` was assigned `OSError`.
                let found = self.builtin(name);
                let onward = found.iter().filter_map(ResolvedDefinition::definition);
                let onward = onward.map(Origin::Definition).collect();
                return (Step::to(Vec::new()), onward);
            }
            Origin::Global(file, name) => {
                let left = left_at_the_end(db, *file, name);
                let onward = left.into_iter().map(Origin::Definition).collect();
                return (Step::through(*file, db), onward);
            }
            Origin::Definition(definition) => *definition,
        };
        let file = definition.program_file(db);
        let model = SemanticModel::new(db, file);
        let module = parsed_module(db, file.python_file(db)).load(db);
        let in_module = |from: &StmtImportFrom, name: &Name| {
            let module = model.resolve_module(from.module.as_deref(), from.level)?;
            let file = self.program_file(module.file(db)?);
            Some(Origin::Global(file, name.clone()))
        };
        let onward = match definition.kind(db) {
            DefinitionKind::ImportFrom(import) => {
                let name = &import.alias(&module).name.id;
                in_module(import.import(&module), name)
                    .into_iter()
                    .collect()
            }
            DefinitionKind::StarImport(import) => symbol_name(db, definition)
                .and_then(|name| in_module(import.import(&module), &name))
                .into_iter()
                .collect(),
            _ => match assigned_value(db, definition, &module) {
                Some(Expr::Name(name)) => match self.bound_at_use(file, name) {
                    Some(found) => found.into_iter().map(Origin::Definition).collect(),
                    None => vec![Origin::Builtin(name.id.clone())],
                },
                Some(Expr::Attribute(attribute)) => self
                    .modules_at_use(&model, &attribute.value)
                    .into_iter()
                    .filter_map(|module| module.file(db))
                    .map(|file| Origin::Global(self.program_file(file), attribute.attr.id.clone()))
                    .collect(),
                _ => Vec::new(),
            },
        };
        let all: Vec<usize> = (0..self.targets.len()).collect();
        let own = self.matching(&[ResolvedDefinition::Definition(definition)], &all);
        let step = Step {
            own,
            ..Step::through(file, db)
        };
        (step, onward)
    }

    /// What binds `name` where the top level of a module reads it. `None` if nothing in the module does.
    /// Empty when it is not clear which ones count.
    fn bound_at_use(
        &self,
        file: ProgramFile<'db>,
        name: &ExprName,
    ) -> Option<Vec<Definition<'db>>> {
        let index = semantic_index(self.db, file);
        let global = FileScopeId::global();
        let table = index.place_table(global);
        if !table.symbol(table.symbol_id(name.id.as_str())?).is_bound() {
            return None;
        }
        let Some(at) = index.try_expression_use_id(name.into()) else {
            return Some(Vec::new());
        };
        let mut found: Vec<_> = index
            .use_def_map(self.db, global)
            .bindings_at_use(at)
            .take(MOST_DEFINITIONS + 1)
            .filter(|binding| {
                binding.reachability_constraint != ScopedReachabilityConstraintId::ALWAYS_FALSE
            })
            .filter_map(|binding| binding.binding.definition())
            .collect();
        if found.is_empty() {
            return None;
        }
        // In a loop, code further down may have bound it in the round before.
        let mut kinds = found.iter().map(|definition| definition.kind(self.db));
        if found.len() > MOST_DEFINITIONS || !kinds.all(DefinitionKind::is_user_visible) {
            return Some(Vec::new());
        }
        // Some may be for another version of Python. Those that are still there at the end are not. If
        // none is, nothing cheap tells.
        if found.len() > 1 {
            let left = left_at_the_end(self.db, file, &name.id);
            found.retain(|definition| left.contains(definition));
        }
        Some(found)
    }

    /// The modules that `os` or `os.path` may be where the top level of a module reads it.
    fn modules_at_use(&self, model: &SemanticModel<'db>, expr: &Expr) -> Vec<Module<'db>> {
        match expr {
            Expr::Name(name) => {
                let found = self.bound_at_use(model.program_file(), name);
                let found = found.unwrap_or_default().into_iter();
                found
                    .filter_map(|definition| self.imported_module(model, definition))
                    .collect()
            }
            Expr::Attribute(attribute) => {
                let packages = self.modules_at_use(model, &attribute.value).into_iter();
                packages
                    .filter_map(|package| self.module_in(package, attribute.attr.as_str()))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// The module that an import binds. `None` for other definitions.
    fn imported_module(
        &self,
        model: &SemanticModel<'db>,
        definition: Definition<'db>,
    ) -> Option<Module<'db>> {
        let parsed = parsed_module(self.db, model.python_file()).load(self.db);
        match definition.kind(self.db) {
            DefinitionKind::Import(import) => {
                let (_, stands_for) = binding(import.alias(&parsed));
                model.resolve_module(Some(stands_for), 0)
            }
            DefinitionKind::ImportFrom(import) => {
                let from = import.import(&parsed);
                let package = model.resolve_module(from.module.as_deref(), from.level)?;
                self.module_in(package, import.alias(&parsed).name.as_str())
            }
            _ => None,
        }
    }

    /// The module that a package has under its own name. `None` if the package may bind that name to
    /// something else, as in `from other import json` beside a `json.py`.
    fn module_in(&self, package: Module<'db>, name: &str) -> Option<Module<'db>> {
        let db = self.db;
        if let Some(file) = package.file(db) {
            let file = self.program_file(file);
            let table = semantic_index(db, file).place_table(FileScopeId::global());
            let is_bound = table
                .symbol_id(name)
                .is_some_and(|symbol| table.symbol(symbol).is_bound());
            if is_bound {
                let model = SemanticModel::new(db, file);
                let parsed = parsed_module(db, file.python_file(db)).load(db);
                let is_the_module = |definition: &Definition<'db>| match definition.kind(db) {
                    DefinitionKind::ImportFromSubmodule(_) => true,
                    DefinitionKind::ImportFrom(import) => {
                        let from = import.import(&parsed);
                        import.alias(&parsed).name.as_str() == name
                            && model.resolve_module(from.module.as_deref(), from.level)
                                == Some(package)
                    }
                    // The type stub of `os` says `path = _path`.
                    DefinitionKind::Assignment(_) => file.file(db).is_stub(db),
                    _ => false,
                };
                let left = left_at_the_end(db, file, &Name::new(name));
                if left.is_empty() || !left.iter().all(is_the_module) {
                    return None;
                }
            }
        }
        let full_name = format!("{}.{name}", package.name(db));
        self.probe.resolve_module(Some(&full_name), 0)
    }

    /// Whether a target is a class, also one with a second name or made by a call.
    pub(crate) fn is_class(&self, target: usize) -> bool {
        !self.classes_of(target).is_empty()
    }

    /// Whether a target is a method of a class whose objects are the forms of `typing`, such as `Union`
    /// and `List`.
    pub(crate) fn is_of_form(&self, target: usize) -> bool {
        let definitions = self.targets[target]
            .iter()
            .filter_map(ResolvedDefinition::definition);
        definitions.into_iter().any(|definition| {
            let module = parsed_module(self.db, definition.python_file(self.db)).load(self.db);
            let class = definition.scope(self.db).name(self.db, &module);
            matches!(class, "_SpecialForm" | "_Alias")
        })
    }

    /// The classes that a target names. After `Old = New`, that is `New` for `Old`. There are several
    /// when its module chooses between them.
    fn classes_of(&self, target: usize) -> Rc<[Definition<'db>]> {
        if let Some(known) = self.classes.borrow().get(&target) {
            return known.clone();
        }
        let mut found: Vec<Definition> = self.targets[target]
            .iter()
            .filter_map(ResolvedDefinition::definition)
            .filter(|definition| definition.kind(self.db).as_class().is_some())
            .collect();
        if let TargetKind::Symbol { statement, .. } = self.kinds[target] {
            let module = parsed_module(self.db, self.probe.python_file()).load(self.db);
            let held = module.syntax().body[statement]
                .as_expr_stmt()
                .and_then(|stmt| stmt.value.inferred_type(&self.probe));
            let parts = match held {
                Some(Type::Union(union)) => union.elements(self.db).to_vec(),
                held => held.into_iter().collect(),
            };
            found.extend(parts.iter().filter_map(|&part| class_of(&self.probe, part)));
        }
        let found: Rc<[Definition]> = found.into();
        self.classes.borrow_mut().insert(target, found.clone());
        found
    }

    /// Whether a value may be an instance of a target or of a class that inherits from it.
    pub(crate) fn may_be(&self, file: &OpenFile<'db>, expr: &Expr, target: usize) -> bool {
        let mut classes = Vec::new();
        if let Some(held) = file.known_type(expr) {
            file.add_classes(expr, held, &mut classes);
        }
        let targets = self.classes_of(target);
        classes.into_iter().any(|class| {
            self.ancestors(class).iter().any(|ancestor| match ancestor {
                Ancestor::Known(class) => targets.contains(class),
                Ancestor::Unknown => false,
            })
        })
    }

    /// See [`crate::FileContext::catches`].
    pub(crate) fn catches(
        &self,
        file: &OpenFile<'db>,
        caught: Option<&Expr>,
        named: &str,
        docstring: &ExprStringLiteral,
    ) -> Catch {
        let named = self.classes_named(file, named, docstring);
        if named.is_empty() {
            return Catch::Unknown;
        }
        let base = self.builtin(&Name::new_static("BaseException"));
        let every_error: Vec<_> = base
            .iter()
            .filter_map(ResolvedDefinition::definition)
            .collect();
        let is_error = self.any_inherits(&named, &every_error);
        if is_error == Some(false) {
            return Catch::Never;
        }
        let Some(caught) = caught else {
            return is_error.map_or(Catch::Unknown, |_| Catch::Always);
        };
        let mut classes = Vec::new();
        add_classes_in(&file.model, caught, MOST_STEPS, &mut classes);
        if classes.is_empty() {
            return Catch::Unknown;
        }
        match (
            self.any_inherits(&named, &classes),
            self.any_inherits(&classes, &named),
        ) {
            (Some(true), _) => Catch::Always,
            (_, Some(true)) => Catch::Sometimes,
            (Some(false), Some(false)) => Catch::Never,
            _ => Catch::Unknown,
        }
    }

    /// Whether one of these classes is, or inherits from, one of `bases`. `None` when that is not known.
    fn any_inherits(&self, classes: &[Definition<'db>], bases: &[Definition<'db>]) -> Option<bool> {
        let mut is_sure = true;
        for &class in classes {
            for ancestor in self.ancestors(class).iter() {
                match ancestor {
                    Ancestor::Known(class) if bases.contains(class) => return Some(true),
                    Ancestor::Known(_) => {}
                    Ancestor::Unknown => is_sure = false,
                }
            }
        }
        is_sure.then_some(false)
    }

    /// The classes that a name in a docstring means there: `Closed`, `errors.Closed` or `shop.errors.Closed`, whether or not
    /// the file imports `shop`.
    fn classes_named(
        &self,
        file: &OpenFile<'db>,
        named: &str,
        docstring: &ExprStringLiteral,
    ) -> Vec<Definition<'db>> {
        let in_module = |module: ProgramFile<'db>, name: &str| {
            let parsed = parsed_module(self.db, module.python_file(self.db)).load(self.db);
            definitions_for_name(
                &SemanticModel::new(self.db, module),
                name,
                AnyNodeRef::from(parsed.syntax()),
                ImportAliasResolution::ResolveAliases,
            )
        };
        let mut parts = named.split('.');
        // ty knows the docstring, but not the names in it, so the docstring says where to look from.
        let mut found = definitions_for_name(
            &file.model,
            parts.next().unwrap_or(named),
            AnyNodeRef::ExprStringLiteral(docstring),
            ImportAliasResolution::ResolveAliases,
        );
        for part in parts {
            let modules = found.iter().filter_map(|found| match found {
                ResolvedDefinition::Module(module) => Some(*module),
                _ => None,
            });
            found = modules.flat_map(|module| in_module(module, part)).collect();
        }
        if found.is_empty()
            && let Some((module, name)) = named.rsplit_once('.')
            && let Some(module) = file.model.resolve_module(Some(module), 0)
            && let Some(module) = module.file(self.db)
        {
            found = in_module(self.db.program_file(module), name);
        }
        let mut classes = Vec::new();
        add_classes_of(self.db, &found, MOST_STEPS, &mut classes);
        classes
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

    /// Leaves out the targets that share only their definition with what the code names. `named`
    /// says what that is, or nothing when the imports don't tell.
    fn without_twins(
        &self,
        mut matched: Vec<usize>,
        named: impl FnOnce() -> Vec<Twin>,
    ) -> Vec<usize> {
        if matched.iter().any(|&id| !self.twins[id].is_empty()) {
            let named = named();
            matched.retain(|&id| {
                let wanted = &self.twins[id];
                wanted.is_empty()
                    || named.is_empty()
                    || wanted.iter().any(|twin| named.contains(twin))
            });
        }
        matched
    }
}

/// When the code that names something runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    /// Where it stands, or when the function around it is called.
    Here,
    /// Where it stands or later, as in an annotation.
    AsType,
    /// Later, as in an annotation in quotes.
    Quoted,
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

    /// Whether an attribute such as `os.path` is the module called `name`. `None` when ty finds
    /// nothing there, as for a submodule that this file does not import.
    pub(crate) fn is_module(&self, attribute: &ExprAttribute, name: &str) -> Option<bool> {
        let db = self.model.db();
        let holds = |held: Option<Type<'db>>| {
            held.is_some_and(|held| holds_module(&self.model, held, name))
        };
        // The first type is only right for reading, and the second does not see into a union.
        if (attribute.ctx.is_load() && holds(attribute.inferred_type(&self.model)))
            || holds(static_member_type_for_attribute(&self.model, attribute))
        {
            return Some(true);
        }
        // A package that imports from its own module has that module as an attribute.
        definitions_for_attribute(&self.model, attribute)
            .iter()
            .filter_map(ResolvedDefinition::definition)
            .any(|definition| !definition.kind(db).is_import())
            .then_some(false)
    }

    /// Whether all that is known about an object is that `hasattr` found something in it, as for one
    /// with the type `object`.
    pub(crate) fn is_known_by_hasattr(&self, expr: &Expr) -> bool {
        let db = self.model.db();
        match expr.inferred_type(&self.model) {
            Some(Type::Intersection(both)) => both
                .iter_positive(db)
                .all(|part| self.is_from_hasattr(part)),
            Some(held) => self.is_from_hasattr(held),
            None => false,
        }
    }

    /// Whether `held` is what ty makes of `hasattr(thing, "name")`: a Protocol with that name. One that
    /// someone wrote has a definition.
    fn is_from_hasattr(&self, held: Type<'db>) -> bool {
        matches!(held, Type::ProtocolInstance(_))
            && held
                .definition(self.model.db(), &self.model.program_environment())
                .is_none()
    }

    /// Whether a plain name holds the module called `module`.
    pub(crate) fn name_is_module(&self, name: &ExprName, module: &str) -> bool {
        name.inferred_type(&self.model)
            .is_some_and(|held| holds_module(&self.model, held, module))
    }

    /// Whether `attribute` is assigned inside the class that has one of `found`.
    fn creates(&self, found: &[ResolvedDefinition<'db>], attribute: &ExprAttribute) -> bool {
        let db = self.model.db();
        found
            .iter()
            .filter_map(ResolvedDefinition::definition)
            .filter(|definition| definition.program_file(db) == self.model.program_file())
            .any(|definition| {
                let index = semantic_index(db, definition.program_file(db));
                let scope = definition.file_scope(db);
                let class = if is_member(db, definition) {
                    index.class_definition_of_method(db, scope)
                } else {
                    index
                        .scope(scope)
                        .node()
                        .as_class()
                        .map(|class| index.expect_single_definition(db, class))
                };
                class.is_some_and(|class| {
                    own_definitions(db, class, attribute.attr.as_str(), true)
                        .iter()
                        .filter_map(ResolvedDefinition::definition)
                        .any(|own| {
                            let kind = own.kind(db);
                            // `self.count += 1` needs it to exist already.
                            !matches!(kind, DefinitionKind::AugmentedAssignment(_))
                                && kind.target_range(&self.module) == attribute.range()
                        })
                })
            })
    }

    /// The class of the object that `attribute` is read from, when it is a single known one.
    fn class_of_object(
        &self,
        attribute: &ExprAttribute,
        object: Type<'db>,
    ) -> Option<Definition<'db>> {
        let db = self.model.db();
        match object {
            Type::NominalInstance(_) => object
                .definition(db, &self.model.program_environment())?
                .definition()
                .filter(|definition| definition.kind(db).as_class().is_some()),
            Type::TypeVar(variable)
                if matches!(
                    variable.typevar(db).kind(db),
                    TypeVarKind::TypingSelf { .. }
                ) =>
            {
                self.class_of_self(&attribute.value, object)
            }
            Type::TypeVar(_) => match *self.in_variables(object) {
                [only] => self.class_of_object(attribute, only.held),
                _ => None,
            },
            _ => None,
        }
    }

    /// Adds the classes that a value of the type `held` may be an instance of.
    fn add_classes(&self, expr: &Expr, held: Type<'db>, classes: &mut Vec<Definition<'db>>) {
        let db = self.model.db();
        let environment = self.model.program_environment();
        match held {
            Type::Union(union) => {
                for &part in union.elements(db) {
                    self.add_classes(expr, part, classes);
                }
            }
            Type::Intersection(both) => {
                for part in both.iter_positive(db) {
                    let is_variable = matches!(part, Type::TypeVar(_))
                        && variable_definition(&self.model, part).is_some();
                    if !is_variable {
                        self.add_classes(expr, part, classes);
                    }
                }
                for part in self.in_variables(held) {
                    if !part.is_class {
                        self.add_classes(expr, part.held, classes);
                    }
                }
            }
            Type::TypeAlias(alias) => self.add_classes(expr, alias.value_type(db), classes),
            Type::NewTypeInstance(new) => {
                self.add_classes(expr, new.concrete_base_type(db), classes);
            }
            Type::TypeVar(variable)
                if matches!(
                    variable.typevar(db).kind(db),
                    TypeVarKind::TypingSelf { .. }
                ) =>
            {
                classes.extend(self.class_of_self(expr, held));
            }
            Type::TypeVar(_) => {
                for part in self.in_variables(held) {
                    if !part.is_class {
                        self.add_classes(expr, part.held, classes);
                    }
                }
            }
            Type::RecursiveVar(_) => {}
            _ => {
                let definition = held.definition(db, &environment);
                // What Python makes of code such as a function, which ty has types of its own for.
                let is_builtin = definition
                    .as_ref()
                    .and_then(TypeDefinition::definition)
                    .and_then(|found| standard_module(db, found.program_file(db)))
                    .is_some_and(|module| module == "builtins");
                let made = match held {
                    // The value is a class itself, not an instance of it.
                    _ if is_class(held) => Some(KnownClass::Type),
                    Type::FunctionLiteral(_) | Type::BoundMethod(_) if is_builtin => {
                        Some(KnownClass::BuiltinFunctionType)
                    }
                    Type::FunctionLiteral(_) => Some(KnownClass::FunctionType),
                    Type::Callable(_) if expr.is_lambda_expr() => Some(KnownClass::FunctionType),
                    Type::BoundMethod(_) => Some(KnownClass::MethodType),
                    Type::ModuleLiteral(_) => Some(KnownClass::ModuleType),
                    Type::TypedDict(_) => Some(KnownClass::Dict),
                    _ => None,
                };
                if let Some(made) = made {
                    let made = made.to_instance(db, &environment);
                    classes.extend(class_definition(&self.model, made));
                }
                let class = match definition {
                    Some(TypeDefinition::EnumMember(member)) => {
                        let index = semantic_index(db, member.program_file(db));
                        let scope = index.scope(member.file_scope(db));
                        let class = scope.node().as_class();
                        class.map(|class| index.expect_single_definition(db, class))
                    }
                    _ if is_class(held) => None,
                    _ => class_definition(&self.model, held),
                };
                classes.extend(class);
            }
        }
    }

    /// The types that the type variables in `held` stand for. The rest of `held` is left out.
    fn in_variables(&self, held: Type<'db>) -> Vec<Part<'db>> {
        let db = self.model.db();
        match held {
            Type::Union(union) => {
                let parts = union.elements(db).iter();
                parts.flat_map(|&part| self.in_variables(part)).collect()
            }
            Type::Intersection(both) => {
                let (variables, others): (Vec<_>, Vec<_>) = both
                    .iter_positive(db)
                    .partition(|&part| variable_definition(&self.model, part).is_some());
                let environment = self.model.program_environment();
                let any_class = KnownClass::Type.to_instance(db, &environment);
                // `T | type[T]` is `T & type[Thing]` after `issubclass`.
                let mut others_here = others.iter();
                let may_be_class = others_here.any(|&other| other == any_class || is_class(other));
                variables
                    .into_iter()
                    .flat_map(|variable| {
                        let mut parts = self.in_variables(variable);
                        // The check that it is a class says nothing about an object of the class.
                        let mut objects = Vec::new();
                        if others.contains(&any_class) {
                            objects.extend(parts.extract_if(.., |part| !is_class(part.held)));
                        }
                        // ty can't tell what checks such as `issubclass` leave of a class.
                        if !matches!(variable, Type::SubclassOf(_)) {
                            self.narrow(both, &mut parts);
                        }
                        parts.append(&mut objects);
                        for part in &mut parts {
                            part.is_class |=
                                may_be_class && part.held != any_class && !is_class(part.held);
                        }
                        parts
                    })
                    .collect()
            }
            _ => {
                let mut parts = Vec::new();
                let Some(variable) = variable_definition(&self.model, held) else {
                    return parts;
                };
                let is_class = is_class(held);
                let mut left = bound_or_constraints(db, variable);
                left.reverse();
                let mut seen = HashSet::new();
                while let Some(part) = left.pop() {
                    if !seen.insert(part) {
                        continue;
                    }
                    match part {
                        Type::Union(union) => left.extend(union.elements(db).iter().rev()),
                        Type::TypeAlias(alias) => left.push(alias.value_type(db)),
                        // Python's typing rules allow no type variable here.
                        _ if variable_definition(&self.model, part).is_some() => {}
                        _ => parts.push(Part {
                            held: part,
                            is_class,
                        }),
                    }
                }
                parts
            }
        }
    }

    /// The types that a union consists of, or `held` alone, each with what its type variable stands for.
    fn elements_of(&self, held: Type<'db>) -> Vec<Element<'db>> {
        let db = self.model.db();
        let elements = match held {
            Type::Union(union) => union.elements(db).to_vec(),
            Type::TypeAlias(alias) => return self.elements_of(alias.value_type(db)),
            _ => vec![held],
        };
        let of_element = |&element: &Type<'db>| {
            let all = match element {
                Type::Intersection(both) => both.iter_positive(db).collect(),
                _ => vec![element],
            };
            let (variables, mut others): (Vec<_>, Vec<_>) = all
                .into_iter()
                .partition(|&part| variable_definition(&self.model, part).is_some());
            let mut parts = self.in_variables(element);
            if parts.is_empty() && !others.is_empty() {
                let held = others.remove(0);
                let is_class = false;
                parts.push(Part { held, is_class });
            }
            let mut stands_for = variables.iter().map(|&it| self.in_variables(it).len());
            // Nothing tells which method an object uses that has two classes, as after `isinstance`.
            let is_single = !variables.is_empty() || others.is_empty();
            Element {
                held: element,
                parts,
                others,
                has_variable: !variables.is_empty(),
                is_sure: is_single && stands_for.all(|count| count <= 1),
            }
        };
        elements.iter().map(of_element).collect()
    }

    /// Adds the Protocols that a value of the type `held` may be, also when a type variable stands for one.
    fn add_protocols(&self, held: Type<'db>, protocols: &mut Vec<HeldProtocol<'db>>) {
        let db = self.model.db();
        match held {
            Type::Union(union) => {
                for &part in union.elements(db) {
                    self.add_protocols(part, protocols);
                }
            }
            Type::Intersection(both) => {
                let (variables, others): (Vec<_>, Vec<_>) = both
                    .iter_positive(db)
                    .partition(|&part| variable_definition(&self.model, part).is_some());
                let all = if variables.is_empty() {
                    vec![others]
                } else {
                    let parts = self.in_variables(held).into_iter();
                    parts
                        .filter(|part| !part.is_class)
                        .map(|part| [&[part.held], &*others].concat())
                        .collect()
                };
                for fits in all {
                    if fits.iter().any(|&part| is_protocol(part)) {
                        let is_not = ruled_out(&self.model, held);
                        protocols.push(HeldProtocol { fits, is_not });
                    }
                }
            }
            Type::TypeAlias(alias) => self.add_protocols(alias.value_type(db), protocols),
            _ if is_protocol(held) => protocols.push(HeldProtocol {
                fits: vec![held],
                is_not: Vec::new(),
            }),
            _ => {
                for part in self.in_variables(held) {
                    if !part.is_class {
                        self.add_protocols(part.held, protocols);
                    }
                }
            }
        }
    }

    /// Leaves out the types that `isinstance` and the like rule out. `parts` is what a variable in
    /// `narrowed` stands for.
    fn narrow(&self, narrowed: IntersectionType<'db>, parts: &mut Vec<Part<'db>>) {
        let db = self.model.db();
        // Next to something unknown, nothing tells which of the others are ruled out.
        let has_unknown = parts.iter().any(|part| may_be_dynamic(db, part.held));
        if has_unknown || parts.len() > MOST_NARROWED {
            return;
        }
        // One is ruled out when the others cover all that is left. ty knows that, but only tells by
        // leaving something out of a union, and compares part by part there. A tuple makes one part
        // of them all.
        let environment = self.model.program_environment();
        let covers = |parts: &[Part<'db>], part: Type<'db>| {
            let all = UnionType::from_elements(db, &environment, parts.iter().map(|it| it.held));
            let [all, part] =
                [all, part].map(|held| Type::homogeneous_tuple(db, &environment, held));
            UnionType::from_two_elements(db, &environment, all, part) == all
        };
        // What a wider one covers may still have a method of its own, so that one doesn't count.
        let mut at = 0;
        while at < parts.len() {
            let mut rest = parts.clone();
            rest.retain(|&other| !covers(&[other], parts[at].held));
            if covers(&rest, Type::Intersection(narrowed)) {
                parts.remove(at);
            } else {
                at += 1;
            }
        }
    }

    /// Like [`Self::add_classes`], and also looks at what type variables stand for. Gives whether it found a
    /// class for every part of the type.
    fn add_all_classes(
        &self,
        expr: &Expr,
        held: Type<'db>,
        seen: &mut HashSet<Type<'db>>,
        classes: &mut Vec<Definition<'db>>,
    ) -> bool {
        let db = self.model.db();
        // A type variable may name itself in its bound, which is an error in Python.
        if !seen.insert(held) {
            return true;
        }
        let parts = match held {
            Type::Union(union) => union.elements(db).to_vec(),
            Type::TypeAlias(alias) => vec![alias.value_type(db)],
            Type::Intersection(both) => {
                // Each part is true of the same value, so one class is enough.
                let mut is_known = false;
                for part in both.iter_positive(db) {
                    is_known |= self.add_all_classes(expr, part, seen, classes);
                }
                return is_known;
            }
            _ => {
                let Some(variable) = variable_definition(&self.model, held) else {
                    // A class among several. An operator on it asks the class of the class instead.
                    if let Some(class) = class_of(&self.model, held) {
                        classes.push(class);
                        return false;
                    }
                    let before = classes.len();
                    self.add_classes(expr, held, classes);
                    return classes.len() > before;
                };
                bound_or_constraints(db, variable)
            }
        };
        let mut knows_all = !parts.is_empty();
        for part in parts {
            knows_all &= self.add_all_classes(expr, part, seen, classes);
        }
        knows_all
    }

    /// Adds the classes in which ty does not look for an attribute of `held`, each with whether
    /// `held` is an instance of it. These are `Box[int]` itself, an instance of a generic class
    /// with `@final`, such as `re.Match[str]`, and what a union behind a type alias holds.
    fn add_overlooked_classes(
        &self,
        expr: &Expr,
        held: Type<'db>,
        in_alias: bool,
        classes: &mut Vec<(Definition<'db>, bool)>,
    ) {
        let db = self.model.db();
        match held {
            Type::Union(union) => {
                for &part in union.elements(db) {
                    self.add_overlooked_classes(expr, part, in_alias, classes);
                }
            }
            Type::Intersection(both) => {
                for part in both.iter_positive(db) {
                    self.add_overlooked_classes(expr, part, in_alias, classes);
                }
            }
            Type::TypeAlias(alias) => {
                self.add_overlooked_classes(expr, alias.value_type(db), true, classes);
            }
            Type::GenericAlias(_) => {
                classes.extend(class_of(&self.model, held).map(|class| (class, false)));
            }
            Type::ClassLiteral(_) | Type::SubclassOf(_) if in_alias => {
                classes.extend(class_of(&self.model, held).map(|class| (class, false)));
            }
            Type::NominalInstance(_) | Type::NewTypeInstance(_) => {
                let mut found = Vec::new();
                self.add_classes(expr, held, &mut found);
                found.retain(|&class| in_alias || is_final(db, class));
                classes.extend(found.into_iter().map(|class| (class, true)));
            }
            _ if in_alias => {
                let mut found = Vec::new();
                self.add_classes(expr, held, &mut found);
                classes.extend(found.into_iter().map(|class| (class, true)));
            }
            _ => {}
        }
    }

    /// The class that `held` stands for if it is the type of a `self` or `cls`.
    fn class_of_any_self(&self, inside: &Expr, held: Type<'db>) -> Option<Definition<'db>> {
        let db = self.model.db();
        let variable = match held {
            Type::TypeVar(variable) => variable,
            Type::SubclassOf(class) => class.into_type_var()?,
            // `if self:` adds "and is true" to the type.
            Type::Intersection(both) => {
                return both
                    .iter_positive(db)
                    .find_map(|part| self.class_of_any_self(inside, part));
            }
            // So does each side of `if hasattr(self, "a") or hasattr(self, "b"):`.
            Type::Union(union) => {
                return union
                    .elements(db)
                    .iter()
                    .find_map(|&part| self.class_of_any_self(inside, part));
            }
            _ => return None,
        };
        matches!(
            variable.typevar(db).kind(db),
            TypeVarKind::TypingSelf { .. }
        )
        .then(|| self.class_of_self(inside, held))
        .flatten()
    }

    /// Whether what `attribute` reads from a `self` or `cls` of the type `held` is missing in its
    /// class, so that only a class that inherits from that one can bring it. Nothing known defines it.
    fn may_be_mixed_in(&self, attribute: &ExprAttribute, held: Type<'db>) -> bool {
        // An assignment creates what is missing.
        if attribute.ctx.is_store() {
            return false;
        }
        let Some(class) = self.class_of_any_self(&attribute.value, held) else {
            return false;
        };
        let is_missing = match static_member_type_for_attribute(&self.model, attribute) {
            None => true,
            // After `if hasattr(self, "name")`, ty takes `self.name` for an `object`. For a name that
            // the class has, the test adds nothing to the type.
            Some(member) => self.was_tested_by_hasattr(held) && is_object(&self.model, member),
        };
        is_missing && self.can_have_subclass(class)
    }

    fn was_tested_by_hasattr(&self, held: Type<'db>) -> bool {
        let db = self.model.db();
        match held {
            Type::Union(union) => union
                .elements(db)
                .iter()
                .any(|&part| self.was_tested_by_hasattr(part)),
            Type::Intersection(both) => both
                .iter_positive(db)
                .any(|part| self.is_from_hasattr(part)),
            _ => false,
        }
    }

    /// Whether another class can inherit from `class`, which is in this file. None can from one with
    /// `@final`, or from an enum with members.
    fn can_have_subclass(&self, class: Definition<'db>) -> bool {
        let db = self.model.db();
        let has_members = class.kind(db).as_class().is_some_and(|node| {
            matches!(
                node.node(&self.module).inferred_type(&self.model),
                Some(Type::ClassLiteral(class)) if class.has_known_enum_members(db)
            )
        });
        !has_members && !is_final(db, class)
    }

    /// The class whose method holds this code.
    fn class_around(&self, inside: &Expr) -> Option<Definition<'db>> {
        let db = self.model.db();
        let index = semantic_index(db, self.model.program_file());
        index
            .ancestor_scopes(index.try_expression_scope_id(inside)?)
            .find_map(|(_, scope)| scope.node().as_class())
            .map(|class| index.expect_single_definition(db, class))
    }

    /// The class that `held`, the type of a `self`, stands for in the code around `inside`.
    fn class_of_self(&self, inside: &Expr, held: Type<'db>) -> Option<Definition<'db>> {
        let db = self.model.db();
        let index = semantic_index(db, self.model.program_file());
        let module = &self.module;
        // ty shows which method it belongs to, as in `Self@save`. A class in a method can use the
        // `self` of that method, so the nearest class is not always the right one.
        let shown = held
            .display(db, &self.model.program_environment())
            .to_string();
        let method = shown.rsplit('@').next();
        let name = first_name(inside);
        let mut found = None;
        let mut function = None;
        for (id, scope) in index.ancestor_scopes(index.try_expression_scope_id(inside)?) {
            if let Some(node) = scope.node().as_function() {
                function = Some((id, node.node(module).name.as_str()));
            } else if let Some(class) = scope.node().as_class()
                && let Some((id, called)) = function.take()
                && Some(called) == method
            {
                let table = index.place_table(id);
                // Both methods can have the same name, such as `__init__`.
                let binds = name.is_none_or(|name| {
                    let symbol = table.symbol_id(name.id.as_str());
                    symbol.is_some_and(|symbol| table.symbol(symbol).is_bound())
                });
                if binds {
                    return Some(index.expect_single_definition(db, class));
                }
                found = found.or(Some(class));
            }
        }
        if let Some(class) = found {
            return Some(index.expect_single_definition(db, class));
        }
        self.class_around(inside)
    }

    /// What `name` may refer to, going by where the file binds it.
    pub(crate) fn bindings(&self, name: &ExprName) -> Bindings {
        let db = self.model.db();
        let index = semantic_index(db, self.model.program_file());
        let Some(start) = self.model.scope(AnyNodeRef::ExprName(name)) else {
            return Bindings::Unknown;
        };
        let mut imports = Vec::new();
        let mut others = Vec::new();
        let mut in_functions = false;
        let mut only_modules = true;
        let mut only_global = false;
        for (id, scope) in index.visible_ancestor_scopes(start) {
            let table = index.place_table(id);
            let Some(symbol) = table.symbol_id(name.id.as_str()) else {
                continue;
            };
            if only_global && !id.is_global() {
                continue;
            }
            let uses = index.use_def_map(db, id);
            let found: Vec<Definition> = uses
                .reachable_symbol_bindings(symbol)
                .filter_map(|binding| binding.binding.definition())
                .chain(
                    uses.reachable_symbol_declarations(symbol)
                        .filter_map(|declaration| declaration.declaration.definition()),
                )
                .collect();
            for definition in &found {
                let kind = definition.kind(db);
                only_modules &= matches!(kind, DefinitionKind::Import(_));
                if matches!(kind, DefinitionKind::NestedBindings(_)) {
                    in_functions = true;
                } else if kind.is_import() {
                    imports.push(kind.target_range(&self.module));
                } else if kind.is_user_visible() {
                    others.push(kind.target_range(&self.module));
                }
            }
            let place = table.symbol(symbol);
            only_global |= place.is_global();
            // Until a class binds a name, code in its body gets the one from outside.
            let is_final =
                !place.is_global() && !place.is_nonlocal() && scope.kind() != ScopeKind::Class;
            if !found.is_empty() && is_final {
                return Bindings::Known {
                    imports,
                    others,
                    in_functions,
                    at_top_level: id.is_global(),
                    only_modules,
                };
            }
        }
        // Nothing binds it, such as in code that never runs.
        if imports.is_empty() && others.is_empty() {
            return Bindings::Unknown;
        }
        // Only the body of a class does. Before that, the name comes from outside the class.
        Bindings::Known {
            imports,
            others,
            in_functions,
            at_top_level: true,
            only_modules,
        }
    }

    /// The definitions that may give `name` its value where it is read. `None` when that is not
    /// certain, or when there is only one.
    fn reaching(&self, name: &ExprName, read: Read) -> Option<Vec<Definition<'db>>> {
        let db = self.model.db();
        let index = semantic_index(db, self.model.program_file());
        let start = self.model.scope(AnyNodeRef::ExprName(name))?;
        let (scope, id) = index
            .visible_ancestor_scopes(start)
            .find_map(|(scope, _)| {
                let table = index.place_table(scope);
                let id = table.symbol_id(name.id.as_str())?;
                let symbol = table.symbol(id);
                let is_named =
                    symbol.is_bound() || symbol.is_declared() || symbol.has_scope_declaration();
                is_named.then_some((scope, id))
            })?;
        let symbol = index.place_table(scope).symbol(id);
        // Any function may assign to the name of another scope, at any time.
        if symbol.has_scope_declaration() {
            return None;
        }
        let all = self.bound(index, scope, id)?;
        let uses = index.use_def_map(db, scope);
        // A generator runs when something asks it for a value.
        let is_generator = index
            .ancestor_scopes(start)
            .take_while(|(ancestor, _)| *ancestor != scope)
            .any(|(_, inner)| matches!(inner.node(), NodeWithScopeKind::GeneratorExpression(_)));
        let mut here = None;
        if read == Read::Here && !is_generator {
            if start == scope {
                here = index
                    .try_expression_use_id(name.into())
                    .and_then(|at| certain_definitions(db, uses.bindings_at_use(at)));
            } else if let EnclosingSnapshotResult::FoundBindings(bindings) =
                index.enclosing_snapshot(db, scope, symbol.into(), start)
            {
                here = certain_definitions(db, bindings);
            }
        }
        // ty takes `TYPE_CHECKING` for true and leaves out the other branch, which is the one that
        // runs.
        let place = |definition: &Definition<'db>| definition.kind(db).target_range(&self.module);
        let before = &all[..all.partition_point(|bound| bound.range.start() < name.start())];
        let here = here.filter(|found| {
            let last = found.iter().map(|found| place(found).start()).max();
            let since = before.partition_point(|bound| Some(bound.range.start()) <= last);
            !found
                .iter()
                .any(|found| index.is_in_type_checking_block(scope, place(found)))
                && before[since..].iter().all(|other| {
                    // The value of an assignment is worked out before the name gets it.
                    let value = assigned_value(db, other.definition, &self.module);
                    value.is_some_and(|value| value.range().contains(name.start()))
                })
                && !all.iter().any(|bound| bound.is_left_out)
                && !self
                    .blocks()
                    .last
                    .iter()
                    .any(|block| block.contains(name.start()))
        });
        let found = here.or_else(|| {
            // What replaces it for sure, and runs before `name` is read.
            let since = before.iter().rposition(|bound| {
                bound.sure.is_some_and(|stmt| {
                    stmt.end() <= name.start()
                        || stmt.contains(name.start())
                            && self.runs_after(index, bound.definition.kind(db), start, read)
                })
            })?;
            let since = all[since..].iter().map(|bound| bound.definition);
            let since: Vec<_> = since.take(MOST_DEFINITIONS + 1).collect();
            (since.len() <= MOST_DEFINITIONS).then_some(since)
        })?;
        let first = found.iter().map(|found| place(found).start()).min();
        let has_star =
            scope.is_global() && first.is_some_and(|first| self.blocks().has_star_after(first));
        (!has_star).then_some(found)
    }

    /// Every place that binds a name in a scope, in the order of the file. `None` if there is only
    /// one, or if a function may bind it, which can happen at any time.
    fn bound(
        &self,
        index: &SemanticIndex<'db>,
        scope: FileScopeId,
        id: ScopedSymbolId,
    ) -> AllBound<'db> {
        if let Some(known) = self.known.bound.borrow().get(&(scope, id)) {
            return known.clone();
        }
        let db = self.model.db();
        let uses = index.use_def_map(db, scope);
        // After `del`, the name means what it does outside the file.
        let is_kept = scope.is_global()
            && uses
                .end_of_scope_symbol_bindings(id)
                .all(|binding| binding.binding.definition().is_some());
        let mut all: Vec<Bound> = uses
            .reachable_symbol_bindings(id)
            .filter_map(|binding| binding.binding.definition())
            .map(|definition| {
                let range = definition.kind(db).target_range(&self.module);
                let sure = is_kept
                    .then(|| self.sure_statement(definition, range))
                    .flatten();
                let mut constraints = uses.reachability_constraints_for(range);
                Bound {
                    definition,
                    range,
                    sure,
                    is_left_out: constraints
                        .any(|it| it == ScopedReachabilityConstraintId::ALWAYS_FALSE),
                }
            })
            .collect();
        all.sort_by_key(|bound| bound.range.start());
        let is_from_function = |bound: &Bound<'db>| {
            matches!(bound.definition.kind(db), DefinitionKind::NestedBindings(_))
        };
        let found = (all.len() > 1 && !all.iter().any(is_from_function)).then(|| all.into());
        self.known
            .bound
            .borrow_mut()
            .insert((scope, id), found.clone());
        found
    }

    /// The statement of the module that a definition at `range` belongs to, if running the module
    /// surely binds the name. Not one inside an `if` or `try`, which may not run.
    fn sure_statement(&self, definition: Definition<'db>, range: TextRange) -> Option<TextRange> {
        let body = &self.module.syntax().body;
        let stmt = body.get(body.partition_point(|stmt| stmt.end() <= range.start()))?;
        let is_sure = match definition.kind(self.model.db()) {
            DefinitionKind::Function(_) => stmt.is_function_def_stmt(),
            DefinitionKind::Class(_) => stmt.is_class_def_stmt(),
            DefinitionKind::Import(_) => stmt.is_import_stmt(),
            DefinitionKind::ImportFrom(_) => stmt.is_import_from_stmt(),
            DefinitionKind::Assignment(_) => stmt.is_assign_stmt(),
            DefinitionKind::AnnotatedAssignment(assignment) => {
                assignment.has_value() && stmt.is_ann_assign_stmt()
            }
            _ => false,
        };
        is_sure.then(|| stmt.range())
    }

    fn blocks(&self) -> &Blocks {
        self.known.blocks.get_or_init(|| Blocks::of(&self.module))
    }

    /// Whether code in the scope `start`, inside the function or class that `kind` defines, runs
    /// after that has its name.
    fn runs_after(
        &self,
        index: &SemanticIndex<'db>,
        kind: &DefinitionKind<'db>,
        start: FileScopeId,
        read: Read,
    ) -> bool {
        if read == Read::Quoted {
            return true;
        }
        let mut around: Vec<FileScopeId> = index.ancestor_scopes(start).map(|(id, _)| id).collect();
        // The module.
        around.pop();
        match kind {
            // A decorator may call it before that.
            DefinitionKind::Function(function) => {
                let own = NodeWithScopeRef::Function(function.node(&self.module));
                !function.has_decorators() && around.pop() == index.try_node_scope(own)
            }
            DefinitionKind::Class(class) => {
                let class = class.node(&self.module);
                let own = index.try_node_scope(NodeWithScopeRef::Class(class));
                if !class.decorator_list.is_empty() || own.is_none() || around.pop() != own {
                    return false;
                }
                let (Some(own), Some(method)) = (own, around.pop()) else {
                    return false;
                };
                // The body of a class can call its methods.
                let NodeWithScopeKind::Function(method) = index.scope(method).node() else {
                    return false;
                };
                let method = method.node(&self.module);
                // Other decorators may call it.
                let is_known = |decorator: &Decorator| {
                    let known = ["property", "classmethod", "staticmethod"];
                    let name = decorator.expression.as_name_expr();
                    name.is_some_and(|name| known.contains(&name.id.as_str()))
                };
                if !method.decorator_list.iter().all(is_known) {
                    return false;
                }
                let method = method.name.range();
                let uses = index.use_def_map(self.model.db(), own);
                !uses
                    .definitions_with_usage()
                    .any(|(_, definition, is_used)| {
                        let kind = definition.kind(self.model.db());
                        is_used && kind.target_range(&self.module) == method
                    })
            }
            _ => false,
        }
    }

    /// Whether something surely replaced what one of the `imports` gave to `name`, a name from a
    /// package that is not installed. `imports` are in the order of the file.
    pub(crate) fn is_replaced(&self, name: &ExprName, imports: &[TextRange], read: Read) -> bool {
        let db = self.model.db();
        let Some(reaching) = self.reaching(name, read) else {
            return false;
        };
        reaching.into_iter().all(|definition| {
            let at = definition.kind(db).target_range(&self.module).start();
            imports.binary_search_by_key(&at, Ranged::start).is_err()
                && gives_new_object(db, definition, &|_| false, &mut HashSet::new())
        })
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
            known: self.known.clone(),
            any_version: OnceCell::new(),
        };
        Some((inside, file))
    }

    /// Whether ty may know less about `object` than it could, only because the code is for another version of
    /// Python.
    pub(crate) fn may_be_for_another_version(&self, object: &Expr) -> bool {
        // In a function inside such code, ty gives types. They may lack what comes from around the function.
        let is_in_doubt = self.is_on_condition(object, 1)
            || self.is_on_condition(object, 0) && self.is_unreachable(object);
        let names_version = || {
            let known = &self.known.names_version;
            *known.get_or_init(|| self.source.contains("version_info"))
        };
        // The condition may also be a constant from another file.
        is_in_doubt
            && self
                .never_runs(object)
                .is_some_and(|why| why == UnreachableKind::CurrentAnalysis || names_version())
            && !self.asks_for_type_checking(object)
    }

    /// Whether a condition that `object` is behind names `TYPE_CHECKING`, which is true for ty and false when the
    /// code runs. Below the `else` of `if TYPE_CHECKING and sys.version_info >= (3, 11):` is code for this
    /// Python too, although without the version ty no longer says that it never runs.
    fn asks_for_type_checking(&self, object: &Expr) -> bool {
        const NAME: &str = "TYPE_CHECKING";
        let names_it = |test: &Expr| self.source[test.range()].contains(NAME);
        self.source.contains(NAME)
            && covering_node(self.module.syntax().into(), object.range())
                .ancestors()
                .any(|around| match around {
                    AnyNodeRef::StmtIf(choice) => {
                        let clauses = &choice.elif_else_clauses;
                        let others = clauses.iter().filter_map(|clause| clause.test.as_ref());
                        std::iter::once(&*choice.test)
                            .chain(others)
                            .take_while(|test| test.start() < object.start())
                            .any(names_it)
                    }
                    AnyNodeRef::ExprIf(choice) => names_it(&choice.test),
                    AnyNodeRef::ExprBoolOp(tests) => tests.values.iter().any(names_it),
                    _ => false,
                })
    }

    /// Why ty says that the code around `object` never runs, if it does, also when that code is around the
    /// function that `object` is in.
    fn never_runs(&self, object: &Expr) -> Option<UnreachableKind> {
        let ranges = unreachable_ranges(self.model.db(), self.model.program_file());
        let next = ranges.partition_point(|dead| dead.range.end() <= object.start());
        let dead = ranges.get(next)?;
        dead.range
            .contains_range(object.range())
            .then_some(dead.kind)
    }

    /// Whether a condition, or a call before it that may not return, decides if `object` is read, or, after
    /// `skipped` functions and classes around it, if the next ones are defined. Says so without working out
    /// the condition, which is slow.
    fn is_on_condition(&self, object: &Expr, skipped: usize) -> bool {
        let db = self.model.db();
        let index = semantic_index(db, self.model.program_file());
        let Some(own) = index.try_expression_scope_id(object) else {
            return true;
        };
        index.ancestor_scopes(own).skip(skipped).any(|(scope, _)| {
            index
                .use_def_map(db, scope)
                .reachability_constraints_for(object.range())
                .any(|it| it != ScopedReachabilityConstraintId::ALWAYS_TRUE)
        })
    }

    /// What the brackets after an expression hold.
    pub(crate) fn brackets(&self, expr: &Expr) -> Brackets {
        match expr.inferred_type(&self.model) {
            Some(Type::SpecialForm(SpecialFormType::Annotated)) => Brackets::TypeThenValues,
            // An instance is a dictionary, for example.
            Some(Type::SpecialForm(SpecialFormType::Literal) | Type::NominalInstance(_)) => {
                Brackets::Values
            }
            // `Color["RED"]` is a member of an enum.
            Some(Type::ClassLiteral(_))
                if self.has_attribute(expr, "__members__") == Some(true) =>
            {
                Brackets::Values
            }
            Some(Type::SpecialForm(_) | Type::ClassLiteral(_)) => Brackets::Types,
            _ => Brackets::Unknown,
        }
    }

    /// The type of a name, or of an attribute of a module in the standard library, if everything in
    /// the file that gives the name something, in any scope, gives it this type. Asks ty only about the
    /// imports and classes that give the name, because asking for the type of an expression works out all
    /// others around it. `None` means that ty has to tell.
    fn type_by_name(&self, expr: &Expr) -> Option<Type<'db>> {
        // After `isinstance(name, list)`, it is a list too.
        if self.may_be_narrowed(expr) {
            return None;
        }
        let name = match expr {
            Expr::Name(name) => &name.id,
            Expr::Attribute(attribute) => {
                let module = self.type_by_name(&attribute.value)?;
                return self.standard_member(module, &attribute.attr.id);
            }
            _ => return None,
        };
        let builtin = || {
            let module = self.model.resolve_module_type(Some("builtins"), 0)?;
            self.standard_member(module, name)
        };
        let named = self.known.named.get_or_init(|| self.all_named());
        let Some(named) = named.get(name) else {
            // A project can add names of its own to the builtins, in `__builtins__.pyi`.
            let own = self.model.resolve_module(Some("__builtins__"), 0);
            return own.is_none().then(builtin).flatten();
        };
        *named.held.get_or_init(|| {
            let mut types = named.by.iter().map(|&by| self.type_from(by));
            let first = types.next()??;
            // Before the file binds a name of the builtins, or after `del`, it is still theirs.
            (types.all(|other| other == Some(first)) && builtin().is_none()).then_some(first)
        })
    }

    /// Whether `expr` is not a name, or starts with one that a function around it gives a value.
    pub(crate) fn is_of_function(&self, expr: &Expr) -> bool {
        let mut first = expr;
        while let Expr::Attribute(attribute) = first {
            first = &attribute.value;
        }
        let Expr::Name(name) = first else {
            return true;
        };
        let index = semantic_index(self.model.db(), self.model.program_file());
        let Some(start) = self.model.scope(first.into()) else {
            return true;
        };
        let mut scopes = index.visible_ancestor_scopes(start);
        scopes
            .find(|&(id, _)| {
                let symbol = index.place_table(id).symbol_by_name(&name.id);
                symbol.is_some_and(Symbol::is_bound)
            })
            .is_some_and(|(_, scope)| scope.kind().is_function_like())
    }

    fn may_be_narrowed(&self, expr: &Expr) -> bool {
        let index = semantic_index(self.model.db(), self.model.program_file());
        let start = self.model.scope(expr.into());
        let (Some(read), Some(start)) = (PlaceExpr::try_from_expr(expr), start) else {
            return true;
        };
        index.visible_ancestor_scopes(start).any(|(scope, _)| {
            let id = index.place_table(scope).place_id(&read);
            id.is_some_and(|id| index.use_def_map(self.model.db(), scope).may_narrow(id))
        })
    }

    /// Everything that gives a name something, in any scope of the file. `shop.price = 3` counts for
    /// `shop`.
    fn all_named(&self) -> HashMap<Name, Named<'db>> {
        let db = self.model.db();
        let index = semantic_index(db, self.model.program_file());
        let mut named: HashMap<Name, Named> = HashMap::new();
        for scope in index.scope_ids() {
            let scope = scope.file_scope_id(db);
            let table = index.place_table(scope);
            for (_, definition, _) in index.use_def_map(db, scope).definitions_with_usage() {
                let name = match definition.place(db) {
                    ScopedPlaceId::Symbol(id) => table.symbol(id).name().clone(),
                    place @ ScopedPlaceId::Member(_) => {
                        let member = table.place(place).to_string();
                        Name::new(member.split(['.', '[']).next().unwrap_or_default())
                    }
                };
                named.entry(name).or_default().by.push(definition);
            }
        }
        named
    }

    /// The type that an import or a class gives its name.
    fn type_from(&self, definition: Definition<'db>) -> Option<Type<'db>> {
        definition.place(self.model.db()).as_symbol()?;
        match definition.kind(self.model.db()) {
            DefinitionKind::Import(import) => import.alias(&self.module).inferred_type(&self.model),
            DefinitionKind::ImportFrom(import) => {
                import.alias(&self.module).inferred_type(&self.model)
            }
            DefinitionKind::Class(class) => class.node(&self.module).inferred_type(&self.model),
            _ => None,
        }
    }

    /// The type of `name` in a module of the standard library. Not for others: this works out the
    /// types of all that is in the module.
    fn standard_member(&self, module: Type<'db>, name: &Name) -> Option<Type<'db>> {
        let db = self.model.db();
        let environment = self.model.program_environment();
        if !matches!(module, Type::ModuleLiteral(_)) {
            return None;
        }
        let mut known = self.known.members.borrow_mut();
        let members = known.entry(module).or_insert_with(|| {
            let Some(TypeDefinition::Module(found)) = module.definition(db, &environment) else {
                return HashMap::new();
            };
            let file = found.file(db).map(|file| db.program_file(file));
            if file.is_none_or(|file| standard_module(db, file).is_none()) {
                return HashMap::new();
            }
            all_members(db, &environment, module)
                .into_iter()
                .map(|member| (member.name, member.ty))
                .collect()
        });
        members.get(name).copied()
    }

    /// The type of an expression, unless ty knows nothing about it.
    fn known_type(&self, expr: &Expr) -> Option<Type<'db>> {
        expr.inferred_type(&self.model)
            .filter(|found| !matches!(found, Type::Dynamic(_)))
    }
}

/// Whether every Python from `oldest` on has a module, or a name in it. See [`standard_library`].
pub(crate) fn always_in_standard_library(
    module: &str,
    name: Option<&str>,
    oldest: PythonVersion,
) -> bool {
    let read = |path: &str| ty_vendored::file_system().read_to_string(path).ok();
    standard_library::always_has(&read, module, name, oldest)
}

/// Answers questions about types, without naming ty's own types.
pub(crate) trait FileTypeSource {
    fn type_name(&self, expr: &Expr) -> Option<String>;
    /// Whether an expression may be something that has no known type.
    fn is_unknown(&self, expr: &Expr) -> bool;
    /// Whether the value is a class, and not an object of one.
    fn is_class(&self, expr: &Expr) -> bool;
    /// Whether ty decided that this code never runs, and so gives it no type.
    fn is_unreachable(&self, expr: &Expr) -> bool;
    fn has_attribute(&self, expr: &Expr, name: &str) -> Option<bool>;
    /// The full names of what a name or attribute refers to, where it is defined.
    fn full_names(&self, expr: &Expr) -> Vec<String>;
    /// Where this file defines what a name or attribute refers to, with `None` for another file.
    fn defined_at(&self, expr: &Expr) -> Vec<Option<TextRange>>;
    /// See [`crate::FileContext::imported_files`].
    fn imported_files(&self, import: &Stmt) -> Vec<ImportedFiles>;
}

/// The files that a part of an import statement runs.
pub(crate) struct ImportedFiles {
    pub range: TextRange,
    pub files: Vec<PathBuf>,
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
        let db = self.model.db();
        expr.inferred_type(&self.model).is_none_or(|found| {
            may_be_dynamic(db, found)
                || self
                    .in_variables(found)
                    .into_iter()
                    .any(|part| may_be_dynamic(db, part.held))
        })
    }

    fn is_class(&self, expr: &Expr) -> bool {
        expr.inferred_type(&self.model).is_some_and(is_class)
    }

    fn is_unreachable(&self, expr: &Expr) -> bool {
        matches!(expr.inferred_type(&self.model), Some(Type::Never))
    }

    fn has_attribute(&self, expr: &Expr, name: &str) -> Option<bool> {
        let held = self.known_type(expr)?;
        // ty looks attributes up from code, so ask about `expr.name` as if it were written.
        let question = attribute_of(expr, name);
        if !definitions_for_attribute(&self.model, &question).is_empty() {
            return Some(true);
        }
        let on_variable = !self.in_variables(held).is_empty()
            && static_member_type_for_attribute(&self.model, &question)
                .is_some_and(|member| !may_be_unknown(self.model.db(), member));
        Some(on_variable)
    }

    fn full_names(&self, expr: &Expr) -> Vec<String> {
        full_names(&self.model, expr)
    }

    fn defined_at(&self, expr: &Expr) -> Vec<Option<TextRange>> {
        let db = self.model.db();
        definitions(&self.model, expr)
            .iter()
            .filter_map(|found| {
                let definition = found.definition();
                let Some(definition) = definition.filter(|it| it.file(db) == self.model.file())
                else {
                    return Some(None);
                };
                let module = parsed_module(db, definition.python_file(db)).load(db);
                // `name: int` alone gives it no value.
                if let DefinitionKind::AnnotatedAssignment(assign) = definition.kind(db)
                    && !assign.has_value()
                {
                    return None;
                }
                Some(Some(definition.full_range(db, &module).range()))
            })
            .collect()
    }

    fn imported_files(&self, import: &Stmt) -> Vec<ImportedFiles> {
        let mut found = Vec::new();
        match import {
            Stmt::Import(import) => {
                for alias in &import.names {
                    let name = alias.name.as_str();
                    let mut files = Vec::from_iter(self.code_of(name));
                    files.extend(self.packages_around(name));
                    found.push((alias.range(), files));
                }
            }
            Stmt::ImportFrom(import) => {
                let db = self.model.db();
                let from = self.model.program_file().as_importing_file(db);
                // Python runs the packages around a module that is not there, too.
                let Ok(module) = ModuleName::from_import_statement(db, from, import) else {
                    return Vec::new();
                };
                let module = module.as_str();
                let code = self.code_of(module);
                let mut needs_module = false;
                for alias in &import.names {
                    let name = alias.name.as_str();
                    let submodule = (name != "*")
                        .then(|| self.code_of(&format!("{module}.{name}")))
                        .flatten();
                    if submodule.is_some() {
                        found.push((alias.range(), Vec::from_iter(submodule)));
                    } else {
                        needs_module |= code.is_some_and(|code| self.may_have(code, name));
                    }
                }
                // That is the package around the submodules, unless it is one of what they ask for.
                let around = code.filter(|_| !needs_module && !self.is_inside(module));
                let around: Vec<File> = around
                    .into_iter()
                    .chain(self.packages_around(module))
                    .collect();
                if let Some(code) = code.filter(|_| needs_module) {
                    found.insert(0, (import.range(), vec![code]));
                }
                match found.first_mut() {
                    Some((_, files)) => files.extend(around),
                    None => found.push((import.range(), around)),
                }
            }
            _ => {}
        }
        let db = self.model.db();
        let path = |file: File| Some(file.path(db).as_system_path()?.as_std_path().to_path_buf());
        let found = found.into_iter().map(|(range, files)| ImportedFiles {
            range,
            files: files.into_iter().filter_map(path).collect(),
        });
        found.filter(|part| !part.files.is_empty()).collect()
    }
}

impl OpenFile<'_> {
    /// The file that runs when a module is imported. A stub never does, so that is the module beside it.
    fn code_of(&self, module: &str) -> Option<File> {
        let db = self.model.db();
        let file = self.model.resolve_module(Some(module), 0)?.file(db)?;
        // `None` for ty's own stubs of the standard library.
        if file.path(db).as_system_path()?.extension() != Some("pyi") {
            return Some(file);
        }
        let from = self.model.program_file().as_importing_file(db);
        resolve_real_module(db, from, &ModuleName::new(module)?)?.file(db)
    }

    /// The `__init__.py` of each package around a module, which Python runs first. Those around this file
    /// too are left out, because they have started already.
    fn packages_around(&self, module: &str) -> Vec<File> {
        let ends = module.match_indices('.').map(|(end, _)| &module[..end]);
        ends.filter(|package| !self.is_inside(package))
            .filter_map(|package| self.code_of(package))
            .collect()
    }

    /// Whether this file is in the folder of a package.
    fn is_inside(&self, package: &str) -> bool {
        let db = self.model.db();
        let folder_of = |file: File| Some(file.path(db).as_system_path()?.parent()?.to_path_buf());
        let folder = self.code_of(package).and_then(folder_of);
        folder.is_some_and(|folder| {
            folder_of(self.model.file()).is_some_and(|here| here.starts_with(&folder))
        })
    }

    /// Whether a module may have `name`. In an `__init__.py` that says nothing about the name, it is
    /// a submodule that was not found, such as one that is compiled or made by a script.
    fn may_have(&self, module: File, name: &str) -> bool {
        let db = self.model.db();
        let is_package = module
            .path(db)
            .as_system_path()
            .and_then(SystemPath::file_stem);
        if is_package != Some("__init__") || name == "*" {
            return true;
        }
        let file = db.program_file(module);
        let index = semantic_index(db, file);
        let table = index.place_table(FileScopeId::global());
        [name, "__getattr__"].iter().any(|name| {
            let Some(symbol) = table.symbol_id(name) else {
                return false;
            };
            let bindings = index
                .use_def_map(db, FileScopeId::global())
                .reachable_symbol_bindings(symbol);
            bindings
                .filter_map(|binding| binding.binding.definition())
                // `from .a import b` gives the package an `a`, which is that submodule.
                .any(|it| !matches!(it.kind(db), DefinitionKind::ImportFromSubmodule(_)))
        })
    }
}

/// `expr.name`, which is not in the code.
pub(crate) fn attribute_of(expr: &Expr, name: &str) -> ExprAttribute {
    let value = match expr {
        // ty knows the expression by its number. Copying each part of `a + b + c + ...` with all that is
        // before it would take time that grows with the square of the length.
        Expr::BinOp(binary) => Expr::BinOp(ExprBinOp {
            node_index: binary.node_index.clone(),
            range: binary.range,
            left: Box::new(Expr::NoneLiteral(ExprNoneLiteral::default())),
            op: binary.op,
            right: Box::new(Expr::NoneLiteral(ExprNoneLiteral::default())),
        }),
        _ => expr.clone(),
    };
    ExprAttribute {
        node_index: AtomicNodeIndex::NONE,
        range: expr.range(),
        value: Box::new(value),
        attr: Identifier::new(name, expr.range()),
        ctx: ExprContext::Load,
    }
}

/// The name that an expression starts with, such as `self` for `self.parts[0]`.
pub(crate) fn first_name(expr: &Expr) -> Option<&ExprName> {
    match expr {
        Expr::Name(name) => Some(name),
        Expr::Attribute(attribute) => first_name(&attribute.value),
        Expr::Subscript(subscript) => first_name(&subscript.value),
        Expr::Call(call) => first_name(&call.func),
        _ => None,
    }
}

/// `if thing:` turns an unknown `thing` into an intersection, and a default of `None` into a
/// union. Part of each is still unknown. So is a type that depends on itself, as in
/// `total = total.add(1)` in a loop.
fn may_be_dynamic<'db>(db: &'db dyn SemanticDb, found: Type<'db>) -> bool {
    match found {
        Type::Dynamic(_) | Type::Divergent(_) => true,
        Type::TypeAlias(alias) => may_be_dynamic(db, alias.value_type(db)),
        Type::Union(union) => union
            .elements(db)
            .iter()
            .any(|&part| may_be_dynamic(db, part)),
        Type::Intersection(both) => both.iter_positive(db).any(|part| may_be_dynamic(db, part)),
        _ => false,
    }
}

/// The value that an assignment gives to a name. `None` for other definitions, and for a value that
/// is taken apart.
fn assigned_value<'a, 'db>(
    db: &'db dyn SemanticDb,
    definition: Definition<'db>,
    module: &'a ParsedModuleRef,
) -> Option<&'a Expr> {
    let kind = definition.kind(db);
    if let DefinitionKind::Assignment(assignment) = kind
        && assignment.unpack().is_some()
    {
        return None;
    }
    kind.value(module)
}

/// Whether a definition surely gives a name something of its own, which is not what `is_target` looks
/// for: a function or class that is written there without a decorator, a literal, or an import of
/// only those. Everything else may give back the target, such as a call.
fn gives_new_object<'db>(
    db: &'db dyn SemanticDb,
    definition: Definition<'db>,
    is_target: &dyn Fn(Definition<'db>) -> bool,
    seen: &mut HashSet<Definition<'db>>,
) -> bool {
    if is_target(definition) || !seen.insert(definition) {
        return false;
    }
    let module = parsed_module(db, definition.python_file(db)).load(db);
    let import = match definition.kind(db) {
        DefinitionKind::Function(function) => return !function.has_decorators(),
        DefinitionKind::Class(class) => return class.node(&module).decorator_list.is_empty(),
        DefinitionKind::Assignment(_) | DefinitionKind::AnnotatedAssignment(_) => {
            return assigned_value(db, definition, &module).is_some_and(Expr::is_literal_expr);
        }
        DefinitionKind::ImportFrom(import) => import,
        _ => return false,
    };
    let from = import.import(&module);
    let model = SemanticModel::new(db, definition.program_file(db));
    let Some(file) = model
        .resolve_module(from.module.as_deref(), from.level)
        .and_then(|module| module.file(db))
    else {
        return false;
    };
    let file = db.program_file(file);
    let index = semantic_index(db, file);
    let scope = FileScopeId::global();
    let name = import.alias(&module).name.as_str();
    let Some(symbol) = index.place_table(scope).symbol_id(name) else {
        return false;
    };
    let found: Vec<Definition> = index
        .use_def_map(db, scope)
        .reachable_symbol_bindings(symbol)
        .filter_map(|binding| binding.binding.definition())
        .collect();
    let module = parsed_module(db, file.python_file(db)).load(db);
    let mut places = found
        .iter()
        .map(|found| found.kind(db).target_range(&module).start());
    let Some(first) = places.next().map(|first| places.fold(first, Ord::min)) else {
        return false;
    };
    let blocks = Blocks::of(&module);
    !blocks.has_star_after(first)
        && found
            .into_iter()
            .all(|found| gives_new_object(db, found, is_target, seen))
}

/// The definitions in `bindings`, or `None` if the name may also come from somewhere else.
fn certain_definitions<'db>(
    db: &'db dyn SemanticDb,
    bindings: BindingWithConstraintsIterator<'_, 'db>,
) -> Option<Vec<Definition<'db>>> {
    let found: Option<Vec<Definition>> = bindings
        .take(MOST_DEFINITIONS + 1)
        .map(|binding| {
            // ty does not follow what happens in `if False:`.
            let runs =
                binding.reachability_constraint != ScopedReachabilityConstraintId::ALWAYS_FALSE;
            binding.binding.definition().filter(|_| runs)
        })
        .collect();
    // Another round of a loop may have bound it.
    found.filter(|found| {
        if found.len() > MOST_DEFINITIONS {
            return false;
        }
        let mut kinds = found.iter().map(|definition| definition.kind(db));
        !found.is_empty() && kinds.all(DefinitionKind::is_user_visible)
    })
}

fn definitions<'db>(model: &SemanticModel<'db>, expr: &Expr) -> Vec<ResolvedDefinition<'db>> {
    match expr {
        Expr::Name(name) => definitions_of_name(model, name),
        Expr::Attribute(attribute) => definitions_for_attribute(model, attribute),
        _ => Vec::new(),
    }
}

fn full_names(model: &SemanticModel, expr: &Expr) -> Vec<String> {
    let db = model.db();
    definitions(model, expr)
        .iter()
        .filter_map(ResolvedDefinition::definition)
        .filter_map(|definition| {
            let module = file_to_module(db, definition.program_file(db).resolver_file(db))?;
            Some(format!("{}.{}", module.name(db), definition.name(db)?))
        })
        .collect()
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

/// Whether these are defined where one definition can stand for a [`Twin`] each. What
/// `_collections_abc` defines itself, such as `Buffer`, is one object everywhere.
fn may_have_twin<'db>(db: &'db dyn SemanticDb, found: &[ResolvedDefinition<'db>]) -> bool {
    found
        .iter()
        .filter_map(ResolvedDefinition::definition)
        .filter_map(|definition| standard_module(db, definition.program_file(db)))
        .any(|module| ["typing", "re", "contextlib"].contains(&module))
}

/// The name of the module in ty's copy of the type stubs that this file holds.
fn standard_module<'db>(db: &'db dyn SemanticDb, file: ProgramFile<'db>) -> Option<&'db str> {
    if !file.file(db).path(db).is_vendored_path() {
        return None;
    }
    let module = file_to_module(db, file.resolver_file(db))?;
    Some(module.name(db).as_str())
}

/// Which one of the two a module of the standard library has.
fn twin_in<'db>(db: &'db dyn SemanticDb, file: ProgramFile<'db>) -> Option<Twin> {
    match standard_module(db, file)? {
        "typing" | "typing_extensions" => Some(Twin::InTyping),
        "collections.abc" | "_collections_abc" | "re" | "contextlib" => Some(Twin::Original),
        _ => None,
    }
}

/// Which of the two `expr` may be, going by the imports that lead to it. Empty when they don't tell.
fn twins_of(model: &SemanticModel, expr: &Expr) -> Vec<Twin> {
    match expr {
        Expr::Name(name) => twins_of_name(model, name, name.into()),
        Expr::Attribute(attribute) => twins_of_attribute(model, attribute),
        _ => Vec::new(),
    }
}

/// `at` is where to look the name up from.
fn twins_of_name(model: &SemanticModel, name: &ExprName, at: AnyNodeRef) -> Vec<Twin> {
    let mut search = TwinSearch::new(model.db());
    search.add_name(model, name, at);
    search.found
}

fn twins_of_attribute(model: &SemanticModel, attribute: &ExprAttribute) -> Vec<Twin> {
    let mut search = TwinSearch::new(model.db());
    search.add_attribute(model, attribute);
    search.found
}

/// Follows imports one at a time, up to the first module that says which [`Twin`] it is. ty follows
/// them to the definition, which both share.
struct TwinSearch<'db> {
    db: &'db dyn SemanticDb,
    found: Vec<Twin>,
    seen: HashSet<Definition<'db>>,
}

impl<'db> TwinSearch<'db> {
    fn new(db: &'db dyn SemanticDb) -> Self {
        Self {
            db,
            found: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn add_name(&mut self, model: &SemanticModel<'db>, name: &ExprName, at: AnyNodeRef) {
        let file = model.program_file();
        let index = semantic_index(self.db, file);
        let scope = model.scope(at).and_then(|scope| {
            index
                .visible_ancestor_scopes(scope)
                .map(|(id, _)| id)
                .find(|&id| {
                    let table = index.place_table(id);
                    let symbol = table.symbol_id(name.id.as_str());
                    symbol.is_some_and(|symbol| table.symbol(symbol).is_bound())
                })
        });
        if let Some(scope) = scope {
            self.add_symbol(file, scope, &name.id);
        }
    }

    fn add_attribute(&mut self, model: &SemanticModel<'db>, attribute: &ExprAttribute) {
        let Some(held @ Type::ModuleLiteral(_)) = attribute.value.inferred_type(model) else {
            return;
        };
        if let Some(TypeDefinition::Module(module)) =
            held.definition(self.db, &model.program_environment())
            && let Some(file) = module.file(self.db)
        {
            self.add_from_module(self.db.program_file(file), &attribute.attr.id);
        }
    }

    fn add_from_module(&mut self, file: ProgramFile<'db>, name: &Name) {
        match twin_in(self.db, file) {
            Some(twin) => self.found.push(twin),
            None => self.add_symbol(file, FileScopeId::global(), name),
        }
    }

    /// Adds everything that `name` is bound to in a scope.
    fn add_symbol(&mut self, file: ProgramFile<'db>, scope: FileScopeId, name: &Name) {
        let db = self.db;
        let index = semantic_index(db, file);
        let Some(symbol) = index.place_table(scope).symbol_id(name.as_str()) else {
            return;
        };
        let bindings = index
            .use_def_map(db, scope)
            .reachable_symbol_bindings(symbol);
        let definitions = bindings.filter_map(|binding| binding.binding.definition());
        self.add_definitions(file, name, definitions);
    }

    /// Adds everything that these definitions in one file give to `name`.
    fn add_definitions(
        &mut self,
        file: ProgramFile<'db>,
        name: &Name,
        definitions: impl IntoIterator<Item = Definition<'db>>,
    ) {
        let db = self.db;
        let model = SemanticModel::new(db, file);
        let parsed = parsed_module(db, file.python_file(db)).load(db);
        for definition in definitions {
            if !self.seen.insert(definition) {
                continue;
            }
            let kind = definition.kind(db);
            let (import, name) = match kind {
                DefinitionKind::ImportFrom(import) => {
                    (import.import(&parsed), &import.alias(&parsed).name.id)
                }
                DefinitionKind::StarImport(import) => (import.import(&parsed), name),
                _ => {
                    // As in `Mapping = collections.abc.Mapping`.
                    match kind.value(&parsed) {
                        Some(Expr::Name(name)) => self.add_name(&model, name, name.into()),
                        Some(Expr::Attribute(attribute)) => self.add_attribute(&model, attribute),
                        _ => {}
                    }
                    continue;
                }
            };
            let module = model.resolve_module(import.module.as_deref(), import.level);
            if let Some(file) = module.and_then(|module| module.file(db)) {
                self.add_from_module(db.program_file(file), name);
            }
        }
    }
}

/// The class that a type stands for.
fn class_of<'db>(model: &SemanticModel<'db>, held: Type<'db>) -> Option<Definition<'db>> {
    is_class(held)
        .then(|| class_definition(model, held))
        .flatten()
}

/// How many names in a row are followed to what they were given.
const MOST_STEPS: usize = 5;

/// Adds the classes that an expression after `except` stands for, also through a name such as
/// `ERRORS = (OSError, ValueError)`.
fn add_classes_in<'db>(
    model: &SemanticModel<'db>,
    expr: &Expr,
    steps: usize,
    classes: &mut Vec<Definition<'db>>,
) {
    let mut add = |expr: &Expr| add_classes_in(model, expr, steps, classes);
    match expr {
        Expr::Tuple(each) => return each.iter().for_each(add),
        Expr::Starred(more) => return add(&more.value),
        // `ERRORS + (KeyError,)`
        Expr::BinOp(joined) if joined.op == Operator::Add => {
            add(&joined.left);
            return add(&joined.right);
        }
        _ => {}
    }
    let db = model.db();
    let known = classes.len();
    add_classes_of(db, &definitions(model, expr), steps, classes);
    // Last, because this is slow in a long function: ty then works out the types of all of it.
    if classes.len() == known {
        let parts = match expr.inferred_type(model) {
            Some(Type::Union(union)) => union.elements(db).to_vec(),
            held => held.into_iter().collect(),
        };
        classes.extend(parts.iter().filter_map(|&part| class_of(model, part)));
    }
}

/// Adds the classes that these define, or that they were given.
fn add_classes_of<'db>(
    db: &'db dyn SemanticDb,
    found: &[ResolvedDefinition<'db>],
    steps: usize,
    classes: &mut Vec<Definition<'db>>,
) {
    for definition in found.iter().filter_map(ResolvedDefinition::definition) {
        if definition.kind(db).as_class().is_some() {
            classes.push(definition);
            continue;
        }
        let module = parsed_module(db, definition.python_file(db)).load(db);
        if let Some(steps) = steps.checked_sub(1)
            && let Some(value) = assigned_value(db, definition, &module)
        {
            let model = SemanticModel::new(db, definition.program_file(db));
            add_classes_in(&model, value, steps, classes);
        }
    }
}

/// Whether a value of this type is a class, also after a check or behind a type alias. For a type
/// variable, ask for the [`Kind`] of what it stands for.
fn holds_class<'db>(db: &'db dyn SemanticDb, held: Type<'db>) -> bool {
    match held {
        Type::TypeAlias(alias) => holds_class(db, alias.value_type(db)),
        Type::Intersection(both) => both.iter_positive(db).any(|part| holds_class(db, part)),
        _ => is_class(held),
    }
}

/// Whether ty has the type of a class for this, and not that of an object.
fn is_class(held: Type) -> bool {
    matches!(
        held,
        Type::ClassLiteral(_) | Type::GenericAlias(_) | Type::SubclassOf(_)
    )
}

/// One of the types that a type variable stands for.
#[derive(Clone, Copy)]
struct Part<'db> {
    held: Type<'db>,
    /// Whether the value may be a class of that type, as with `type[T]`, and not an object of it.
    is_class: bool,
}

/// One of the types in a union, or the only one.
struct Element<'db> {
    held: Type<'db>,
    /// What its type variable may stand for, or the type itself.
    parts: Vec<Part<'db>>,
    /// What each of `parts` is besides, as after `isinstance`.
    others: Vec<Type<'db>>,
    has_variable: bool,
    /// Whether it is a single type, or a type variable for one.
    is_sure: bool,
}

/// Where a class gets an attribute from.
struct Place<'db> {
    class: Definition<'db>,
    /// The first class that defines it: `class`, or one that it inherits from.
    first: Definition<'db>,
    definitions: Vec<ResolvedDefinition<'db>>,
    /// Whether a class with no known type comes before that one.
    may_be_inherited: bool,
}

/// An attribute in one of the types that a value may have.
struct InPart<'db> {
    kind: Kind,
    /// One for each class that the value has.
    places: Vec<Place<'db>>,
    is_dynamic: bool,
    is_unknown: bool,
}

/// What a value is that is typed by a type variable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Object,
    Class,
    /// Such as `type(kind)` when `kind` is a class: `type`, or another metaclass.
    ClassOfClass,
}

impl<'db> Part<'db> {
    fn kind(&self, db: &'db dyn SemanticDb) -> Kind {
        match (self.is_class, holds_class(db, self.held)) {
            (false, false) => Kind::Object,
            (true, true) => Kind::ClassOfClass,
            _ => Kind::Class,
        }
    }
}

/// Where a type variable is declared, also when `held` is `type[T]`. `None` for all other types,
/// which here includes `Self` and a `ParamSpec`.
fn variable_definition<'db>(
    model: &SemanticModel<'db>,
    held: Type<'db>,
) -> Option<Definition<'db>> {
    let db = model.db();
    if let Type::TypeVar(variable) = held
        && !matches!(
            variable.typevar(db).kind(db),
            TypeVarKind::LegacyTypeVar | TypeVarKind::Pep695TypeVar
        )
    {
        return None;
    }
    if !matches!(held, Type::TypeVar(_) | Type::SubclassOf(_)) {
        return None;
    }
    let TypeDefinition::TypeVar(definition) = held.definition(db, &model.program_environment())?
    else {
        return None;
    };
    let kind = definition.kind(db);
    matches!(
        kind,
        DefinitionKind::TypeVar(_) | DefinitionKind::Assignment(_)
    )
    .then_some(definition)
}

/// The bound of a type variable or each of its constraints, as they are written.
fn bound_or_constraints<'db>(db: &'db dyn SemanticDb, variable: Definition<'db>) -> Vec<Type<'db>> {
    let module = parsed_module(db, variable.python_file(db)).load(db);
    let written: Vec<&Expr> = if let DefinitionKind::TypeVar(variable) = variable.kind(db) {
        match variable.node(&module).bound.as_deref() {
            Some(Expr::Tuple(constraints)) => constraints.iter().collect(),
            bound => bound.into_iter().collect(),
        }
    } else {
        let value = assigned_value(db, variable, &module);
        let Some(call) = value.and_then(Expr::as_call_expr) else {
            return Vec::new();
        };
        match call.arguments.find_keyword("bound") {
            Some(bound) => vec![&bound.value],
            None => call.arguments.args.iter().skip(1).collect(),
        }
    };
    let model = SemanticModel::new(db, variable.program_file(db));
    let types = written.into_iter();
    types
        .filter_map(|expr| expr.inferred_type(&model))
        .collect()
}

fn is_object<'db>(model: &SemanticModel<'db>, held: Type<'db>) -> bool {
    let environment = model.program_environment();
    held.display(model.db(), &environment).to_string() == "object"
}

/// Whether a class has the decorator `@final`.
fn is_final<'db>(db: &'db dyn SemanticDb, class: Definition<'db>) -> bool {
    let Some(node) = class.kind(db).as_class() else {
        return false;
    };
    let module = parsed_module(db, class.python_file(db)).load(db);
    let decorators = &node.node(&module).decorator_list;
    decorators
        .iter()
        .any(|decorator| match &decorator.expression {
            Expr::Name(name) => name.id == "final",
            Expr::Attribute(attribute) => attribute.attr.as_str() == "final",
            _ => false,
        })
}

/// Where the class that a type is about was made: a `class` statement, or an assignment such as
/// `Point = namedtuple("Point", "x y")`.
fn class_definition<'db>(model: &SemanticModel<'db>, held: Type<'db>) -> Option<Definition<'db>> {
    match held.definition(model.db(), &model.program_environment())? {
        TypeDefinition::StaticClass(class) | TypeDefinition::DynamicClass(class) => Some(class),
        _ => None,
    }
}

fn tuple_class<'db>(model: &SemanticModel<'db>) -> Option<Ancestor<'db>> {
    let tuple = Type::homogeneous_tuple(model.db(), &model.program_environment(), Type::unknown());
    class_definition(model, tuple).map(Ancestor::Known)
}

/// The base classes that a class names.
fn bases_of<'db>(db: &'db dyn SemanticDb, class: Definition<'db>) -> Vec<Ancestor<'db>> {
    let model = SemanticModel::new(db, class.program_file(db));
    let module = parsed_module(db, class.python_file(db)).load(db);
    let Some(node) = class.kind(db).as_class() else {
        // It was made by a call. Only a named tuple says by that what it inherits from.
        let value = class.kind(db).value(&module);
        let base = value.and_then(|value| base_of_named_tuple(&model, value));
        return vec![base.unwrap_or(Ancestor::Unknown)];
    };
    let mut bases = Vec::new();
    for base in node.node(&module).bases() {
        let found: Vec<Ancestor> = match base.inferred_type(&model) {
            Some(Type::Union(union)) => union
                .elements(db)
                .iter()
                .filter_map(|&part| base_of(&model, part))
                .collect(),
            // ty gives code that never runs here no type, such as code for another platform.
            None | Some(Type::Never) => base_by_name(&model, base).into_iter().collect(),
            // ty has no place for the class in `class Size(namedtuple("Size", "width")): ...`.
            Some(held) => base_of_named_tuple(&model, base)
                .or_else(|| base_of(&model, held))
                .into_iter()
                .collect(),
        };
        for base in found {
            if !bases.contains(&base) {
                bases.push(base);
            }
        }
    }
    bases
}

/// What a class inherits from when `made` makes it, as in `namedtuple("Size", "width")`. `None` for
/// everything else.
fn base_of_named_tuple<'db>(model: &SemanticModel<'db>, made: &Expr) -> Option<Ancestor<'db>> {
    let maker = made.as_call_expr()?.func.inferred_type(model)?;
    let is_named_tuple = match maker {
        Type::SpecialForm(form) => form == SpecialFormType::NamedTuple,
        Type::FunctionLiteral(_) => maker
            .definition(model.db(), &model.program_environment())
            .and_then(|found| found.definition()?.name(model.db()))
            .is_some_and(|name| name == "namedtuple"),
        _ => false,
    };
    is_named_tuple.then(|| tuple_class(model)).flatten()
}

/// What a base class of this type is. `None` for one that has nothing to inherit, such as
/// `Generic[T]`, and for an `Any` that someone wrote, as `Mock` has.
fn base_of<'db>(model: &SemanticModel<'db>, held: Type<'db>) -> Option<Ancestor<'db>> {
    if let Some(class) = class_of(model, held) {
        return Some(Ancestor::Known(class));
    }
    match held {
        // `if Base:` adds "and is true" to the type.
        Type::Intersection(both) => {
            let parts: Vec<_> = both
                .iter_positive(model.db())
                .map(|part| base_of(model, part))
                .collect();
            parts
                .iter()
                .flatten()
                .find(|part| matches!(part, Ancestor::Known(_)))
                .copied()
                .or_else(|| parts.first().copied().unwrap_or(Some(Ancestor::Unknown)))
        }
        Type::SpecialForm(SpecialFormType::NamedTuple) => tuple_class(model),
        Type::SpecialForm(_) | Type::KnownInstance(_) => None,
        Type::Dynamic(_) if !held.is_unknown() => None,
        _ if held.is_none(model.db()) => None,
        _ => Some(Ancestor::Unknown),
    }
}

/// Like [`base_of`], but going by the names in the code and not by types.
fn base_by_name<'db>(model: &SemanticModel<'db>, expr: &Expr) -> Option<Ancestor<'db>> {
    let db = model.db();
    let found = match expr {
        Expr::Name(name) => definitions_of_name(model, name),
        Expr::Attribute(attribute) => {
            module_by_name(model, &attribute.value).map_or_default(|module| {
                let parsed = parsed_module(db, module.python_file(db)).load(db);
                definitions_for_name(
                    &SemanticModel::new(db, module),
                    attribute.attr.as_str(),
                    AnyNodeRef::from(parsed.syntax()),
                    ImportAliasResolution::ResolveAliases,
                )
            })
        }
        Expr::Subscript(generic) => return base_by_name(model, &generic.value),
        _ => Vec::new(),
    };
    let mut definitions = found.iter().filter_map(ResolvedDefinition::definition);
    if let Some(class) = definitions
        .clone()
        .find(|definition| definition.kind(db).as_class().is_some())
    {
        return Some(Ancestor::Known(class));
    }
    // `Generic` and `Protocol` are not classes there.
    let is_typing = |definition: Definition<'db>| {
        ["typing", "typing_extensions"].iter().any(|name| {
            model
                .resolve_module(Some(name), 0)
                .and_then(|module| module.file(db))
                == Some(definition.file(db))
        })
    };
    (!definitions.any(is_typing)).then_some(Ancestor::Unknown)
}

/// The targets that `first` leads to, when `onward` tells the next step from each name. `known` has
/// the answers so far. It gets one for every name on the way, or a long chain of modules would be
/// followed again from each of them.
fn follow<'db>(
    known: &RefCell<KnownExports<'db>>,
    first: Export<'db>,
    onward: impl Fn(&Export<'db>) -> Onward<'db>,
) -> Rc<[usize]> {
    if let Some(known) = known.borrow().get(&first) {
        return known.clone();
    }
    // Each name, the ones that lead to it, and the targets it leads to.
    let mut all = vec![(first, Vec::new(), BTreeSet::new())];
    let mut places = HashMap::new();
    let mut left_out = false;
    let mut found = Vec::new();
    let mut next = 0;
    while next < all.len() {
        let export = all[next].0.clone();
        let answer = known.borrow().get(&export).cloned();
        if let Some(targets) = answer {
            found.extend(targets.iter().map(|&target| (next, target)));
        } else {
            let more = onward(&export);
            found.extend(more.targets.into_iter().map(|target| (next, target)));
            for export in more.exports {
                // Without the rest of the name, which could grow forever in imports that can't work.
                let key = (export.module, export.split().0, export.by_star);
                let place = *places.entry(key).or_insert(all.len());
                if place == all.len() {
                    all.push((export, Vec::new(), BTreeSet::new()));
                } else {
                    left_out |= all[place].0.name != export.name;
                }
                all[place].1.push(next);
            }
        }
        next += 1;
    }
    // Names can lead to each other in a circle, so go back from each target.
    while let Some((place, target)) = found.pop() {
        let (_, from, targets) = &mut all[place];
        if targets.insert(target) {
            found.extend(from.iter().map(|&place| (place, target)));
        }
    }
    let mut answers = all.into_iter().map(|(export, _, targets)| {
        let targets: Rc<[usize]> = targets.into_iter().collect();
        (export, targets)
    });
    let mut known = known.borrow_mut();
    let first = answers
        .next()
        .map_or_else(Rc::default, |(export, targets)| {
            known.insert(export, targets.clone());
            targets
        });
    if !left_out {
        known.extend(answers);
    }
    first
}

/// The full name of the module in `from ..a import b`.
fn absolute_module(model: &SemanticModel, module: Option<&str>, level: u32) -> Option<String> {
    match module {
        Some(module) if level == 0 => Some(module.to_string()),
        _ => Some(
            model
                .resolve_module(module, level)?
                .name(model.db())
                .to_string(),
        ),
    }
}

/// The file of the module that `name` or `package.name` refers to, going by the imports.
fn module_by_name<'db>(model: &SemanticModel<'db>, expr: &Expr) -> Option<ProgramFile<'db>> {
    let db = model.db();
    let full_name = module_path(model, expr)?;
    let file = model.resolve_module(Some(&full_name), 0)?.file(db)?;
    Some(db.program_file(file))
}

/// The full name of that module, if the imports in this file give it one.
fn module_path(model: &SemanticModel, expr: &Expr) -> Option<String> {
    let db = model.db();
    let name = match expr {
        Expr::Name(name) => name,
        Expr::Attribute(attribute) => {
            let package = module_path(model, &attribute.value)?;
            return Some(format!("{package}.{}", attribute.attr));
        }
        _ => return None,
    };
    let parsed = parsed_module(db, model.python_file()).load(db);
    let index = semantic_index(db, model.program_file());
    let (scope, symbol) = index
        .visible_ancestor_scopes(model.scope(AnyNodeRef::ExprName(name))?)
        .find_map(|(id, _)| {
            let table = index.place_table(id);
            let symbol = table.symbol_id(name.id.as_str())?;
            table.symbol(symbol).is_bound().then_some((id, symbol))
        })?;
    index
        .use_def_map(db, scope)
        .reachable_symbol_bindings(symbol)
        .filter_map(|binding| binding.binding.definition())
        .find_map(|definition| match definition.kind(db) {
            DefinitionKind::Import(import) => {
                let alias = import.alias(&parsed);
                let bound = alias.asname.as_ref().map_or(&name.id, |_| &alias.name.id);
                Some(bound.to_string())
            }
            DefinitionKind::ImportFrom(import) => {
                let from = import.import(&parsed);
                let package = model.resolve_module(from.module.as_deref(), from.level)?;
                let imported = &import.alias(&parsed).name;
                Some(format!("{}.{imported}", package.name(db)))
            }
            _ => None,
        })
}

/// Where a class itself defines `name`: in its body, or else as `self.name` when `on_instance`.
fn own_definitions<'db>(
    db: &'db dyn SemanticDb,
    class: Definition<'db>,
    name: &str,
    on_instance: bool,
) -> Vec<ResolvedDefinition<'db>> {
    let Some(node) = class.kind(db).as_class() else {
        return Vec::new();
    };
    let file = class.program_file(db);
    let module = parsed_module(db, class.python_file(db)).load(db);
    let index = semantic_index(db, file);
    let body: FileScopeId = index.node_scope(NodeWithScopeRef::Class(node.node(&module)));
    let mut found = Vec::new();
    if let Some(symbol) = index.place_table(body).symbol_id(name) {
        let uses = index.use_def_map(db, body);
        found.extend(
            uses.reachable_symbol_bindings(symbol)
                .filter_map(|binding| binding.binding.definition()),
        );
        found.extend(
            uses.reachable_symbol_declarations(symbol)
                .filter_map(|declaration| declaration.declaration.definition()),
        );
    }
    if on_instance {
        for (method, place) in receiver_attribute_places(db, body.to_scope_id(db, file), name) {
            let uses = index.use_def_map(db, method);
            found.extend(
                uses.reachable_member_bindings(place)
                    .filter_map(|binding| binding.binding.definition()),
            );
            found.extend(
                uses.reachable_member_declarations(place)
                    .filter_map(|declaration| declaration.declaration.definition()),
            );
        }
    }
    found.retain(|definition| definition.kind(db).is_user_visible());
    found
        .into_iter()
        .map(ResolvedDefinition::Definition)
        .collect()
}

/// The comparisons that `@dataclass` can write.
const COMPARISONS: [&str; 5] = ["__eq__", "__lt__", "__le__", "__gt__", "__ge__"];

/// The place of the comparison `name` that `@dataclass` writes for this class: that of the decorator.
fn made_by_dataclass<'db>(
    db: &'db dyn SemanticDb,
    class: Definition<'db>,
    name: &str,
) -> Option<ResolvedDefinition<'db>> {
    let module = parsed_module(db, class.python_file(db)).load(db);
    let node = class.kind(db).as_class()?.node(&module);
    let model = SemanticModel::new(db, class.program_file(db));
    let decorator = node.decorator_list.iter().find(|decorator| {
        let maker = map_callable(&decorator.expression);
        full_names(&model, maker).iter().any(|name| {
            let package = name.split('.').next();
            let function = name.rsplit('.').next();
            // Other libraries have a `dataclass` too.
            function == Some("dataclass")
                || matches!(package, Some("attr" | "attrs"))
                    && matches!(function, Some("define" | "frozen" | "mutable"))
        })
    })?;
    let (option, default) = if name == "__eq__" {
        ("eq", true)
    } else {
        ("order", false)
    };
    let given = decorator
        .expression
        .as_call_expr()
        .and_then(|call| call.arguments.find_keyword(option));
    let is_made = given.map_or(default, |given| {
        given
            .value
            .as_boolean_literal_expr()
            .is_none_or(|given| given.value)
    });
    is_made.then(|| {
        let file = class.file(db);
        ResolvedDefinition::FileWithRange(FileRange::new(file, decorator.range()))
    })
}

/// What is known of a value that is typed as a Protocol.
struct HeldProtocol<'db> {
    /// The Protocol, and what else the value is.
    fits: Vec<Type<'db>>,
    /// The classes that it is no object of, as after `if isinstance(db, Connection): return`.
    is_not: Vec<Definition<'db>>,
}

fn is_protocol(held: Type) -> bool {
    matches!(held, Type::ProtocolInstance(_))
}

/// The classes behind a `~` in an intersection such as `Store & ~Connection`. ty gives these to other
/// programs only with the text for people. A generic class is `~Top[list[Unknown]]` there.
fn ruled_out<'db>(model: &SemanticModel<'db>, both: Type<'db>) -> Vec<Definition<'db>> {
    let environment = model.program_environment();
    let shown = both.display(model.db(), &environment).to_string_parts();
    let parts = shown.targets.iter().zip(&shown.details);
    parts
        .filter_map(|(range, detail)| {
            let before = &shown.label[..range.start().to_usize()];
            let before = before.strip_suffix("Top[").unwrap_or(before);
            // In brackets, it is about what the Protocol holds: `Box[A & ~B]`.
            let outside_text = QUOTED.replace_all(before, "");
            let is_inside = outside_text.matches('[').count() > outside_text.matches(']').count();
            match detail {
                TypeDetail::Type(held) if before.ends_with('~') && !is_inside => {
                    class_definition(model, *held)
                }
                _ => None,
            }
        })
        .collect()
}

/// Whether a definition is an assignment such as `self.name = value`.
fn is_member<'db>(db: &'db dyn SemanticDb, definition: Definition<'db>) -> bool {
    matches!(definition.place(db), ScopedPlaceId::Member(_))
}

/// Whether a value is a function that someone wrote, also when it is one of several.
fn is_function<'db>(db: &'db dyn SemanticDb, held: Type<'db>) -> bool {
    match held {
        Type::Union(union) => union.elements(db).iter().all(|&it| is_function(db, it)),
        _ => matches!(held, Type::FunctionLiteral(_)),
    }
}

/// Like [`may_be_dynamic`], but not for an `Any` that someone wrote, as `Mock` has for a base.
fn may_be_unknown<'db>(db: &'db dyn SemanticDb, found: Type<'db>) -> bool {
    match found {
        Type::Divergent(_) => true,
        Type::TypeAlias(alias) => may_be_unknown(db, alias.value_type(db)),
        Type::Union(union) => union
            .elements(db)
            .iter()
            .any(|&part| may_be_unknown(db, part)),
        Type::Intersection(both) => both.iter_positive(db).any(|part| may_be_unknown(db, part)),
        _ => found.is_unknown(),
    }
}

/// The name that a definition binds. `None` for an attribute, as in `self.name = value`.
fn symbol_name<'db>(db: &'db dyn SemanticDb, definition: Definition<'db>) -> Option<Name> {
    let scope = definition.file_scope(db);
    let table = semantic_index(db, definition.program_file(db)).place_table(scope);
    let symbol = definition.place(db).as_symbol()?;
    Some(table.symbol(symbol).name().clone())
}

/// The definitions that a name in a module may have when all of the module has run, so that other
/// files see them. Leaves out what never runs with the Python version in use. Empty when there are
/// more than [`MOST_DEFINITIONS`].
fn left_at_the_end<'db>(
    db: &'db dyn SemanticDb,
    file: ProgramFile<'db>,
    name: &Name,
) -> Vec<Definition<'db>> {
    file_to_module(db, file.resolver_file(db))
        .and_then(|module| {
            SemanticModel::new(db, file).definitions_for_module_global(module, name.as_str())
        })
        .map(|left| left.definitions().to_vec())
        .filter(|left| left.len() <= MOST_DEFINITIONS)
        .unwrap_or_default()
}

/// Whether a value is the module called `name`, or may be.
fn holds_module<'db>(model: &SemanticModel<'db>, held: Type<'db>, name: &str) -> bool {
    let db = model.db();
    match held {
        Type::Union(union) => union
            .elements(db)
            .iter()
            .any(|&element| holds_module(model, element, name)),
        Type::ModuleLiteral(_) => matches!(
            held.definition(db, &model.program_environment()),
            Some(TypeDefinition::Module(module)) if module.name(db).as_str() == name
        ),
        _ => false,
    }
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

fn utf8(path: &Path) -> Result<SystemPathBuf> {
    SystemPathBuf::from_path_buf(path.to_path_buf())
        .map_err(|path| anyhow::anyhow!("the path {} is not valid UTF-8", path.display()))
}
