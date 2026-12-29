//! Text that is read or written without saying which encoding it is in.

use guardlint_core::ast::{Expr, ExprCall, PythonVersion};
use guardlint_core::{
    FileContext, Reporter, Resolution, Rule, RuleInfo, Target, UnknownObject, Use,
};

use crate::{describe, off_by_default};

/// When a call handles text. Unpacked arguments may change that, but only count where text is what
/// it handles otherwise: nothing in `run(command, **options)` hints at text.
#[derive(Clone, Copy)]
enum Text {
    Always,
    /// When the mode, at this position, has no `b`. It has none when the mode is left out.
    UnlessBinary(usize),
    /// When a mode is given, at this position, and has no `b`.
    IfModeHasNoB(usize),
    /// When a mode is given, at this position, and has a `t`.
    IfModeHasT(usize),
    /// When `text` or one of the older ways to ask for it is set.
    IfAsked,
    /// When there is a `filename`.
    IfNamed,
}

/// Where a function takes an encoding.
struct Opener {
    name: &'static str,
    text: Text,
    /// The position of `encoding`, or `None` when it can only be given by name.
    encoding: Option<usize>,
}

const fn opener(name: &'static str, text: Text, encoding: Option<usize>) -> Opener {
    Opener {
        name,
        text,
        encoding,
    }
}

/// What gives an `EncodingWarning` under `python -X warn_default_encoding`, apart from a few that are rare.
const OPENERS: &[Opener] = &[
    opener("builtins.open", Text::UnlessBinary(1), Some(3)),
    opener("io.open", Text::UnlessBinary(1), Some(3)),
    opener("pathlib.Path.open", Text::UnlessBinary(0), Some(2)),
    opener("pathlib.Path.read_text", Text::Always, Some(0)),
    opener("pathlib.Path.write_text", Text::Always, Some(1)),
    opener("os.fdopen", Text::UnlessBinary(1), Some(3)),
    opener("codecs.open", Text::UnlessBinary(1), Some(2)),
    opener("io.TextIOWrapper", Text::Always, Some(1)),
    opener("gzip.open", Text::IfModeHasT(1), Some(3)),
    opener("bz2.open", Text::IfModeHasT(1), Some(3)),
    opener("lzma.open", Text::IfModeHasT(1), None),
    opener("tempfile.TemporaryFile", Text::IfModeHasNoB(0), Some(2)),
    opener(
        "tempfile.NamedTemporaryFile",
        Text::IfModeHasNoB(0),
        Some(2),
    ),
    opener(
        "tempfile.SpooledTemporaryFile",
        Text::IfModeHasNoB(1),
        Some(3),
    ),
    opener("subprocess.run", Text::IfAsked, None),
    opener("subprocess.Popen", Text::IfAsked, None),
    opener("subprocess.call", Text::IfAsked, None),
    opener("subprocess.check_call", Text::IfAsked, None),
    opener("subprocess.check_output", Text::IfAsked, None),
    opener("logging.basicConfig", Text::IfNamed, None),
    opener("logging.FileHandler", Text::Always, Some(2)),
    opener("logging.handlers.WatchedFileHandler", Text::Always, Some(2)),
    opener(
        "logging.handlers.RotatingFileHandler",
        Text::Always,
        Some(4),
    ),
    opener(
        "logging.handlers.TimedRotatingFileHandler",
        Text::Always,
        Some(4),
    ),
    opener("configparser.RawConfigParser.read", Text::Always, Some(1)),
];

pub(super) struct DefaultEncoding {
    info: RuleInfo,
    targets: Vec<Target>,
}

impl DefaultEncoding {
    pub(super) fn new() -> Self {
        let info = off_by_default(describe(
            "no-default-encoding",
            "Bans reading or writing text without saying which encoding it is in.",
            "Pass `encoding=\"utf-8\"`. If another program writes or reads the text, such as one that \
             `subprocess` runs, name the encoding which that program uses. If it really is the system's own, \
             say so with `encoding=\"locale\"`, which Python has since 3.10. For data that is not text, use \
             bytes. `encoding=None` is the same as leaving it out, and `errors=\"ignore\"` or \
             `errors=\"replace\"` only hides that the encoding is wrong.",
            &[
                "open('a.txt')",
                "open('a.txt', 'w', encoding=None)",
                "from pathlib import Path\ndef load(folder: Path) -> str:\n    return (folder / 'a.txt').read_text()",
                "from pathlib import Path\nPath('a.txt').write_text('x')",
                "from pathlib import Path\nfor path in Path().glob('*.txt'):\n    path.open()",
                "def load(path):\n    return path.read_text()",
                "def f(mode: str):\n    open('a.txt', mode)",
                "def f(**options):\n    open('a.txt', **options)",
                "import os\nos.fdopen(3, 'w')",
                "import io, sys\nio.TextIOWrapper(sys.stdin.buffer)",
                "import gzip\ngzip.open('a.gz', 'rt')",
                "import tempfile\ntempfile.NamedTemporaryFile('w')",
                "import subprocess\nsubprocess.run(['ls'], capture_output=True, text=True)",
                "import subprocess\ndef f(text: bool):\n    subprocess.run(['ls'], text=text)",
                "import logging\nlogging.FileHandler('a.log')",
                "import logging\nlogging.basicConfig(filename='a.log')",
                "import configparser\nconfigparser.ConfigParser().read('a.ini')",
            ],
            &[
                "open('a.txt', encoding='utf-8')",
                "open('a.txt', 'r', -1, 'utf-8')",
                "open('a.bin', 'rb')",
                "from pathlib import Path\nPath('a.txt').read_text('utf-8')",
                "from pathlib import Path\nPath('a.txt').write_text('x', encoding='locale')",
                "from pathlib import Path\nPath('a.bin').open('wb')",
                "import gzip\ngzip.open('a.gz')",
                "import tempfile\ntempfile.NamedTemporaryFile()",
                "import subprocess\nsubprocess.run(['ls'], capture_output=True)",
                "import subprocess\nsubprocess.run(['ls'], text=True, encoding='utf-8')",
                "import subprocess\ndef f(**options):\n    subprocess.run(['ls'], **options)",
                "import logging\nlogging.basicConfig(level=logging.INFO)",
                "def open(name): ...\nopen('a.txt')",
            ],
        ));
        Self {
            info: RuleInfo {
                until_python: Some(PythonVersion::PY315),
                ..info
            },
            targets: OPENERS.iter().map(target).collect(),
        }
    }
}

/// Many classes have an `open` or a `read`, but hardly any other than paths a `read_text`.
fn target(opener: &Opener) -> Target {
    let unknown = if opener.name.ends_with("_text") {
        UnknownObject::Likely
    } else {
        UnknownObject::Ignore
    };
    Target {
        unknown,
        ..Target::new(opener.name)
    }
}

impl Rule for DefaultEncoding {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        let Some(call) = found.call else {
            return;
        };
        let Some(opener) = OPENERS
            .iter()
            .find(|opener| opener.name == found.target.name)
        else {
            return;
        };
        let (encoding, is_text) = (has_encoding(call, opener), is_text(call, opener.text));
        if encoding == Some(true) || is_text == Some(false) {
            return;
        }
        let name = opener.name.rsplit('.').next().unwrap_or_default();
        let message =
            format!("`{name}` gets no encoding, so it uses the one of the system it runs on");
        let doubt = if !found.resolution.is_certain() {
            match found.resolution {
                Resolution::MixedIn => {
                    "if this is a path: this class doesn't define it, but one that inherits from it may \
                     have it"
                }
                Resolution::SomeTypes => "if this is a path: it may be of another type",
                Resolution::Protocol => {
                    "if this is a path, which fits the Protocol that the object is typed as"
                }
                _ => "if this is a path: the object has no known type",
            }
        } else if encoding.is_none() {
            "unless the unpacked arguments say otherwise"
        } else if is_text.is_none() {
            "if it handles text: that depends on a value that is not written here"
        } else {
            report.report(found.range, message);
            return;
        };
        report.report_possible(found.range, format!("{message}, {doubt}"));
    }
}

/// Whether a call says which encoding to use. `None` when it may be in unpacked arguments.
fn has_encoding(call: &ExprCall, opener: &Opener) -> Option<bool> {
    match argument(call, "encoding", opener.encoding) {
        Argument::Given(value) => Some(!value.is_none_literal_expr()),
        Argument::Missing => Some(false),
        Argument::Unclear => None,
    }
}

/// Whether a call handles text. `None` when that depends on a value that is not written there.
fn is_text(call: &ExprCall, text: Text) -> Option<bool> {
    let mode = |position, default, is_text: fn(&str) -> bool| {
        let Argument::Given(mode) = argument(call, "mode", Some(position)) else {
            return Some(default);
        };
        Some(is_text(mode.as_string_literal_expr()?.value.to_str()))
    };
    match text {
        Text::Always => Some(true),
        Text::UnlessBinary(position) => mode(position, true, |mode| !mode.contains('b')),
        Text::IfModeHasNoB(position) => mode(position, false, |mode| !mode.contains('b')),
        Text::IfModeHasT(position) => mode(position, false, |mode| mode.contains('t')),
        Text::IfAsked => {
            let asked = ["text", "universal_newlines", "errors"]
                .map(|name| is_set(&argument(call, name, None)));
            if asked.contains(&Some(true)) {
                Some(true)
            } else if asked.contains(&None) {
                None
            } else {
                Some(false)
            }
        }
        // Whatever the value is, it is there to be the name of a file.
        Text::IfNamed => Some(matches!(
            argument(call, "filename", None),
            Argument::Given(name) if !name.is_none_literal_expr()
        )),
    }
}

/// Whether an argument has a value that counts as true. `None` when it is not written there.
fn is_set(argument: &Argument) -> Option<bool> {
    match argument {
        Argument::Given(Expr::BooleanLiteral(literal)) => Some(literal.value),
        Argument::Given(Expr::StringLiteral(literal)) => Some(!literal.value.is_empty()),
        Argument::Given(Expr::NoneLiteral(_)) | Argument::Missing | Argument::Unclear => {
            Some(false)
        }
        Argument::Given(_) => None,
    }
}

enum Argument<'a> {
    Given(&'a Expr),
    Missing,
    /// It may be in `*args` or `**kwargs`.
    Unclear,
}

fn argument<'a>(call: &'a ExprCall, name: &str, position: Option<usize>) -> Argument<'a> {
    let arguments = &call.arguments;
    let given = match position {
        Some(position) => arguments.find_argument_value(name, position),
        None => arguments.find_keyword(name).map(|keyword| &keyword.value),
    };
    if let Some(value) = given {
        return Argument::Given(value);
    }
    let is_unpacked = arguments
        .keywords
        .iter()
        .any(|keyword| keyword.arg.is_none())
        || position.is_some() && arguments.args.iter().any(Expr::is_starred_expr);
    if is_unpacked {
        Argument::Unclear
    } else {
        Argument::Missing
    }
}
