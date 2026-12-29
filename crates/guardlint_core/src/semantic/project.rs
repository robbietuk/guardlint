//! Opening the project with ty: its Python environment, its folders, and what each target name is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use ruff_db::Db as SourceDb;
use ruff_db::diagnostic::Diagnostic;
use ruff_db::files::{File, Files, system_path_to_file};
use ruff_db::parsed::parsed_module;
use ruff_db::source::source_text;
use ruff_db::system::{OsSystem, System, SystemPath, SystemPathBuf};
use ruff_db::vendored::VendoredFileSystem;
use tempfile::TempDir;
use ty_module_resolver::{Db as ModuleDb, FallibleStrategy, SearchPath, SearchPathSettings};
use ty_python_core::platform::PythonPlatform;
use ty_python_core::program::ProgramSettings;
use ty_python_core::{Db as CoreDb, FileScopeId, Program, ProgramFile, semantic_index};
use ty_python_semantic::dependency::DependencyMetadata;
use ty_python_semantic::lint::{LintRegistry, RuleSelection};
use ty_python_semantic::{
    AnalysisSettings, Db as SemanticDb, PythonEnvironment, PythonVersionWithSource,
    ResolvedDefinition, SemanticModel, SysPrefixPathOrigin, default_lint_registry,
    map_stub_definition,
};

use super::{
    Resolver, WAITED_FOR, definitions, has_no_type, may_have_twin, symbol_name, twins_of, utf8,
};
use crate::ast::Expr;
use crate::before::Before;
use crate::config::{Config, Environment};
use crate::imports::{is_identifier, words};
use crate::source::PythonFiles;

#[salsa::db]
#[derive(Clone)]
pub(super) struct Database {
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

/// What a name in the settings or in a rule is for. If it has several purposes, the last of them counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NamedFor {
    /// A rule looks for it, although a library removed it.
    RemovedName,
    /// The advice of a rule shows it.
    Advice,
    /// A rule looks for it.
    Rule,
}

/// An open project, ready to be shared between threads by cloning the database.
pub(crate) struct Project {
    /// Never dropped: guardlint opens one project, or two with `--since`, and ends, and the system frees it all at once.
    pub(super) db: ManuallyDrop<Database>,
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
    /// Targets that are not there, as the settings say. They are compared by import name.
    pub removed: Vec<String>,
    /// Those of them that were in a class that is still there.
    pub gone_methods: Vec<String>,
    // Holds the probe file for as long as the project is open.
    probe_folder: Arc<TempDir>,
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
        names: &[(&str, NamedFor)],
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
                || names.iter().any(|(name, _)| name.starts_with("src.")))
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
            removed: Vec::new(),
            gone_methods: Vec::new(),
            probe_folder: Arc::new(folder),
        };
        project.write_probe(names, is_old)?;
        Ok(project)
    }

    fn write_probe(&mut self, names: &[(&str, NamedFor)], is_old: bool) -> Result<()> {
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
        // What removed names are in, by the index of each name.
        let mut owners = HashMap::new();
        for (index, (name, purpose)) in names.iter().enumerate() {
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
                let statement = statements - 1;
                let in_class = parts.len() > module_parts + 1;
                if in_class && *purpose == NamedFor::RemovedName {
                    source += &format!("{}\n", parts[..parts.len() - 1].join("."));
                    owners.insert(index, statements);
                    statements += 1;
                }
                TargetKind::Symbol {
                    statement,
                    in_class,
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
        let mut removed = Vec::new();
        let mut gone_methods = Vec::new();
        for (index, (&(name, purpose), (kind, found))) in names
            .iter()
            .zip(self.kinds.iter().zip(&resolver.targets))
            .enumerate()
        {
            // A module that Python itself removed. Any other one may just not be installed.
            if *kind == TargetKind::ImportName
                && purpose == NamedFor::RemovedName
                && self.db.is_in_standard_library(name)
            {
                removed.push(index);
            }
            if matches!(kind, TargetKind::Symbol { .. }) && found.is_empty() {
                if self.db.hides_standard_library(&model, name) {
                    hidden.push(index);
                    continue;
                }
                if is_old || self.db.is_only_a_folder(&model, name) {
                    only_folders.push(index);
                    continue;
                }
                if purpose == NamedFor::RemovedName {
                    removed.push(index);
                    if let Some(&owner) = owners.get(&index)
                        && let Some(stmt) = module.syntax().body[owner].as_expr_stmt()
                        && !definitions(&probe, &stmt.value).is_empty()
                        && !has_no_type(&probe, &stmt.value)
                    {
                        gone_methods.push(name.to_string());
                    }
                    continue;
                }
                if self.db.may_make_on_demand(&model, name) {
                    on_demand.push(index);
                    continue;
                }
                if purpose == NamedFor::Advice {
                    bail!(
                        "`{name}`, which `use` names, does not exist. Check the spelling, and use the full \
                         name, such as `shop.http.fetch`."
                    );
                }
                bail!(
                    "`{name}` does not exist, so a rule about it would never match. \
                     Check the spelling, and use the full name, such as `builtins.getattr`. If a library \
                     removed it, a `[[ban]]` with `removed = true` finds code that still uses it."
                );
            }
        }
        for index in hidden {
            self.kinds[index] = TargetKind::ImportName;
            self.hidden.push(names[index].0.to_string());
        }
        for index in only_folders {
            self.kinds[index] = TargetKind::ImportName;
            self.only_folders.push(names[index].0.to_string());
        }
        for index in on_demand {
            self.kinds[index] = TargetKind::ImportName;
            self.on_demand.push(names[index].0.to_string());
        }
        for index in removed {
            self.kinds[index] = TargetKind::ImportName;
            self.removed.push(names[index].0.to_string());
        }
        self.gone_methods = gone_methods;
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
            removed: self.removed.clone(),
            gone_methods: self.gone_methods.clone(),
            probe_folder: self.probe_folder.clone(),
        }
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
    pub(super) fn model(&self, path: &SystemPath) -> Result<SemanticModel<'_>> {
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
    pub(super) fn add_beside_stubs<'db>(&'db self, found: &mut Vec<ResolvedDefinition<'db>>) {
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
