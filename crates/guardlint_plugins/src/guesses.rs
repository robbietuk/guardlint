//! Guesses that the code presents as facts.

mod encoding;

use std::collections::HashSet;
use std::slice;

use anyhow::Result;
use guardlint_core::ast::visitor::{
    Visitor, walk_comprehension, walk_except_handler, walk_expr, walk_stmt,
};
use guardlint_core::ast::{
    BoolOp, CmpOp, Comprehension, ExceptHandler, Expr, ExprCall, ExprCompare, ExprIf,
    InterpolatedStringElement, ModModule, Operator, Parameters, Pattern, PythonVersion, Stmt,
    StmtIf, UnaryOp,
};
use guardlint_core::{FileContext, Plugin, PluginConfig, Reporter, Rule, RuleInfo};

use crate::{describe, last_name, off_by_default};

pub(crate) struct Guesses;

impl Plugin for Guesses {
    fn name(&self) -> &'static str {
        "guesses"
    }

    fn rules(&self, _: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        Ok(vec![
            Box::new(UnprovenImport {
                info: describe(
                    "no-unproven-import",
                    "Bans reading a module's __file__ without treating None as a failed import.",
                    "Treat None here as a failed import, such as with `if module.__file__ is None: \
                     raise ImportError(...)`: an empty folder imports without an error. Before you say that a package works, \
                     also use a name that it must have. Showing \"(not found)\" beside a \
                     success is no fix.",
                    &[
                        "import importlib\nm = importlib.import_module('x')\nprint(m.__file__)",
                        "def f(m):\n    return getattr(m, '__file__', None)",
                        "def f(m):\n    return m.__file__ or '(not found)'",
                        "import os\ndef f(m):\n    return os.path.abspath(m.__file__) if m.__file__ else None",
                        "from pathlib import Path\ndef f(m):\n    return Path(m.__file__ or '')",
                        "def f(m):\n    path = m.__file__\n    if path is None:\n        path = '?'\n    return path",
                        "def f(m):\n    if m.__file__ is None:\n        return '(not found)'\n    return m.__file__",
                        "def f(m, n):\n    if n.__file__ is None:\n        raise ImportError\n    return m.__file__",
                        "def f(m):\n    def g():\n        if m.__file__ is None:\n            raise ImportError\n    return m.__file__",
                        "def f(m, x):\n    assert x or m.__file__\n    return m.__file__",
                        "def f(m, x):\n    if x:\n        g()\n    elif m.__file__ is None:\n        raise ImportError\n    return m.__file__",
                        "def f(m):\n    if m.__file__ is not None:\n        return m.__file__\n    return '(not found)'",
                        "def f(m):\n    return m.__file__ if m.__file__ is not None else None",
                        "def f(m):\n    if m.__file__ is not None:\n        print('from', m.__file__)\n    print('it works')\n    return True",
                        "def f(m, v):\n    if v:\n        if m.__file__ is None:\n            raise ImportError\n    return m.__file__",
                        "def f(m):\n    return m.__file__ is not None and m.__file__",
                        "def f(m, n):\n    return n.__file__ is not None and g(m.__file__)",
                        "def f(m):\n    return getattr(m, '__file__', '').rsplit('/', 1)[0]",
                        "def f(m):\n    return (m.__file__ or '').rsplit('/', 1)[0]",
                        "def f(m):\n    return str(m.__file__)[:-3]",
                        "def f(m):\n    return 'from %s' % m.__file__",
                        "def f(m):\n    return m.__file__.__str__()",
                        "def f(m, names):\n    return names[m.__file__]",
                        "def f(m):\n    if m.__file__ is None:\n        print('it works')\n        return True\n    return m.__file__",
                    ],
                    &[
                        "from pathlib import Path\nROOT = Path(__file__).parent",
                        "from pathlib import Path\nimport x\nROOT = Path(x.__file__).parent",
                        "import os\nimport x\nROOT = os.path.dirname(os.path.abspath(x.__file__))",
                        "def f(m):\n    if m.__file__ is None:\n        raise ImportError\n    return m.__file__",
                        "def f(m):\n    path = getattr(m, '__file__', None)\n    if not path:\n        raise ImportError\n    return path",
                        "def f(m):\n    assert m.__file__ is not None\n    return m.__file__",
                        "def f(m):\n    if m is None or m.__file__ is None:\n        return None\n    return m.__file__",
                        "import sys\ndef f(m):\n    if m.__file__ is None:\n        sys.exit('x is not installed')\n    print(m.__file__)",
                        "def f(m):\n    if m.__file__ is not None:\n        print(m.__file__)\n    else:\n        raise ImportError",
                        "def f(m):\n    m.__file__ = 'a.py'",
                        "import os\nimport x\nFOLDER, NAME = os.path.split(x.__file__)",
                        "class Entry:\n    def f(self):\n        return self.__file__",
                        "def f(m):\n    if m.__file__ is not None:\n        return m.__file__\n    raise ImportError",
                        "def f(m):\n    if (path := m.__file__) is None:\n        raise ImportError\n    return path",
                        "def f(m):\n    if getattr(m, '__file__', None) is None:\n        raise ImportError\n    return m.__file__",
                        "import sys\nfor m in sys.modules.values():\n    path = getattr(m, '__file__', None)\n    if path is None:\n        continue\n    print(path)",
                        "def f(m):\n    if m.__file__ == None:\n        raise ImportError\n    return m.__file__",
                        "def f(m):\n    if None is m.__file__:\n        raise ImportError\n    return m.__file__",
                        "def test_f(self, m):\n    self.assertIsNotNone(m.__file__)\n    print(m.__file__)",
                        "def f(m):\n    if m.__file__ is not None:\n        g()",
                        "def f(m):\n    return m.__file__ is not None",
                        "def f(modules):\n    return [m for m in modules if m.__file__ is None]",
                        "def f(m):\n    if m is None:\n        raise ValueError\n    elif m.__file__ is None:\n        raise ImportError\n    return m.__file__",
                        "import os\nimport x\nwith open(x.__file__) as file:\n    print(os.path.join(x.__file__, 'a'))",
                        "import dataclasses\nprint(dataclasses.__file__)",
                        "def f(m, root):\n    return m.__file__ is not None and m.__file__.startswith(root)",
                        "def f(m, root):\n    return m.__file__ is not None and g(m.__file__)",
                        "import x\nROOT = x.__file__.rsplit('/', 1)[0]",
                        "import x\nNAME = x.__file__[:-3]",
                        "import x\nprint('from ' + x.__file__ + 'c')",
                        "def f(m, text):\n    text += m.__file__\n    return text",
                        "def f(m):\n    return getattr(m, '__file__', None).lower()",
                    ],
                ),
            }),
            Box::new(CauseFromErrorText {
                info: describe(
                    "no-cause-from-error-text",
                    "Bans deciding what went wrong by looking for words in an error message.",
                    "Decide by the error's type or an attribute such as `errno`, `name` or \
                     `returncode`, or test the cause directly. If only the text tells, show it to \
                     the user as it is and don't name a cause. For a program, look for an option \
                     that answers in a fixed form, such as JSON. Longer lists of words are no fix.",
                    &[
                        "try:\n    f()\nexcept Exception as e:\n    if 'numpy' in str(e):\n        g()",
                        "try:\n    f()\nexcept OSError as e:\n    if 'busy' in e.args[0].lower():\n        g()",
                        "HINTS = ('a',)\ndef f(exc: BaseException):\n    text = f'{type(exc).__name__}: {exc}'.lower()\n    return any(hint in text for hint in HINTS)",
                        "def f(exc: OSError | None):\n    cause = exc.__cause__ or exc\n    return str(cause).startswith('x')",
                        "import re\ndef f(p):\n    line = p.stderr.splitlines()[-1]\n    return re.search('x', line)",
                        "import re\nMISSING = re.compile('x')\ndef f(p):\n    return MISSING.search(p.stderr)",
                        "def f(p):\n    for line in p.stderr.decode().splitlines():\n        if 'denied' in line:\n            return 1",
                        "def f(p):\n    return [line for line in p.stderr.splitlines() if 'denied' not in line]",
                        "try:\n    f()\nexcept ValueError as e:\n    if str(e) == 'empty':\n        g()",
                        "try:\n    f()\nexcept ValueError as e:\n    if str(e) in ('empty', 'missing'):\n        g()",
                        "try:\n    f()\nexcept ValueError as e:\n    if str(e).find('empty') >= 0:\n        g()",
                        "import traceback\ntry:\n    f()\nexcept ValueError:\n    if 'numpy' in traceback.format_exc():\n        g()",
                        "async def f(p):\n    out, stderr = await p.communicate()\n    return b'denied' in stderr",
                        "def f(p):\n    out, err = p.communicate()\n    return 'denied' in err",
                        "def f(stderr: str):\n    return 'denied' in stderr",
                        "def f(e: OSError):\n    match str(e):\n        case 'busy':\n            g()",
                        "def f(e: OSError):\n    kind, text = 'x', str(e)\n    return 'denied' in text",
                        "def f(e: OSError):\n    return 'denied' in '{}'.format(e)",
                        "def f(e: OSError):\n    return 'denied' in '%s' % e",
                        "def f(p):\n    lines = [line for line in p.stderr.splitlines() if line.strip()]\n    return 'x' in lines[-1]",
                        "def f(e: Exception):\n    text = describe(e).lower()\n    return 'x' in text",
                        "def f(report):\n    return 'x' in report.error.lower()",
                        "def f(p):\n    return 'x' in clean(p.stderr or '').lower()",
                        "def f(e: OSError):\n    match str(e):\n        case text if 'x' in text:\n            g()",
                        "def f(p):\n    match (p.returncode, p.stderr):\n        case (1, text) if 'x' in text:\n            g()",
                        "def f(p):\n    return 'x' in clean((p.stderr or '').strip()).lower()",
                        "def f(p):\n    return 'x' in clean(text=p.stderr).lower()",
                    ],
                    &[
                        "try:\n    f()\nexcept ImportError as e:\n    if e.name == 'numpy':\n        g()",
                        "import errno\ntry:\n    f()\nexcept OSError as e:\n    if e.errno in (errno.EBUSY, errno.EPERM):\n        g()",
                        "def f(text: str):\n    return 'a' in text",
                        "def f(e: KeyError, known: set[str]):\n    return e in known",
                        "def f(e: Exception):\n    log(str(e).lower())",
                        "def test_f(error):\n    try:\n        f()\n    except ValueError as e:\n        assert 'empty' in str(e)",
                        "def f(p):\n    return p.stderr == '' or '\\n' in p.stderr",
                        "def f(p):\n    return p.stderr.endswith('\\n')",
                        "def f(e: Exception, seen: set[str]):\n    return str(e) in seen",
                        "try:\n    f()\nexcept ValueError as e:\n    g(e)\ndef h(e):\n    return 'x' in str(e)",
                        "def f(p):\n    return 'x' in p.stdout",
                        "def f(e: Exception):\n    return 'x' in attributes_of(e)",
                        "def f(report):\n    return 'x' in report.error",
                        "import subprocess\ndef f(stderr=None):\n    return stderr in (subprocess.PIPE, subprocess.STDOUT)",
                        "def f(stderr='inherit'):\n    return stderr == 'inherit'",
                        "def f(p):\n    return p.stderr in (None, '')",
                        "def f(e: Failure | Exception):\n    match e.message:\n        case Request():\n            g()",
                        "def f(p):\n    return p.stderr == 'inherit' or p.stderr in ('pipe', 'null')",
                        "import ssl\ndef f(e: ssl.SSLError):\n    return e.reason == 'CERTIFICATE_VERIFY_FAILED'",
                        "def test_f(self, e: OSError):\n    self.assertTrue('x' in str(e))\n    self.assertTrue(str(e).startswith('x'))",
                        "def f(e: Exception):\n    if type(e).__name__ == 'Busy':\n        g()",
                        "import subprocess\nimport sys\ndef f(c):\n    out = subprocess.check_output(c, stderr=sys.stderr).decode().strip()\n    return 'ready' in out",
                        "def f(self, c):\n    return 'ready' in run(c, stderr=self.stderr).strip()",
                        "import sys\ndef f(c):\n    return 'ready' in run(c, log=sys.stderr).strip()",
                        "def f(p):\n    match (p.stdout, p.stderr):\n        case (text, _) if 'x' in text:\n            g()",
                    ],
                ),
            }),
            Box::new(NumberForUnknown {
                info: off_by_default(describe(
                    "no-number-for-unknown",
                    "Bans putting a made-up number where a value is missing.",
                    "Keep `None`, and let whoever shows or uses the value say that it is unknown. \
                     If the number is truly right for a missing value, name it as a constant that \
                     says why.",
                    &[
                        "def f(x: int | None) -> int:\n    return x or 0",
                        "def f(n):\n    factor = g()\n    if factor is None or factor < 0:\n        return 1 if n > 1 else 0\n    return factor",
                        "x = g()\nif x is None:\n    x = -1.0",
                        "x = g()\ny = 1 if x is None else x",
                        "x = g()\ny = x if x is not None else 0",
                        "def f(x):\n    if x is not None:\n        return x\n    else:\n        return 0",
                        "x: int = g() or 1",
                        "x = g()\ny = x if x else 0",
                        "x = g()\ny = 0 if not x else x",
                        "y = x.size if x.size and x.size > 0 else 0",
                        "y = x if (x := g()) else 0",
                        "def f(x):\n    if not x:\n        return 0\n    return x",
                        "def f(x):\n    if x:\n        return x\n    else:\n        return 0",
                        "x = g()\nif not x:\n    x = 0",
                        "if x:\n    y = x\nelse:\n    y = 0",
                    ],
                    &[
                        "def f(x: int | None):\n    if x is None:\n        return None\n    return x + 1",
                        "DEFAULT_WIDTH = 80\ndef f(x: int | None):\n    return x or DEFAULT_WIDTH",
                        // None says here that the caller left it out.
                        "def f(width: int | None = None):\n    if width is None:\n        width = 80\n    return width",
                        "def f(width: int | None = None):\n    return width or 80",
                        "x = g() or True",
                        "x = g() or 'unknown'",
                        "x = a > b or 0",
                        "def f(width: int | None = None):\n    return width if width else 80",
                        "x = 'unknown' if not x else x",
                        // Nothing says here that the value is missing.
                        "y = 1 if x else 0",
                        "y = a > b if a > b else 0",
                        "y = sum(x) / len(x) if x else 0",
                        "def f(x):\n    if not x:\n        return 0\n    return sum(x) / len(x)",
                        "if not x:\n    y = 0\ny = x",
                        "if x:\n    y = x\n    z = 1\nelse:\n    y = None\n    z = 0",
                        "if x is None:\n    count = f(1)",
                        "x = {}.get('a', 0)",
                        // These calls always give None, so nothing is missing.
                        "f(lambda **k: seen.update(k) or 0)",
                    ],
                )),
            }),
            Box::new(GetChain {
                info: off_by_default(describe(
                    "no-get-chain",
                    "Bans .get() on the empty stand-in for a missing dictionary.",
                    "Read the data once, where it comes in, into a class with a field for each \
                     value, and use its fields from there on. Until then, write `d[\"a\"][\"b\"]` \
                     for what must be there, so that a missing or misspelt key raises. A helper \
                     that takes a path of keys is no fix.",
                    &[
                        "x = d.get('a', {}).get('b')",
                        "x = d.get('a', {}).get('b', {}).get('c', '')",
                        "x = (d.get('a') or {}).get('b', 0)",
                        "x = d.get('a', dict()).get('b')",
                        "x = f().get('a', default={}).get('b')",
                    ],
                    &[
                        "x = d.get('a', {})",
                        "x = d['a'].get('b')",
                        "x = d.get('a', DEFAULTS).get('b')",
                        "x = d.get('a', {'b': 1}).get('b')",
                        "x = d.get('a', {}).items()",
                        "x = (a or {}).get('b')",
                    ],
                )),
            }),
            Box::new(encoding::DefaultEncoding::new()),
        ])
    }
}

struct GetChain {
    info: RuleInfo,
}

impl Rule for GetChain {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_exprs(&self) -> bool {
        true
    }

    fn on_expr(&self, _: &FileContext, expr: &Expr, report: &mut Reporter) {
        // A longer chain is one finding, at its first two steps.
        if let Some(before) = got_from(expr)
            && let Some(first) = got_with_stand_in(before)
            && got_with_stand_in(first).is_none()
        {
            report.report(
                expr,
                "a missing dictionary, a missing key and a misspelt one all look the same here",
            );
        }
    }
}

/// `d` in `d.get(...)`.
fn got_from(expr: &Expr) -> Option<&Expr> {
    let method = expr.as_call_expr()?.func.as_attribute_expr()?;
    (method.attr.as_str() == "get").then_some(&*method.value)
}

/// `d` in `d.get("a", {})` and `d.get("a") or {}`.
fn got_with_stand_in(expr: &Expr) -> Option<&Expr> {
    if let Expr::BoolOp(either) = expr
        && either.op == BoolOp::Or
        && let [value, last] = &*either.values
    {
        return got_from(value).filter(|_| is_empty_dict(last));
    }
    let default = expr
        .as_call_expr()?
        .arguments
        .find_argument_value("default", 1)?;
    got_from(expr).filter(|_| is_empty_dict(default))
}

fn is_empty_dict(expr: &Expr) -> bool {
    match expr {
        Expr::Dict(dict) => dict.items.is_empty(),
        Expr::Call(call) => {
            call.arguments.is_empty()
                && call.func.is_name_expr()
                && last_name(&call.func) == Some("dict")
        }
        _ => false,
    }
}

/// The body of a module or a function. What reads one leaves out the functions in it, which are
/// scopes of their own.
struct Scope<'a> {
    /// The functions around it, from the outside in, and last itself. None for a module.
    functions: Vec<Function<'a>>,
    body: &'a [Stmt],
}

/// A function or a lambda, whose `body` has no statements.
#[derive(Clone, Copy)]
struct Function<'a> {
    parameters: &'a Parameters,
    body: &'a [Stmt],
}

impl Function<'_> {
    /// Whether the body gives a name a value of its own, so that it is not the one from outside.
    fn sets(&self, name: &str) -> bool {
        struct Finder<'n> {
            name: &'n str,
            found: bool,
        }
        impl<'a> Visitor<'a> for Finder<'_> {
            fn visit_stmt(&mut self, stmt: &'a Stmt) {
                if !matches!(stmt, Stmt::FunctionDef(_) | Stmt::ClassDef(_)) {
                    walk_stmt(self, stmt);
                }
            }

            fn visit_expr(&mut self, expr: &'a Expr) {
                let name = expr.as_name_expr();
                self.found |=
                    name.is_some_and(|name| name.ctx.is_store() && name.id.as_str() == self.name);
                walk_expr(self, expr);
            }

            // The names in a comprehension stay in there.
            fn visit_comprehension(&mut self, each: &'a Comprehension) {
                self.visit_expr(&each.iter);
            }
        }
        let mut finder = Finder { name, found: false };
        finder.visit_body(self.body);
        finder.found
    }
}

fn scopes(module: &ModModule) -> Vec<Scope<'_>> {
    struct Finder<'a> {
        found: Vec<Scope<'a>>,
        functions: Vec<Function<'a>>,
    }
    impl<'a> Visitor<'a> for Finder<'a> {
        fn visit_stmt(&mut self, stmt: &'a Stmt) {
            let outside = self.functions.len();
            if let Stmt::FunctionDef(function) = stmt {
                self.functions.push(Function {
                    parameters: &function.parameters,
                    body: &function.body,
                });
                self.found.push(Scope {
                    functions: self.functions.clone(),
                    body: &function.body,
                });
            }
            walk_stmt(self, stmt);
            self.functions.truncate(outside);
        }

        // No statement is inside an expression.
        fn visit_expr(&mut self, _: &'a Expr) {}
    }
    let mut finder = Finder {
        found: vec![Scope {
            functions: Vec::new(),
            body: &module.body,
        }],
        functions: Vec::new(),
    };
    finder.visit_body(&module.body);
    finder.found
}

/// The parts of a condition that `and` and `or` join.
fn conditions(test: &Expr) -> Vec<&Expr> {
    match test {
        Expr::BoolOp(all) => all.values.iter().flat_map(conditions).collect(),
        _ => vec![test],
    }
}

/// What a comparison says is `None`, or is not: `x` and true for `x is None`.
fn compared_with_none(condition: &Expr) -> Option<(&Expr, bool)> {
    let compare = condition.as_compare_expr()?;
    let ([operator], [left, right]) = (&*compare.ops, &*compare.operands) else {
        return None;
    };
    let is_none = match operator {
        CmpOp::Is | CmpOp::Eq => true,
        CmpOp::IsNot | CmpOp::NotEq => false,
        _ => return None,
    };
    if right.is_none_literal_expr() {
        Some((left, is_none))
    } else {
        left.is_none_literal_expr().then_some((right, is_none))
    }
}

struct UnprovenImport {
    info: RuleInfo,
}

impl Rule for UnprovenImport {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if !file.mentions("__file__") {
            return;
        }
        for scope in scopes(file.module()) {
            let mut reads = FileReads {
                file,
                found: Vec::new(),
                names: Vec::new(),
                handled: HashSet::new(),
                stops_after: false,
                unsure: Vec::new(),
            };
            reads.visit_body(scope.body);
            reads.drop_handled(0);
            for read in reads.found {
                report.report(
                    read,
                    "`__file__` is None when the import only found an empty folder",
                );
            }
        }
    }
}

/// Where one scope reads `__file__` of a module, and what it does about `None`.
struct FileReads<'a, 'f> {
    file: &'f FileContext<'a>,
    found: Vec<&'f Expr>,
    /// Names, each with the [`Self::key`] of the `__file__` it holds.
    names: Vec<(&'a str, String)>,
    /// The keys of what the scope stops for when it is `None`.
    handled: HashSet<String>,
    /// Whether what comes after the `if` around this code stops.
    stops_after: bool,
    /// Names that may hold `None` when the import only found an empty folder.
    unsure: Vec<&'a str>,
}

impl<'f> FileReads<'_, 'f> {
    /// The same text for each way to write one value: `m.__file__`, and `getattr(m, "__file__", None)`.
    fn key(&self, expr: &Expr) -> String {
        match expr {
            Expr::Named(named) => self.key(&named.value),
            _ => match module_of(expr) {
                Some(module) => format!("{}.__file__", self.file.text(module)),
                None => self.file.text(expr).to_string(),
            },
        }
    }

    /// Forgets the reads from `start` on that the scope stops for when they are `None`.
    fn drop_handled(&mut self, start: usize) {
        let kept: Vec<&Expr> = self.found[start..]
            .iter()
            .copied()
            .filter(|read| {
                let value = self.key(read);
                let is_name =
                    |(name, held): &(&str, String)| *held == value && self.handled.contains(*name);
                !self.handled.contains(&value) && !self.names.iter().any(is_name)
            })
            .collect();
        self.found.truncate(start);
        self.found.extend(kept);
    }

    /// Reads one branch of an `if`. What it stops for says nothing about the code after the `if`.
    fn visit_branch(&mut self, body: &'f [Stmt]) {
        let start = self.found.len();
        let outside = self.handled.clone();
        self.visit_body(body);
        self.drop_handled(start);
        self.handled = outside;
    }

    fn is_from_standard_library(&self, module: &Expr) -> bool {
        let names = self.file.full_names(module);
        // The rule is about whether a module is there, so any Python in use will do.
        let is_known = |name: &String| {
            self.file
                .always_in_standard_library(name, None, PythonVersion::PY310)
        };
        !names.is_empty() && names.iter().all(is_known)
    }

    /// Reads a value whose use raises for `None`, so that a `__file__` there is no mistake.
    fn visit_operand(&mut self, value: &'f Expr) {
        match module_of(value) {
            Some(module) if !has_other_default(value) => self.visit_expr(module),
            _ => self.visit_expr(value),
        }
    }

    fn note_name(&mut self, target: &Expr, value: &Expr) {
        if target.is_name_expr() && self.may_be_none(value) {
            self.unsure.push(self.file.text(target));
        }
        if target.is_name_expr() && module_of(value).is_some() {
            self.names.push((self.file.text(target), self.key(value)));
        }
    }

    /// Whether this may be `None` too when the import only found an empty folder. The `origin` of a
    /// module's `__spec__` is.
    fn may_be_none(&self, value: &Expr) -> bool {
        match value {
            Expr::NoneLiteral(_) => true,
            Expr::Name(_) => self.unsure.contains(&self.file.text(value)),
            Expr::Attribute(part) if part.attr.as_str() == "origin" => true,
            Expr::BoolOp(all) => all.values.iter().any(|value| self.may_be_none(value)),
            Expr::If(either) => self.may_be_none(&either.body) || self.may_be_none(&either.orelse),
            _ => module_of(value).is_some(),
        }
    }

    /// `m.__file__` in a test that it is some path, which fails for `None`. It proves nothing when the other
    /// side may be `None` as well.
    fn note_expected(&mut self, left: &Expr, right: &Expr) {
        for (value, other) in [(left, right), (right, left)] {
            if module_of(value).is_some() && !self.may_be_none(other) {
                self.note_handled([value]);
            }
        }
    }

    fn note_handled<'e>(&mut self, values: impl IntoIterator<Item = &'e Expr>) {
        for value in values {
            let key = self.key(value);
            self.handled.insert(key);
        }
    }
}

impl<'f> Visitor<'f> for FileReads<'_, 'f> {
    fn visit_body(&mut self, body: &'f [Stmt]) {
        let outside = self.stops_after;
        for (index, stmt) in body.iter().enumerate() {
            let rest = &body[index + 1..];
            let stops_after = stops(rest) || (outside && !leaves(rest));
            // `if m.__file__ is not None: return ...`, and what is left for `None` stops.
            if let Stmt::If(branches) = stmt
                && branches.elif_else_clauses.is_empty()
                && leaves(&branches.body)
                && stops_after
            {
                self.note_handled(proven(&branches.test));
            }
            // A loop goes on with its next round, and an error in a `try` goes elsewhere.
            self.stops_after = stops_after && stmt.is_if_stmt();
            self.visit_stmt(stmt);
        }
        self.stops_after = outside;
    }

    fn visit_stmt(&mut self, stmt: &'f Stmt) {
        match stmt {
            Stmt::FunctionDef(_) => return,
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    self.note_name(target, &assign.value);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.note_name(&assign.target, value);
                }
            }
            Stmt::If(branches) => {
                self.note_handled(stops_when_none(branches));
                self.visit_expr(&branches.test);
                self.visit_branch(&branches.body);
                for clause in &branches.elif_else_clauses {
                    if let Some(test) = &clause.test {
                        self.visit_expr(test);
                    }
                    self.visit_branch(&clause.body);
                }
                return;
            }
            Stmt::Assert(assert) => {
                self.note_handled(proven(&assert.test));
                if let Expr::Compare(compare) = &*assert.test
                    && let ([CmpOp::Eq], [left, right]) = (&*compare.ops, &*compare.operands)
                {
                    self.note_expected(left, right);
                }
                self.visit_expr(&assert.test);
                return;
            }
            Stmt::AugAssign(sum) if sum.op == Operator::Add => {
                self.visit_expr(&sum.target);
                self.visit_operand(&sum.value);
                return;
            }
            Stmt::Expr(stmt) => {
                if let Expr::Call(call) = &*stmt.value {
                    match (last_name(&call.func), &*call.arguments.args) {
                        (Some("assertIsNotNone"), [value, ..]) => self.note_handled([value]),
                        (Some("assertEqual"), [left, right, ..]) => self.note_expected(left, right),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'f Expr) {
        if let Some(module) = module_of(expr)
            && !self.is_from_standard_library(module)
        {
            self.found.push(expr);
        }
        match expr {
            Expr::Named(named) => self.note_name(&named.target, &named.value),
            // Comparing with `None` is what the rule asks for.
            Expr::Compare(_) => {
                let value = compared_with_none(expr).map(|(value, _)| value);
                if let Some(Expr::Named(named)) = value {
                    self.note_name(&named.target, &named.value);
                }
                let value = value.map(|value| match value {
                    Expr::Named(named) => &*named.value,
                    _ => value,
                });
                if let Some(module) = value.and_then(module_of) {
                    self.visit_expr(module);
                    return;
                }
            }
            // In `m.__file__ is not None and f(m.__file__)`, the second part only runs for a real file.
            Expr::BoolOp(all) if all.op == BoolOp::And => {
                let outside = self.handled.clone();
                for value in &all.values {
                    let start = self.found.len();
                    self.visit_expr(value);
                    // The value itself becomes the result, which is false for `None`.
                    if module_of(value).is_none() {
                        self.drop_handled(start);
                    }
                    if compared_with_none(value).is_some() || module_of(value).is_some() {
                        self.note_handled(proven(value));
                    }
                }
                self.handled = outside;
                return;
            }
            // `None` has no attributes but those that every value has, such as `__class__`.
            Expr::Attribute(attribute) if !attribute.attr.starts_with("__") => {
                self.visit_operand(&attribute.value);
                return;
            }
            Expr::Subscript(part) => {
                self.visit_operand(&part.value);
                self.visit_expr(&part.slice);
                return;
            }
            Expr::BinOp(sum) if sum.op == Operator::Add => {
                self.visit_operand(&sum.left);
                self.visit_operand(&sum.right);
                return;
            }
            Expr::Call(call) if fails_for_none(&call.func) => {
                self.visit_expr(&call.func);
                let others = call.arguments.args.iter();
                for argument in others.filter(|argument| module_of(argument).is_none()) {
                    self.visit_expr(argument);
                }
                for keyword in &call.arguments.keywords {
                    self.visit_expr(&keyword.value);
                }
                return;
            }
            _ => {}
        }
        walk_expr(self, expr);
    }
}

/// `module` in `module.__file__` and `getattr(module, "__file__", None)`.
fn module_of(expr: &Expr) -> Option<&Expr> {
    match expr {
        Expr::Attribute(attribute) => (attribute.attr.as_str() == "__file__"
            && attribute.ctx.is_load()
            && last_name(&attribute.value) != Some("self"))
        .then_some(&*attribute.value),
        Expr::Call(call) if last_name(&call.func) == Some("getattr") => {
            let [module, name, ..] = &*call.arguments.args else {
                return None;
            };
            let name = name.as_string_literal_expr()?;
            (name.value.to_str() == "__file__").then_some(module)
        }
        _ => None,
    }
}

/// Whether this is `getattr(module, "__file__", "")`, which can hide that there is no file.
fn has_other_default(expr: &Expr) -> bool {
    expr.as_call_expr()
        .and_then(|call| call.arguments.args.get(2))
        .is_some_and(|default| !default.is_none_literal_expr())
}

/// `Path(None)` and its relatives raise, so nothing goes on as if the import had worked.
fn fails_for_none(function: &Expr) -> bool {
    matches!(
        last_name(function),
        Some(
            "Path"
                | "PurePath"
                | "abspath"
                | "realpath"
                | "relpath"
                | "dirname"
                | "basename"
                | "split"
                | "join"
                | "exists"
                | "isfile"
                | "fspath"
                | "open"
        )
    )
}

/// What is not `None` once a condition holds. With `or`, nothing is sure.
fn proven(test: &Expr) -> Vec<&Expr> {
    if matches!(test, Expr::BoolOp(all) if all.op == BoolOp::Or) {
        return Vec::new();
    }
    let value = |condition| match compared_with_none(condition) {
        Some((value, is_none)) => (!is_none).then_some(value),
        None => Some(condition),
    };
    conditions(test).into_iter().filter_map(value).collect()
}

/// What is `None` or empty whenever an `if` stops, or its `elif` or `else` does.
fn stops_when_none(branches: &StmtIf) -> Vec<&Expr> {
    let mut found = Vec::new();
    let mut test = Some(&*branches.test);
    let mut body = &branches.body;
    let mut others = branches.elif_else_clauses.iter();
    loop {
        // With `and`, there is a way past it.
        let is_and = matches!(test, Some(Expr::BoolOp(all)) if all.op == BoolOp::And);
        if stops(body) && !is_and {
            for condition in test.into_iter().flat_map(conditions) {
                match (compared_with_none(condition), condition) {
                    (Some((value, true)), _) => found.push(value),
                    (None, Expr::UnaryOp(not)) if not.op == UnaryOp::Not => {
                        found.push(&*not.operand);
                    }
                    _ => {}
                }
            }
        }
        // An `elif` is skipped when the branch before it runs, so that one has to leave.
        let leaves_before = leaves(body);
        let Some(next) = others.next() else {
            return found;
        };
        if let (Some(test), None) = (test, &next.test)
            && stops(&next.body)
        {
            found.extend(proven(test));
        }
        if !leaves_before {
            return found;
        }
        test = next.test.as_ref();
        body = &next.body;
    }
}

/// Whether a block ends by leaving, and not with a text or `True`, which could pass for success.
fn stops(body: &[Stmt]) -> bool {
    let is_claim = |value: &Expr| {
        value.is_string_literal_expr()
            || value.is_f_string_expr()
            || matches!(value, Expr::BooleanLiteral(literal) if literal.value)
            || module_of(value).is_some()
    };
    let end = body.last().and_then(Stmt::as_return_stmt);
    leaves(body) && !end.is_some_and(|end| end.value.as_deref().is_some_and(is_claim))
}

fn leaves(body: &[Stmt]) -> bool {
    match body.last() {
        Some(Stmt::Raise(_) | Stmt::Continue(_) | Stmt::Break(_) | Stmt::Return(_)) => true,
        Some(Stmt::Expr(end)) => end
            .value
            .as_call_expr()
            .is_some_and(|call| last_name(&call.func) == Some("exit")),
        _ => false,
    }
}

struct CauseFromErrorText {
    info: RuleInfo,
}

impl Rule for CauseFromErrorText {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        if ![
            "except",
            "Error",
            "Exception",
            "Warning",
            "stderr",
            "error",
            "communicate",
        ]
        .into_iter()
        .any(|word| file.mentions(word))
        {
            return;
        }
        for scope in scopes(file.module()) {
            let mut finder = TextTests {
                known: ErrorNames::of(&scope),
                report,
            };
            finder.visit_body(scope.body);
        }
    }
}

/// The names in one scope that hold a caught error, or text that comes from one.
#[derive(Default)]
struct ErrorNames<'a> {
    errors: HashSet<&'a str>,
    texts: HashSet<&'a str>,
}

impl<'a> ErrorNames<'a> {
    fn of(scope: &Scope<'a>) -> Self {
        let mut names = Self::default();
        for parameter in scope
            .functions
            .last()
            .into_iter()
            .flat_map(|own| own.parameters.iter())
        {
            if parameter.annotation().is_some_and(is_error_type) {
                names.errors.insert(parameter.name().as_str());
            }
            // Without a type it may be where the output goes, as in `stderr=subprocess.PIPE`.
            let is_text = |kind| matches!(last_name(kind), Some("str" | "bytes"));
            if parameter.name().as_str() == "stderr" && parameter.annotation().is_some_and(is_text)
            {
                names.texts.insert("stderr");
            }
        }
        let mut found = Assigned::default();
        found.visit_body(scope.body);
        names.errors.extend(found.caught);
        names.texts.extend(found.outputs);
        // A name can get its value further up in a loop, so go on until nothing is new.
        loop {
            let before = names.errors.len() + names.texts.len();
            for (target, value) in &found.values {
                if names.is_text(value) {
                    names.texts.insert(target);
                } else if names.is_error(value) {
                    names.errors.insert(target);
                }
            }
            if names.errors.len() + names.texts.len() == before {
                return names;
            }
        }
    }

    fn is_error(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(name) => self.errors.contains(name.id.as_str()),
            Expr::Attribute(attribute) => {
                // In a group, each of its `exceptions` is an error.
                matches!(
                    attribute.attr.as_str(),
                    "__cause__" | "__context__" | "exceptions"
                ) && self.is_error(&attribute.value)
            }
            Expr::BoolOp(either) => either.values.iter().any(|value| self.is_error(value)),
            Expr::If(either) => self.is_error(&either.body) || self.is_error(&either.orelse),
            // `future.exception()`. What a logger's `exception` is given is a message.
            Expr::Call(call) => {
                call.arguments.is_empty()
                    && call.func.is_attribute_expr()
                    && last_name(&call.func) == Some("exception")
            }
            _ => false,
        }
    }

    /// Whether this is the message of an error, what a program wrote to `stderr`, or made from one.
    fn is_text(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(name) => self.texts.contains(name.id.as_str()),
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == "stderr"
                    || (matches!(
                        attribute.attr.as_str(),
                        "args" | "msg" | "message" | "strerror" | "output"
                    ) && self.is_error(&attribute.value))
            }
            Expr::Subscript(part) => {
                self.is_text(&part.value) || (is_communicate(&part.value) && is_one(&part.slice))
            }
            Expr::BinOp(both) => {
                self.is_text(&both.left)
                    || self.is_text(&both.right)
                    || (both.op == Operator::Mod && self.is_error(&both.right))
            }
            Expr::BoolOp(either) => either.values.iter().any(|value| self.is_text(value)),
            Expr::If(either) => self.is_text(&either.body) || self.is_text(&either.orelse),
            Expr::Named(named) => self.is_text(&named.value),
            Expr::Await(awaited) => self.is_text(&awaited.value),
            Expr::FString(string) => string.value.elements().any(|element| match element {
                InterpolatedStringElement::Interpolation(part) => {
                    self.is_text(&part.expression) || self.is_error(&part.expression)
                }
                InterpolatedStringElement::Literal(_) => false,
            }),
            Expr::ListComp(list) => self.is_text(&list.elt),
            Expr::Generator(each) => self.is_text(&each.elt),
            Expr::Call(call) => self.is_text_call(call),
            _ => false,
        }
    }

    /// `describe(error)` and `report.error`, which may be text or something else.
    fn is_about_error(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call(call) => {
                // `check_output(command, stderr=sys.stderr)` says where a program writes to.
                let is_stream = |value: &Expr| {
                    value.as_attribute_expr().is_some_and(|part| {
                        part.value
                            .as_name_expr()
                            .is_some_and(|from| from.id == "sys")
                    })
                };
                let named = call.arguments.keywords.iter();
                let named = named
                    .filter(|each| {
                        each.arg
                            .as_ref()
                            .is_none_or(|name| name.as_str() != "stderr")
                    })
                    .map(|each| &each.value)
                    .filter(|value| !is_stream(value));
                let mut arguments = call.arguments.args.iter().chain(named);
                let is_known = |value: &Expr| {
                    (value.is_name_expr() || value.is_attribute_expr())
                        && (self.is_error(value) || self.is_text(value))
                };
                // `clean(p.stderr or "")`
                let is_either = |value: &Expr| match value {
                    Expr::BoolOp(either) => either.values.iter().any(is_known),
                    _ => is_known(value),
                };
                // One level is enough. Going deeper takes twice as long with each level.
                arguments.any(|value| match value {
                    Expr::Call(inner) => {
                        // `clean((p.stderr or "").strip())`
                        let is_changed = inner.func.as_attribute_expr().is_some_and(|method| {
                            is_text_change(&method.attr) && is_either(&method.value)
                        });
                        is_changed
                            || inner
                                .arguments
                                .args
                                .iter()
                                .any(|value| self.is_error(value))
                    }
                    _ => is_either(value),
                })
            }
            Expr::Attribute(attribute) => attribute.attr.as_str() == "error",
            _ => false,
        }
    }

    /// `error.reason`, which may be another error, or a code such as `"CERTIFICATE_VERIFY_FAILED"`.
    /// It is only a text to look for words in when the code makes one of it.
    fn is_reason(&self, value: &Expr) -> bool {
        value
            .as_attribute_expr()
            .is_some_and(|part| part.attr.as_str() == "reason" && self.is_error(&part.value))
    }

    fn is_text_call(&self, call: &ExprCall) -> bool {
        let takes = |is_it: &dyn Fn(&Expr) -> bool| call.arguments.args.iter().any(is_it);
        match (&*call.func, last_name(&call.func)) {
            (_, Some("format_exc" | "format_exception" | "format_exception_only")) => true,
            (Expr::Name(_), Some("str" | "repr")) => {
                takes(&|value| self.is_error(value) || self.is_text(value) || self.is_reason(value))
            }
            (Expr::Attribute(_), Some("format"))
                if takes(&|value| self.is_error(value) || self.is_text(value)) =>
            {
                true
            }
            (Expr::Attribute(_), Some("join")) => takes(&|value| self.is_text(value)),
            // `text.lower()`, `text.splitlines()`. What `text.find()` gives is not text.
            (Expr::Attribute(method), Some(name)) => {
                let is_known =
                    !is_search(name) && !is_text_test(name) && self.is_text(&method.value);
                is_known || (is_text_change(name) && self.is_about_error(&method.value))
            }
            _ => false,
        }
    }
}

/// Methods that only text has, so what they are called on is text.
fn is_text_change(method: &str) -> bool {
    matches!(
        method,
        "lower" | "upper" | "casefold" | "strip" | "splitlines" | "decode"
    )
}

/// An error class, by its name: `OSError`, `subprocess.CalledProcessError | None`.
fn is_error_type(annotation: &Expr) -> bool {
    match annotation {
        Expr::BinOp(union) => is_error_type(&union.left) || is_error_type(&union.right),
        Expr::Subscript(generic) => {
            last_name(&generic.value) == Some("Optional") && is_error_type(&generic.slice)
        }
        // `"OSError | None"`, but not `"Result[int, OSError | None]"`
        Expr::StringLiteral(quoted) => {
            let text = quoted.value.to_str();
            !text.contains('[') && text.split('|').any(names_error)
        }
        _ => last_name(annotation).is_some_and(names_error),
    }
}

fn names_error(name: &str) -> bool {
    ["Error", "Exception", "Warning"]
        .iter()
        .any(|end| name.trim().ends_with(end))
}

/// Every name that gets a value in a scope, and every caught error with a name.
#[derive(Default)]
struct Assigned<'a> {
    values: Vec<(&'a str, &'a Expr)>,
    caught: Vec<&'a str>,
    /// The names for what a program wrote to `stderr`: `err` in `out, err = process.communicate()`.
    outputs: Vec<&'a str>,
}

impl<'a> Assigned<'a> {
    fn add(&mut self, target: &'a Expr, value: &'a Expr) {
        match (target, value) {
            (Expr::Name(name), _) => self.values.push((name.id.as_str(), value)),
            (Expr::Tuple(targets), Expr::Tuple(values)) if targets.len() == values.len() => {
                for (target, value) in targets.iter().zip(values) {
                    self.add(target, value);
                }
            }
            (Expr::Tuple(targets), _) if is_communicate(value) => {
                if let [_, Expr::Name(name)] = &*targets.elts {
                    self.outputs.push(name.id.as_str());
                }
            }
            _ => {}
        }
    }

    /// The names in `case text` and, when the subject is written as a tuple too, in `case (1, text)`.
    fn add_pattern(&mut self, pattern: &'a Pattern, value: &'a Expr) {
        match (pattern, value) {
            (Pattern::MatchAs(named), _) => {
                let name = named.name.as_ref();
                self.values.extend(name.map(|name| (name.as_str(), value)));
            }
            (Pattern::MatchSequence(all), Expr::Tuple(values))
                if all.patterns.len() == values.len()
                    && !all.patterns.iter().any(Pattern::is_match_star) =>
            {
                for (pattern, value) in all.patterns.iter().zip(values) {
                    self.add_pattern(pattern, value);
                }
            }
            _ => {}
        }
    }
}

fn is_one(index: &Expr) -> bool {
    index
        .as_number_literal_expr()
        .and_then(|number| number.value.as_int()?.as_u8())
        == Some(1)
}

/// `process.communicate()`, or with `await` and a time limit around it.
fn is_communicate(value: &Expr) -> bool {
    match value {
        Expr::Await(awaited) => is_communicate(&awaited.value),
        Expr::Call(call) => match last_name(&call.func) {
            Some("communicate") => true,
            Some("wait_for") => call.arguments.args.first().is_some_and(is_communicate),
            _ => false,
        },
        _ => false,
    }
}

impl<'a> Visitor<'a> for Assigned<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(_) => return,
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    self.add(target, &assign.value);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.add(&assign.target, value);
                }
            }
            Stmt::AugAssign(assign) => self.add(&assign.target, &assign.value),
            Stmt::For(each) => self.add(&each.target, &each.iter),
            // `case text if "busy" in text:` gives the subject another name.
            Stmt::Match(choice) => {
                for case in &choice.cases {
                    self.add_pattern(&case.pattern, &choice.subject);
                }
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Named(named) = expr {
            self.add(&named.target, &named.value);
        }
        walk_expr(self, expr);
    }

    fn visit_comprehension(&mut self, each: &'a Comprehension) {
        self.add(&each.target, &each.iter);
        walk_comprehension(self, each);
    }

    fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
        let ExceptHandler::ExceptHandler(inner) = handler;
        self.caught.extend(inner.name.as_deref());
        walk_except_handler(self, handler);
    }
}

const GUESSED: &str = "this decides by the words of an error, or of what a program wrote to stderr";

/// Reports where a scope looks for words in the text of an error.
struct TextTests<'a, 'r> {
    known: ErrorNames<'a>,
    report: &'r mut Reporter,
}

impl<'a> Visitor<'a> for TextTests<'a, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        // A test may check what an error says. It decides nothing.
        if matches!(stmt, Stmt::FunctionDef(_) | Stmt::Assert(_)) {
            return;
        }
        if let Stmt::Match(choice) = stmt
            && choice.cases.iter().any(|case| has_words(&case.pattern))
            && self.known.is_text(&choice.subject)
        {
            self.report.report(&*choice.subject, GUESSED);
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let guesses = match expr {
            Expr::Compare(compare) => self.known.is_word_test(compare),
            Expr::Call(call) => {
                // `self.assertIn("x", str(error))` is a test as well.
                if last_name(&call.func).is_some_and(|name| name.starts_with("assert")) {
                    return;
                }
                self.known.is_word_search(call)
            }
            _ => false,
        };
        if guesses {
            self.report.report(expr, GUESSED);
        }
        walk_expr(self, expr);
    }
}

impl ErrorNames<'_> {
    fn is_word_test(&self, compare: &ExprCompare) -> bool {
        let ([operator], [left, right]) = (&*compare.ops, &*compare.operands) else {
            return false;
        };
        match operator {
            CmpOp::In | CmpOp::NotIn => {
                let list = match right {
                    Expr::Tuple(list) => &*list.elts,
                    Expr::List(list) => &*list.elts,
                    Expr::Set(list) => &*list.elts,
                    _ => &[],
                };
                (self.is_text(right) && !is_blank(left))
                    || (list.iter().any(is_words) && self.is_message(left))
            }
            CmpOp::Eq | CmpOp::NotEq => {
                (is_words(left) && self.is_message(right))
                    || (is_words(right) && self.is_message(left))
            }
            _ => false,
        }
    }

    /// Text that could be a whole message. A plain `stderr` compared with a word is more likely an
    /// option, as in `self.stderr == "inherit"`.
    fn is_message(&self, expr: &Expr) -> bool {
        !(expr.is_attribute_expr() && last_name(expr) == Some("stderr")) && self.is_text(expr)
    }

    fn is_word_search(&self, call: &ExprCall) -> bool {
        let Expr::Attribute(method) = &*call.func else {
            return false;
        };
        let mut arguments = call.arguments.args.iter();
        // The text is what `re.search("x", text)` and `PATTERN.search(text)` are given.
        let is_about_words = !arguments.clone().next().is_some_and(is_blank);
        (is_text_test(&method.attr) && is_about_words && self.is_text(&method.value))
            || (is_search(&method.attr) && arguments.any(|value| self.is_text(value)))
    }
}

fn is_text_test(method: &str) -> bool {
    matches!(
        method,
        "startswith" | "endswith" | "find" | "rfind" | "index" | "rindex" | "count"
    )
}

fn is_search(method: &str) -> bool {
    matches!(
        method,
        "search" | "match" | "fullmatch" | "findall" | "finditer"
    )
}

/// `case "busy":`, also as one of several, as in `case "busy" | "locked":`.
fn has_words(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::MatchValue(value) => is_words(&value.value),
        Pattern::MatchOr(either) => either.patterns.iter().any(has_words),
        Pattern::MatchSequence(all) => all.patterns.iter().any(has_words),
        Pattern::MatchAs(named) => named.pattern.as_deref().is_some_and(has_words),
        _ => false,
    }
}

fn is_words(expr: &Expr) -> bool {
    (expr.is_string_literal_expr() || expr.is_bytes_literal_expr()) && !is_blank(expr)
}

/// Text without words in it, such as `""`, `"\n"` and `"."`.
fn is_blank(expr: &Expr) -> bool {
    match expr {
        Expr::StringLiteral(text) => !text.value.to_str().contains(char::is_alphanumeric),
        Expr::BytesLiteral(text) => !text.value.bytes().any(|byte| byte.is_ascii_alphanumeric()),
        _ => false,
    }
}

struct NumberForUnknown {
    info: RuleInfo,
}

impl Rule for NumberForUnknown {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        for scope in scopes(file.module()) {
            let body = scope.body;
            MadeUpNumbers {
                file,
                scope,
                report,
            }
            .visit_body(body);
        }
    }
}

struct MadeUpNumbers<'a, 'r> {
    file: &'r FileContext<'a>,
    scope: Scope<'a>,
    report: &'r mut Reporter,
}

impl<'a> MadeUpNumbers<'a, '_> {
    /// Whether `None` says that the caller left this out: `def f(width=None)`.
    fn is_left_out(&self, expr: &Expr) -> bool {
        let Some(name) = expr.as_name_expr() else {
            return false;
        };
        for function in self.scope.functions.iter().rev() {
            if let Some(parameter) = function.parameters.find(&name.id) {
                let default = parameter.default.as_deref();
                return default.is_some_and(Expr::is_none_literal_expr);
            }
            if function.sets(&name.id) {
                return false;
            }
        }
        false
    }

    /// Whether the value may be `None` because something is missing.
    fn may_be_missing(&self, value: &Expr) -> bool {
        !is_never_none(value) && !is_change(value) && !self.is_left_out(value)
    }

    fn tests_unknown(&self, test: &Expr, for_none: bool) -> bool {
        conditions(test)
            .into_iter()
            .filter_map(compared_with_none)
            .any(|(value, is_none)| is_none == for_none && !self.is_left_out(value))
    }

    /// The text of what a condition tests by truth alone: `x` in `if x` and, for what is missing,
    /// in `if not x`. An empty value may be fine, so this counts only where the value itself is
    /// what the code goes on with otherwise, which makes it another way to write `x or 0`.
    fn tested_by_truth(&self, test: &Expr, for_missing: bool) -> Vec<&'a str> {
        conditions(test)
            .into_iter()
            .filter_map(|condition| {
                let (value, is_missing) = match condition {
                    Expr::UnaryOp(not) if not.op == UnaryOp::Not => (&*not.operand, true),
                    _ => (condition, false),
                };
                let name = value.as_named_expr().map_or(value, |named| &named.target);
                (is_missing == for_missing && self.may_be_missing(value))
                    .then(|| self.file.text(name))
            })
            .collect()
    }

    fn report_in(&mut self, value: &Expr) {
        // A choice that tests for a missing value itself is read where it stands.
        let is_read_as_choice = value
            .as_if_expr()
            .is_some_and(|choice| self.for_missing(choice).is_some());
        if is_number(value) && !is_read_as_choice {
            self.report
                .report(value, "a missing value becomes a number that looks real");
        }
    }

    /// What a choice gives for a missing value: `0` in `0 if x is None else x`.
    fn for_missing<'e>(&self, choice: &'e ExprIf) -> Option<&'e Expr> {
        let is_for_missing = |for_missing, other: &Expr| {
            self.tests_unknown(&choice.test, for_missing)
                || self
                    .tested_by_truth(&choice.test, for_missing)
                    .contains(&self.file.text(other))
        };
        if is_for_missing(true, &choice.orelse) {
            Some(&choice.body)
        } else if is_for_missing(false, &choice.body) {
            Some(&choice.orelse)
        } else {
            None
        }
    }

    /// What a statement returns, or puts into its targets.
    fn outcome(stmt: &Stmt) -> Option<(&[Expr], &Expr)> {
        match stmt {
            Stmt::Return(end) => Some((&[], end.value.as_deref()?)),
            Stmt::Assign(assign) => Some((&assign.targets, &assign.value)),
            Stmt::AnnAssign(assign) => {
                Some((slice::from_ref(&*assign.target), assign.value.as_deref()?))
            }
            _ => None,
        }
    }

    /// Reads the branch of an `if` that runs when something is missing. `next` is the statement
    /// after the whole `if`.
    fn read_branch(
        &mut self,
        branches: &StmtIf,
        for_missing: bool,
        body: &[Stmt],
        next: Option<&Stmt>,
    ) {
        if self.tests_unknown(&branches.test, for_missing) {
            for (_, value) in body.iter().filter_map(Self::outcome) {
                self.report_in(value);
            }
            return;
        }
        let file = self.file;
        let tested = self.tested_by_truth(&branches.test, for_missing);
        if tested.is_empty() {
            return;
        }
        let other = match &*branches.elif_else_clauses {
            // `if not x: return 0`, and then `return x`
            [] => next
                .filter(|next| next.is_return_stmt())
                .map(slice::from_ref),
            [_] if !for_missing => Some(&*branches.body),
            [clause] if clause.test.is_none() => Some(&*clause.body),
            _ => None,
        };
        // Where the tested value goes when it is there.
        let mut is_returned = false;
        let mut kept = HashSet::new();
        for (targets, value) in other.into_iter().flatten().filter_map(Self::outcome) {
            if tested.contains(&file.text(value)) {
                is_returned |= targets.is_empty();
                kept.extend(targets.iter().map(|target| file.text(target)));
            }
        }
        if branches.elif_else_clauses.is_empty() {
            // `if not x: x = 0`
            kept.extend(tested);
        }
        for (targets, value) in body.iter().filter_map(Self::outcome) {
            let is_stand_in = if targets.is_empty() {
                is_returned
            } else {
                targets
                    .iter()
                    .any(|target| kept.contains(file.text(target)))
            };
            if is_stand_in {
                self.report_in(value);
            }
        }
    }
}

impl<'a> Visitor<'a> for MadeUpNumbers<'a, '_> {
    fn visit_body(&mut self, body: &'a [Stmt]) {
        for (index, stmt) in body.iter().enumerate() {
            if let Stmt::If(branches) = stmt {
                self.read_branch(branches, true, &branches.body, body.get(index + 1));
                if let [clause] = &*branches.elif_else_clauses
                    && clause.test.is_none()
                {
                    self.read_branch(branches, false, &clause.body, None);
                }
            }
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if !stmt.is_function_def_stmt() {
            walk_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::If(choice) => {
                if let Some(value) = self.for_missing(choice) {
                    self.report_in(value);
                }
            }
            Expr::BoolOp(either) if either.op == BoolOp::Or => {
                if let [values @ .., last] = &*either.values
                    && values.iter().all(|value| self.may_be_missing(value))
                {
                    self.report_in(last);
                }
            }
            Expr::Lambda(lambda) => {
                let outside = self.scope.functions.len();
                let parameters = lambda.parameters.as_deref();
                self.scope
                    .functions
                    .extend(parameters.map(|parameters| Function {
                        parameters,
                        body: &[],
                    }));
                walk_expr(self, expr);
                self.scope.functions.truncate(outside);
                return;
            }
            _ => {}
        }
        walk_expr(self, expr);
    }
}

/// A condition or a calculation, which is never `None`. In `x and 1 or 0` the first part only chooses.
fn is_never_none(expr: &Expr) -> bool {
    match expr {
        Expr::Compare(_) | Expr::UnaryOp(_) | Expr::BinOp(_) => true,
        Expr::BoolOp(both) => both.op == BoolOp::And && both.values.last().is_some_and(is_number),
        Expr::Call(call) => call.func.as_name_expr().is_some_and(|name| {
            matches!(name.id.as_str(), "len" | "sum" | "int" | "float" | "abs")
        }),
        _ => false,
    }
}

/// `items.append(x)` and the like, which give `None` whatever happens.
fn is_change(expr: &Expr) -> bool {
    expr.as_call_expr().is_some_and(|call| {
        call.func.is_attribute_expr()
            && matches!(
                last_name(&call.func),
                Some("append" | "extend" | "insert" | "add" | "update" | "clear")
            )
    })
}

fn is_number(expr: &Expr) -> bool {
    match expr {
        Expr::NumberLiteral(_) => true,
        Expr::UnaryOp(unary) => unary.op == UnaryOp::USub && is_number(&unary.operand),
        Expr::If(either) => is_number(&either.body) || is_number(&either.orelse),
        _ => false,
    }
}
