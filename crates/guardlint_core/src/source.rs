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

/// How many operators, brackets and indented blocks may be inside each other. Python itself gives
/// up before this. Reading such code takes more stack for each level, and running out can't be
/// caught.
const MAX_DEPTH: usize = 10_000;

/// Enough stack for code of `MAX_DEPTH`, for every thread that reads any.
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
    let name = name.to_lowercase().replace('_', "-");
    // Python ignores what follows these, such as `-unix`.
    let name = ["latin-1", "iso-8859-1", "iso-latin-1"]
        .into_iter()
        .find(|known| {
            name.strip_prefix(known)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
        .map_or(name.as_str(), |_| "latin1");
    let label = match name {
        "cp932" | "ms932" | "mskanji" | "ms-kanji" => "shift_jis",
        "cp936" | "ms936" => "gbk",
        "cp949" | "ms949" | "uhc" => "euc-kr",
        "cp950" | "ms950" => "big5",
        "mac-roman" | "macroman" => "macintosh",
        "mac-cyrillic" | "maccyrillic" => "x-mac-cyrillic",
        "ascii" | "us-ascii" => return None,
        other => other,
    };
    Encoding::for_label(label.as_bytes()).filter(|found| {
        *found != encoding_rs::UTF_8 && (found.is_ascii_compatible() || *found == ISO_2022_JP)
    })
}

fn decode(bytes: Vec<u8>) -> Result<String> {
    let declared = if bytes.starts_with(b"\xef\xbb\xbf") {
        None
    } else {
        declared_encoding(&bytes)
    };
    if let Some(name) = &declared
        && let Some(encoding) = encoding(name)
    {
        return encoding
            .decode_without_bom_handling_and_without_replacement(&bytes)
            .map(std::borrow::Cow::into_owned)
            .ok_or_else(|| invalid(format!("it is not valid {name}, which it declares")));
    }
    // Python may know an encoding that guardlint does not. Most code reads the same in both.
    String::from_utf8(bytes).map_err(|_| {
        invalid(match declared {
            Some(name) => format!("it declares the encoding {name}, and can't be read as that"),
            None => "it is not valid UTF-8, and declares no other encoding".to_string(),
        })
    })
}

/// What is open at one level of brackets.
#[derive(Default)]
struct Bracket {
    levels: usize,
    /// Lambdas whose parameters are being read. The commas between those end nothing.
    lambdas: usize,
}

impl Bracket {
    fn end(&mut self) -> usize {
        self.lambdas = 0;
        std::mem::take(&mut self.levels)
    }
}

/// The line where code nests more than `MAX_DEPTH` levels, if any does.
///
/// This counts operators and brackets instead of parsing, because parsing is what may fail. In
/// `a + b + c` each `+` is one level. A comma ends what came before it, so a long list is not deep.
fn too_deep(source: &str) -> Option<usize> {
    if source.len() <= MAX_DEPTH {
        return None;
    }
    let mut lexer = lex(source, Mode::Module);
    let mut outside = Vec::new();
    let mut here = Bracket::default();
    let mut depth = 0_usize;
    loop {
        match lexer.next_token() {
            TokenKind::EndOfFile => return None,
            TokenKind::Indent => depth += 1,
            TokenKind::Dedent => depth = depth.saturating_sub(1),
            TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace => {
                here.levels += 1;
                depth += 1;
                outside.push(std::mem::take(&mut here));
            }
            TokenKind::Rpar | TokenKind::Rsqb | TokenKind::Rbrace => {
                if let Some(around) = outside.pop() {
                    depth -= here.end();
                    here = around;
                }
            }
            TokenKind::Comma if here.lambdas > 0 => {}
            TokenKind::Comma | TokenKind::Semi => depth -= here.end(),
            TokenKind::Newline => {
                depth -= here.end();
                for mut bracket in outside.drain(..) {
                    depth -= bracket.end();
                }
            }
            TokenKind::Colon if here.lambdas > 0 => here.lambdas -= 1,
            TokenKind::Identifier
            | TokenKind::Int
            | TokenKind::Float
            | TokenKind::Complex
            | TokenKind::String
            | TokenKind::FStringStart
            | TokenKind::FStringMiddle
            | TokenKind::FStringEnd
            | TokenKind::TStringStart
            | TokenKind::TStringMiddle
            | TokenKind::TStringEnd
            | TokenKind::Comment
            | TokenKind::NonLogicalNewline
            | TokenKind::Colon
            | TokenKind::Unknown => {}
            other => {
                here.lambdas += usize::from(other == TokenKind::Lambda);
                here.levels += 1;
                depth += 1;
            }
        }
        if depth > MAX_DEPTH {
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
            ("latin-1-unix", Some("windows-1252")),
            ("ISO_8859_1", Some("windows-1252")),
            ("iso-8859-15", Some("ISO-8859-15")),
            ("Shift_JIS", Some("Shift_JIS")),
            ("cp932", Some("Shift_JIS")),
            ("euc_jp", Some("EUC-JP")),
            ("koi8_r", Some("KOI8-R")),
            ("iso2022_jp", None),
            ("iso-2022-jp", Some("ISO-2022-JP")),
            ("utf_8", None),
            ("utf-16", None),
            ("ascii", None),
        ] {
            assert_eq!(encoding(name).map(Encoding::name), found, "{name}");
        }
    }

    #[test]
    fn only_what_is_inside_something_else_is_deep() {
        let many = MAX_DEPTH + 1;
        for deep in [
            "- ".repeat(many),
            "a if b else ".repeat(many / 2 + 1),
            "[0, ".repeat(many),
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
            "'a' f'{b!r:>{c}}'\n".repeat(many),
        ] {
            assert_eq!(too_deep(&shallow), None, "{}", &shallow[..20]);
        }
        assert_eq!(too_deep(&format!("a\n\nb = {}", "-".repeat(many))), Some(3));
    }
}
