//! Reads files the way Python does, for guardlint's own use and for ty's.

use std::io::{Error, ErrorKind, Result};
use std::sync::LazyLock;

use encoding_rs::{Encoding, ISO_2022_JP};
use regex::bytes::Regex;
use ruff_db::system::walk_directory::WalkDirectoryBuilder;
use ruff_db::system::{
    Command, CommandExecutor, DirectoryEntry, Metadata, OsSystem, System, SystemPath,
    SystemPathBuf, SystemVirtualPath, WhichResult, WritableSystem,
};
use ruff_notebook::{Notebook, NotebookError};
use ruff_python_parser::Mode;
use ruff_python_parser::lexer::lex;

use crate::TokenKind;

/// How many operators may be inside each other, as each `+` in `a + b + c` is. Python can't
/// compile that many either. Reading such code takes more stack for each level, and running out
/// can't be caught.
const MAX_DEPTH: usize = 10_000;

/// How many brackets and indented blocks may be inside each other. Each takes far more stack than
/// an operator. Python stops at 200 brackets and 100 blocks.
const MAX_OPEN: usize = 1_000;

/// Enough stack for code within both limits, for every thread that reads any.
pub const STACK_SIZE: usize = 64 * 1024 * 1024;

/// The operating system's files, decoded as they declare, without those that nest too deeply.
#[derive(Debug, Clone)]
pub(crate) struct PythonFiles(OsSystem);

impl PythonFiles {
    pub(crate) fn new(folder: impl AsRef<SystemPath>) -> Self {
        Self(OsSystem::new(folder))
    }
}

impl System for PythonFiles {
    fn read_to_string(&self, path: &SystemPath) -> Result<String> {
        let source = decode(std::fs::read(path.as_std_path())?)?;
        if let Some(line) = too_deep(&source) {
            return Err(invalid(format!(
                "the code on line {line} is nested too deeply"
            )));
        }
        Ok(source)
    }

    // Everything else is as it was.
    fn path_metadata(&self, path: &SystemPath) -> Result<Metadata> {
        self.0.path_metadata(path)
    }
    fn canonicalize_path(&self, path: &SystemPath) -> Result<SystemPathBuf> {
        self.0.canonicalize_path(path)
    }
    fn is_same_file(&self, first: &SystemPath, second: &SystemPath) -> Result<bool> {
        self.0.is_same_file(first, second)
    }
    fn which(&self, name: &str) -> WhichResult {
        self.0.which(name)
    }
    fn run_command(&self, command: Command) -> Result<std::process::Output> {
        self.0.run_command(command)
    }
    fn command_executor(&self) -> Option<&dyn CommandExecutor> {
        self.0.command_executor()
    }
    fn read_to_notebook(&self, path: &SystemPath) -> std::result::Result<Notebook, NotebookError> {
        self.0.read_to_notebook(path)
    }
    fn read_virtual_path_to_string(&self, path: &SystemVirtualPath) -> Result<String> {
        self.0.read_virtual_path_to_string(path)
    }
    fn read_virtual_path_to_notebook(
        &self,
        path: &SystemVirtualPath,
    ) -> std::result::Result<Notebook, NotebookError> {
        self.0.read_virtual_path_to_notebook(path)
    }
    fn path_exists(&self, path: &SystemPath) -> bool {
        self.0.path_exists(path)
    }
    fn current_directory(&self) -> &SystemPath {
        self.0.current_directory()
    }
    fn user_config_directory(&self) -> Option<SystemPathBuf> {
        self.0.user_config_directory()
    }
    fn cache_dir(&self) -> Option<SystemPathBuf> {
        self.0.cache_dir()
    }
    fn read_directory<'a>(
        &'a self,
        path: &SystemPath,
    ) -> Result<Box<dyn Iterator<Item = Result<DirectoryEntry>> + 'a>> {
        self.0.read_directory(path)
    }
    fn walk_directory(&self, path: &SystemPath) -> WalkDirectoryBuilder {
        self.0.walk_directory(path)
    }
    fn env_var(&self, name: &str) -> std::result::Result<String, std::env::VarError> {
        self.0.env_var(name)
    }
    fn as_writable(&self) -> Option<&dyn WritableSystem> {
        self.0.as_writable()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn dyn_clone(&self) -> Box<dyn System> {
        Box::new(self.clone())
    }
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

/// See <https://docs.python.org/3/reference/lexical_analysis.html#encoding-declarations>.
fn declared_encoding(bytes: &[u8]) -> Option<String> {
    static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x-u)\A (?: [\ \t\f]* (?:\#[^\r\n]*)? (?:\r\n|\r|\n) )?
              [\ \t\f]* \#[^\r\n]*? coding[:=][\ \t]*([-_.a-zA-Z0-9]+)",
        )
        .expect("the pattern is valid")
    });
    // The first line wins when both have one.
    let first = bytes.split(|&byte| byte == b'\n' || byte == b'\r').next()?;
    let found = DECLARATION
        .captures(first)
        .or_else(|| DECLARATION.captures(bytes))?;
    String::from_utf8(found[1].to_vec()).ok()
}

/// The encoding that Python means by `name`. `None` for UTF-8, and for one that is not supported.
fn encoding(name: &str) -> Option<&'static Encoding> {
    let name = name.to_lowercase();
    let short = name.replace(['-', '_'], "");
    let label = match short.as_str() {
        "cp932" | "ms932" | "mskanji" | "shiftjis" | "sjis" => "shift_jis",
        "cp936" | "ms936" => "gbk",
        "cp949" | "ms949" | "uhc" | "euckr" => "euc-kr",
        "cp950" | "ms950" => "big5",
        "eucjp" | "ujis" => "euc-jp",
        "iso2022jp" => "iso-2022-jp",
        "latin9" => "iso-8859-15",
        "macroman" => "macintosh",
        "maccyrillic" => "x-mac-cyrillic",
        // The web reads it as another encoding. Python reads only bytes below 128, as UTF-8 does.
        "ascii" | "usascii" => return None,
        _ => &name.replace('_', "-"),
    };
    Encoding::for_label(label.as_bytes()).filter(|found| {
        *found != encoding_rs::UTF_8 && (found.is_ascii_compatible() || *found == ISO_2022_JP)
    })
}

/// Whether Python means Latin-1 by `name`. The web reads that as Windows-1252, so it is not
/// left to `encoding`.
fn is_latin_1(name: &str) -> bool {
    let name = name.to_lowercase().replace('_', "-");
    // Python ignores what follows these, such as `-unix`.
    let with_ending = ["latin-1", "iso-8859-1", "iso-latin-1"]
        .iter()
        .filter_map(|known| name.strip_prefix(known))
        .any(|rest| rest.is_empty() || rest.starts_with('-'));
    with_ending || ["latin", "latin1", "l1", "iso8859", "iso8859-1", "8859"].contains(&&*name)
}

fn decode(bytes: Vec<u8>) -> Result<String> {
    let declared = if bytes.starts_with(b"\xef\xbb\xbf") {
        None
    } else {
        declared_encoding(&bytes)
    };
    if let Some(name) = &declared {
        if is_latin_1(name) {
            return Ok(bytes.into_iter().map(char::from).collect());
        }
        if let Some(encoding) = encoding(name) {
            return encoding
                .decode_without_bom_handling_and_without_replacement(&bytes)
                .map(std::borrow::Cow::into_owned)
                .ok_or_else(|| invalid(format!("it is not valid {name}, which it declares")));
        }
    }
    // Python may know an encoding that guardlint does not. Most code reads the same in both.
    String::from_utf8(bytes).map_err(|_| {
        invalid(match declared {
            Some(name) => format!("it declares the encoding {name}, and can't be read as that"),
            None => "it is not valid UTF-8, and declares no other encoding".to_string(),
        })
    })
}

/// The operators around the current place, between one pair of brackets.
#[derive(Default)]
struct Level {
    /// Those on the last operand, such as `-`, `.` and calls. They end at the next operator
    /// between two operands. The first operand is inside all of those, so code can be twice as
    /// deep as this finds.
    operand: usize,
    /// Those between two operands, such as `+`. They end at the next comparison, `and` or `or`.
    between: usize,
    /// Those that go on until the next comma: `lambda` and `else`.
    loose: usize,
    /// Lambdas whose parameters are being read. The commas between those end nothing.
    lambdas: usize,
    /// Mistakes that the parser goes deep into, such as `yield a, yield b`. Nothing ends them.
    mistakes: usize,
}

impl Level {
    fn depth(&self) -> usize {
        self.operand + self.between + self.loose + self.mistakes
    }

    fn end_tight(&mut self) {
        self.operand = 0;
        self.between = 0;
    }
}

/// Whether a value can end with this, so that an operator after it is about that value.
fn ends_value(kind: TokenKind) -> bool {
    kind.is_soft_keyword()
        || matches!(
            kind,
            TokenKind::Identifier
                | TokenKind::Int
                | TokenKind::Float
                | TokenKind::Complex
                | TokenKind::String
                | TokenKind::FStringEnd
                | TokenKind::TStringEnd
                | TokenKind::None
                | TokenKind::True
                | TokenKind::False
                | TokenKind::Ellipsis
                | TokenKind::Rpar
                | TokenKind::Rsqb
                | TokenKind::Rbrace
        )
}

/// `is` is left out, because `is not` is right.
fn compares(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::In
            | TokenKind::EqEqual
            | TokenKind::NotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual
    )
}

/// The line where code nests more deeply than the limits, if any does.
///
/// This counts tokens instead of parsing, because parsing is what may fail. What is only long,
/// such as a list or `a or b or c`, is not deep.
fn too_deep(source: &str) -> Option<usize> {
    if source.len() <= MAX_OPEN {
        return None;
    }
    let mut lexer = lex(source, Mode::Module);
    let mut outside: Vec<Level> = Vec::new();
    // The sum of what is in `outside`.
    let mut around = 0;
    let mut here = Level::default();
    let mut blocks = 0_usize;
    let mut before = TokenKind::Newline;
    loop {
        let kind = lexer.next_token();
        match kind {
            TokenKind::EndOfFile => return None,
            TokenKind::Indent => blocks += 1,
            TokenKind::Dedent => blocks = blocks.saturating_sub(1),
            TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace => {
                // A call or an index is an operator on what comes before it.
                here.operand += usize::from(ends_value(before) && kind != TokenKind::Lbrace);
                around += here.depth();
                outside.push(std::mem::take(&mut here));
            }
            TokenKind::Rpar | TokenKind::Rsqb | TokenKind::Rbrace => {
                if let Some(level) = outside.pop() {
                    here = level;
                    around -= here.depth();
                }
            }
            TokenKind::Newline => {
                outside.clear();
                around = 0;
                here = Level::default();
            }
            TokenKind::Semi => here = Level::default(),
            TokenKind::Comma => {
                here.end_tight();
                if here.lambdas == 0 {
                    here.loose = 0;
                }
            }
            TokenKind::Colon => {
                here.end_tight();
                here.lambdas = here.lambdas.saturating_sub(1);
            }
            TokenKind::Lambda => {
                here.end_tight();
                here.loose += 1;
                here.lambdas += 1;
            }
            TokenKind::Else => {
                here.end_tight();
                here.loose += 1;
            }
            // These hold any number of parts side by side, or bind less than what is counted.
            TokenKind::If
            | TokenKind::And
            | TokenKind::Or
            | TokenKind::In
            | TokenKind::Is
            | TokenKind::Equal
            | TokenKind::EqEqual
            | TokenKind::NotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual => here.end_tight(),
            TokenKind::Yield => here.mistakes += 1,
            TokenKind::Not | TokenKind::Star if compares(before) => here.mistakes += 1,
            TokenKind::FStringStart
            | TokenKind::FStringMiddle
            | TokenKind::TStringStart
            | TokenKind::TStringMiddle
            | TokenKind::Comment
            | TokenKind::NonLogicalNewline
            | TokenKind::Unknown => {}
            value if ends_value(value) => {}
            TokenKind::Dot => here.operand += 1,
            _ if ends_value(before) => {
                here.operand = 0;
                here.between += 1;
            }
            _ => here.operand += 1,
        }
        if !matches!(kind, TokenKind::Comment | TokenKind::NonLogicalNewline) {
            before = kind;
        }
        if around + here.depth() > MAX_DEPTH || outside.len() + blocks > MAX_OPEN {
            let at = usize::from(lexer.current_range().start());
            return Some(source[..at].lines().count().max(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declaration_is_found_where_python_looks() {
        for (source, name) in [
            ("# coding: latin-1", Some("latin-1")),
            ("#!python\r\n# -*- coding: cp1252 -*-", Some("cp1252")),
            ("\n\t# fileencoding=euc_jp\n", Some("euc_jp")),
            ("# coding: a\n# coding: b\n", Some("a")),
            ("x = 1\n# coding: latin-1", None),
            ("x = 1  # coding: latin-1", None),
            ("\n\n# coding: latin-1", None),
            ("# encoding latin-1", None),
        ] {
            assert_eq!(
                declared_encoding(source.as_bytes()).as_deref(),
                name,
                "{source}"
            );
        }
    }

    #[test]
    fn python_names_lead_to_encodings() {
        for (name, found) in [
            ("latin9", Some("ISO-8859-15")),
            ("cp1252", Some("windows-1252")),
            ("iso-8859-15", Some("ISO-8859-15")),
            ("Shift_JIS", Some("Shift_JIS")),
            ("cp932", Some("Shift_JIS")),
            ("euc_jp", Some("EUC-JP")),
            ("koi8_r", Some("KOI8-R")),
            ("eucjp", Some("EUC-JP")),
            ("euckr", Some("EUC-KR")),
            ("shiftjis", Some("Shift_JIS")),
            ("iso2022_jp", Some("ISO-2022-JP")),
            ("iso-2022-jp", Some("ISO-2022-JP")),
            ("utf_8", None),
            ("utf-16", None),
            ("ascii", None),
        ] {
            assert_eq!(encoding(name).map(Encoding::name), found, "{name}");
        }
        for name in ["latin-1-unix", "ISO_8859_1", "latin", "L1"] {
            let bytes = format!("# coding: {name}\n").into_bytes();
            let read = decode([&bytes[..], b"\x85\xe9"].concat()).unwrap();
            assert!(read.ends_with("\u{85}\u{e9}"), "{name}");
        }
    }

    #[test]
    fn only_what_is_inside_something_else_is_deep() {
        let many = MAX_DEPTH + 1;
        for deep in [
            "- ".repeat(many),
            "a or b if c == d else ".repeat(many),
            "[0, ".repeat(MAX_OPEN + 1),
            (0..=MAX_OPEN + 1)
                .map(|depth| " ".repeat(depth) + "if a:\n")
                .collect(),
            "f(a)".to_string() + &".b(c)".repeat(many / 2),
            "a + ".repeat(many),
            "a ** -".repeat(many),
            // The parser goes deep into these before it finds that they are wrong.
            "yield a, ".repeat(many),
            "a < not ".repeat(many),
            "a not in *".repeat(many),
            format!("x = [{}", "lambda a, b=1: ".repeat(many)),
            format!("(\n{}", ".b".repeat(many)),
        ] {
            assert!(too_deep(&deep).is_some(), "{}", &deep[..20]);
        }
        for shallow in [
            "(1 + 2, -3), ".repeat(many),
            "f(a)[b].c\n".repeat(many),
            "x = -1; ".repeat(many),
            "if a:\n b + c\n".repeat(many),
            "x = [\n".to_string() + &"lambda a, b: a + b,\n".repeat(many),
            "x = (\n".to_string() + &"'a' f'{b!r:>{c}}'\n".repeat(many),
            "x = (\n".to_string() + &"a.b == -1 or\n".repeat(many),
            "x = (\n".to_string() + &"a.b not in c and\n".repeat(many),
            "x = 0".to_string() + &" + (1)".repeat(MAX_DEPTH - 10),
            "x = 0".to_string() + &" + -type(a)[1].b".repeat(MAX_DEPTH - 10),
            "x = 0".to_string() + &" | None".repeat(MAX_DEPTH - 10),
            "x = (\n".to_string() + &"a is not True or\n".repeat(many),
            "a = ".repeat(many) + "1",
            "a < ".repeat(many) + "1",
        ] {
            assert_eq!(too_deep(&shallow), None, "{}", &shallow[..20]);
        }
        assert_eq!(too_deep(&format!("a\n\nb = {}", "-".repeat(many))), Some(3));
    }
}
