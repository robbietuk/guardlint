//! What each version of Python has in its standard library, going by the stubs that come with ty.

use std::path::Path;

use ruff_python_parser::parse_unchecked_source;

use crate::ast::{
    BoolOp, CmpOp, Decorator, Expr, ModModule, Number, PySourceType, PythonVersion, Stmt,
};

/// Modules that a Python may lack whatever its version: they are for one system, need a library
/// that was not there when Python was built, or are in a package of their own on some systems.
const MAY_BE_MISSING: &[&str] = &[
    "asyncio.unix_events",
    "asyncio.windows_events",
    "asyncio.windows_utils",
    "bz2",
    "compression",
    "crypt",
    "ctypes",
    "curses",
    "dbm",
    "encodings.bz2_codec",
    "encodings.mbcs",
    "encodings.oem",
    "encodings.zlib_codec",
    "ensurepip",
    "fcntl",
    "grp",
    "gzip",
    "lzma",
    "msilib",
    "msvcrt",
    "multiprocessing",
    "nis",
    "nt",
    "ossaudiodev",
    "posix",
    "pty",
    // Added in the middle of 3.13.
    "pydoc_data.module_docs",
    "pwd",
    "readline",
    "resource",
    "spwd",
    "sqlite3",
    "ssl",
    "syslog",
    "termios",
    "tkinter",
    "tty",
    "turtle",
    "venv",
    "winreg",
    "winsound",
    "xxlimited",
    "zlib",
];

/// Names that may be missing although the stubs have them for every system.
const NAMES_THAT_MAY_BE_MISSING: &[(&str, &[&str])] = &[
    // Python has these only without a library that it was built without.
    ("ftplib", &["FTP_TLS"]),
    ("hashlib", &["pbkdf2_hmac", "scrypt"]),
    ("http.client", &["HTTPSConnection"]),
    ("imaplib", &["IMAP4_SSL"]),
    ("poplib", &["POP3_SSL"]),
    ("smtplib", &["SMTP_SSL"]),
    ("urllib.request", &["HTTPSHandler"]),
    // These came with a security fix in the middle of a version, as in 3.11.4.
    ("genericpath", &["ALLOW_MISSING"]),
    ("ntpath", &["ALLOW_MISSING"]),
    ("os.path", &["ALLOW_MISSING"]),
    ("posixpath", &["ALLOW_MISSING"]),
    (
        "tarfile",
        &[
            "AbsoluteLinkError",
            "AbsolutePathError",
            "FilterError",
            "LinkFallbackError",
            "LinkOutsideDestinationError",
            "OutsideDestinationError",
            "SpecialFileError",
            "data_filter",
            "fully_trusted_filter",
            "tar_filter",
        ],
    ),
    // Only there at times, or in some builds.
    (
        "sys",
        &[
            "get_int_max_str_digits",
            "gettotalrefcount",
            "last_exc",
            "last_traceback",
            "last_type",
            "last_value",
            "ps1",
            "ps2",
            "set_int_max_str_digits",
            "tracebacklimit",
        ],
    ),
    ("email.errors", &["HeaderWriteError"]),
    ("email.headerregistry", &["ReferencesHeader"]),
    ("enum", &["pickle_by_enum_name", "pickle_by_global_name"]),
    ("importlib.resources", &["Anchor"]),
    // Only there for type checkers, or for another kind of Python.
    ("builtins", &["ellipsis"]),
    ("copy", &["PyStringMap"]),
    ("typing", &["type_check_only"]),
];

/// Modules whose constants depend on the system, more than the stubs say.
const OF_THE_SYSTEM: &[&str] = &[
    "errno", "locale", "mmap", "os", "select", "signal", "socket",
];

/// Reads a stub, such as `stdlib/typing.pyi`.
pub(crate) type ReadStub<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Whether `import module`, or `from module import name`, works on `oldest` and every version after
/// it, on every system. `false` when that is not sure.
pub(crate) fn always_has(
    read: ReadStub,
    module: &str,
    name: Option<&str>,
    oldest: PythonVersion,
) -> bool {
    // A private name can go at any time, and `typing_extensions` is not in the standard library.
    let is_private = |name: &str| name.starts_with('_');
    let is_in = |outer: &str| {
        let rest = module.strip_prefix(outer);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let may_be_missing = |name: &str| {
        let submodule = format!("{module}.{name}");
        MAY_BE_MISSING.contains(&submodule.as_str())
            || NAMES_THAT_MAY_BE_MISSING
                .iter()
                .any(|(of, names)| *of == module && names.contains(&name))
            || OF_THE_SYSTEM.contains(&module)
                && name.starts_with(|letter: char| letter.is_ascii_uppercase())
    };
    if MAY_BE_MISSING.iter().any(|missing| is_in(missing))
        || is_in("typing_extensions")
        || name.is_some_and(may_be_missing)
        || module.split('.').any(is_private)
        || name.is_some_and(is_private)
    {
        return false;
    }
    let versions = PythonVersion::iter().filter(|version| *version >= oldest);
    let mut versions = versions.peekable();
    versions.peek().is_some()
        && versions.all(|python| {
            name.map_or_else(
                || has_module(read, module, python),
                |name| {
                    has_module(read, &format!("{module}.{name}"), python)
                        || has_name(read, module, name, python, 0)
                },
            )
        })
}

fn has_module(read: ReadStub, module: &str, python: PythonVersion) -> bool {
    is_listed(read, module, python) && stub(read, module).is_some()
}

/// Whether `VERSIONS` has the module and each package around it at this version.
fn is_listed(read: ReadStub, module: &str, python: PythonVersion) -> bool {
    let Some(versions) = read("stdlib/VERSIONS") else {
        return false;
    };
    let mut found = false;
    for line in versions.lines() {
        let line = line.split('#').next().unwrap_or(line);
        let Some((name, range)) = line.split_once(':') else {
            continue;
        };
        let rest = module.strip_prefix(name.trim());
        if !rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.')) {
            continue;
        }
        let (from, to) = range.trim().split_once('-').unwrap_or((range.trim(), ""));
        let from = from.parse::<PythonVersion>();
        let to = to.parse::<PythonVersion>();
        if from.is_ok_and(|from| python < from) || to.is_ok_and(|to| python > to) {
            return false;
        }
        found = true;
    }
    found
}

/// Whether some version of Python has this module.
pub(crate) fn has_stub(module: &str) -> bool {
    let read = |path: &str| ty_vendored::file_system().read_to_string(path).ok();
    stub(&read, module).is_some()
}

/// The stub of a module, and whether that is a package.
fn stub(read: ReadStub, module: &str) -> Option<(String, bool)> {
    let path = format!("stdlib/{}", module.replace('.', "/"));
    read(&format!("{path}/__init__.pyi"))
        .map(|text| (text, true))
        .or_else(|| read(&format!("{path}.pyi")).map(|text| (text, false)))
}

/// How many star imports to follow, as from `asyncio` to `asyncio.timeouts`.
const MAX_STARS: usize = 3;

fn has_name(read: ReadStub, module: &str, name: &str, python: PythonVersion, stars: usize) -> bool {
    if !is_listed(read, module, python) {
        return false;
    }
    let Some((text, is_package)) = stub(read, module) else {
        return false;
    };
    let parsed = parse_unchecked_source(&text, PySourceType::Stub);
    let mut found = Names {
        python,
        name,
        defined: false,
        star_imports: Vec::new(),
        // `collections.abc` gets `Set` from here, which is `AbstractSet` in `typing`.
        renames: module == "_collections_abc",
    };
    let module_body: &ModModule = parsed.syntax();
    found.read(&module_body.body);
    found.defined
        || stars < MAX_STARS
            && found.star_imports.iter().any(|(level, from)| {
                around(module, is_package, *level)
                    .map(|package| join(&package, from))
                    .is_some_and(|from| has_name(read, &from, name, python, stars + 1))
            })
}

/// The package that a relative import with this many dots starts from.
fn around(module: &str, is_package: bool, level: u32) -> Option<String> {
    if level == 0 {
        return Some(String::new());
    }
    let mut package = Path::new(&module.replace('.', "/")).to_path_buf();
    let up = if is_package { level - 1 } else { level };
    for _ in 0..up {
        if !package.pop() {
            return None;
        }
    }
    Some(package.to_str()?.replace(['/', '\\'], "."))
}

fn join(package: &str, module: &str) -> String {
    match (package, module) {
        ("", module) => module.to_string(),
        (package, "") => package.to_string(),
        _ => format!("{package}.{module}"),
    }
}

/// Looks for a name in the statements of a stub that count for one version of Python.
struct Names<'a> {
    python: PythonVersion,
    name: &'a str,
    defined: bool,
    star_imports: Vec<(u32, String)>,
    /// Whether `import a as b` counts too.
    renames: bool,
}

impl Names<'_> {
    fn read(&mut self, body: &[Stmt]) {
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(function) if !for_checkers(&function.decorator_list) => {
                    self.define(&function.name);
                }
                Stmt::ClassDef(class) if !for_checkers(&class.decorator_list) => {
                    self.define(&class.name);
                }
                Stmt::Assign(assign) => assign.targets.iter().for_each(|to| self.assign(to)),
                Stmt::AnnAssign(assign) => self.assign(&assign.target),
                Stmt::TypeAlias(alias) => self.assign(&alias.name),
                Stmt::ImportFrom(import) => {
                    for alias in &import.names {
                        if alias.name.as_str() == "*" {
                            let from = import.module.as_ref().map_or("", |name| name.as_str());
                            self.star_imports.push((import.level, from.to_string()));
                        } else if let Some(name) = &alias.asname
                            && (name.as_str() == alias.name.as_str() || self.renames)
                        {
                            // In a stub, only `import a as a` makes `a` part of the module.
                            self.define(name);
                        }
                    }
                }
                Stmt::If(choice) => {
                    let first = (Some(&*choice.test), &choice.body);
                    let others = choice.elif_else_clauses.iter();
                    let others = others.map(|clause| (clause.test.as_ref(), &clause.body));
                    for (test, body) in std::iter::once(first).chain(others) {
                        match test.map_or(Some(true), |test| self.holds(test)) {
                            Some(true) => {
                                self.read(body);
                                break;
                            }
                            Some(false) => {}
                            // It depends on the system, so nothing in here is sure.
                            None => break,
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn define(&mut self, name: &str) {
        self.defined |= name == self.name;
    }

    fn assign(&mut self, target: &Expr) {
        if let Expr::Name(name) = target {
            self.define(&name.id);
        }
    }

    /// Whether a condition such as `sys.version_info >= (3, 11)` holds. `None` when it is about
    /// something else.
    fn holds(&self, test: &Expr) -> Option<bool> {
        match test {
            Expr::BoolOp(both) => {
                let all = both.values.iter().map(|value| self.holds(value));
                let decides = both.op == BoolOp::Or;
                let mut result = Some(!decides);
                for value in all {
                    match value {
                        Some(value) if value == decides => return Some(decides),
                        Some(_) => {}
                        None => result = None,
                    }
                }
                result
            }
            Expr::Compare(compare) => {
                let ([op], [Expr::Attribute(left), Expr::Tuple(right)]) =
                    (&*compare.ops, &*compare.operands)
                else {
                    return None;
                };
                let numbers: Option<Vec<u8>> = right.elts.iter().map(small_number).collect();
                let version = match *numbers? {
                    [major, minor] => PythonVersion { major, minor },
                    [major] => PythonVersion { major, minor: 0 },
                    _ => return None,
                };
                match op {
                    _ if left.attr.as_str() != "version_info" => None,
                    CmpOp::GtE => Some(self.python >= version),
                    CmpOp::Lt => Some(self.python < version),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// `@type_check_only`: this is not there when the code runs.
fn for_checkers(decorators: &[Decorator]) -> bool {
    decorators.iter().any(|decorator| {
        let name = decorator.expression.as_name_expr();
        name.is_some_and(|name| name.id == "type_check_only")
    })
}

fn small_number(expr: &Expr) -> Option<u8> {
    match &expr.as_number_literal_expr()?.value {
        Number::Int(value) => value.as_u8(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn since(module: &str, name: Option<&str>) -> Option<u8> {
        let read = |path: &str| ty_vendored::file_system().read_to_string(path).ok();
        PythonVersion::iter()
            .find(|python| always_has(&read, module, name, *python))
            .map(|python| python.minor)
    }

    #[test]
    fn the_stubs_say_since_when_something_is_there() {
        // The stubs no longer say what came before 3.10, so older versions are left out.
        let new = [
            ("tomllib", None, 11),
            ("annotationlib", None, 14),
            ("tomllib", Some("loads"), 11),
            ("typing", Some("Self"), 11),
            ("typing", Some("override"), 12),
            ("enum", Some("StrEnum"), 11),
            ("datetime", Some("UTC"), 11),
            // Behind a star import.
            ("asyncio", Some("TaskGroup"), 11),
            ("asyncio", Some("timeout"), 11),
            ("collections.abc", Some("Buffer"), 12),
            ("itertools", Some("batched"), 12),
            ("warnings", Some("deprecated"), 13),
            ("string", Some("templatelib"), 14),
            ("importlib.resources", Some("abc"), 11),
        ];
        for (module, name, minor) in new {
            assert_eq!(since(module, name), Some(minor), "{module} {name:?}");
        }
        let old = [
            ("zoneinfo", None),
            ("json", None),
            ("unittest", Some("mock")),
            ("unittest", Some("TestCase")),
            ("collections.abc", Some("Mapping")),
            ("collections.abc", Some("Set")),
            ("urllib.parse", Some("quote")),
            ("importlib", Some("metadata")),
            ("typing", Some("Protocol")),
            ("types", Some("UnionType")),
        ];
        for (module, name) in old {
            assert!(
                since(module, name).is_some_and(|minor| minor <= 10),
                "{module} {name:?}"
            );
        }
    }

    #[test]
    fn what_can_be_missing_is_never_sure() {
        let unsure = [
            // For one system, or left out of some builds.
            ("termios", None),
            ("winreg", None),
            ("ssl", Some("SSLContext")),
            ("compression.zstd", None),
            ("os", Some("fork")),
            ("signal", Some("SIGKILL")),
            ("socket", Some("IPV6_DONTFRAG")),
            ("asyncio.windows_events", None),
            ("asyncio", Some("windows_events")),
            ("http.client", Some("HTTPSConnection")),
            // Added in the middle of a version, or only for type checkers.
            ("tarfile", Some("data_filter")),
            ("typing", Some("AwaitableGenerator")),
            ("builtins", Some("function")),
            // The stub imports this for its own use.
            ("hashlib", Some("AbstractSet")),
            // Gone from newer versions.
            ("distutils", None),
            ("imp", None),
            ("ast", Some("Num")),
            // Private, or not there at all.
            ("typing", Some("_Final")),
            ("_typeshed", None),
            ("json", Some("nothing")),
            ("collections", Some("Mapping")),
            ("requests", None),
            ("typing_extensions", Some("override")),
        ];
        for (module, name) in unsure {
            assert_eq!(since(module, name), None, "{module} {name:?}");
        }
    }
}
