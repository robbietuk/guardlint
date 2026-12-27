//! Reads files the way Python does, for guardlint's own use and for ty's.

use std::collections::{HashSet, VecDeque};
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use encoding_rs::{Encoding, ISO_2022_JP};
use regex::bytes::Regex;
use ruff_db::file_revision::FileRevision;
use ruff_db::system::walk_directory::WalkDirectoryBuilder;
use ruff_db::system::{
    Command, CommandExecutor, DirectoryEntry, FileType, Metadata, OsSystem, System, SystemPath,
    SystemPathBuf, SystemVirtualPath, WhichResult, WritableSystem,
};
use ruff_notebook::{Notebook, NotebookError};
use ruff_python_parser::Mode;
use ruff_python_parser::lexer::lex;

use crate::TokenKind;
use crate::before::{Before, FileKind, Old};

/// How many operators may be inside each other, as each `+` in `a + b + c` is. Python 3.13
/// can't compile that many either. Reading such code takes more stack for each level, and running out
/// can't be caught.
const MAX_DEPTH: usize = 10_000;

/// How many brackets and indented blocks may be inside each other. Each takes far more stack than
/// an operator. Python stops at 200 brackets and 100 blocks.
const MAX_OPEN: usize = 1_000;

/// How much of a notebook may be read to find out how deep it is, as a multiple of its length. The
/// first time finds everything in code without errors. The others are for code that is broken.
const MAX_READS: usize = 20;

/// Enough stack for code within both limits, for every thread that reads any.
pub const STACK_SIZE: usize = 64 * 1024 * 1024;

/// The operating system's files, decoded as they declare, without those that nest too deeply.
#[derive(Debug, Clone)]
pub(crate) struct PythonFiles {
    disk: OsSystem,
    /// What was different at an earlier commit, to read the project as it was then.
    before: Option<Arc<Before>>,
}

impl PythonFiles {
    pub(crate) fn new(folder: impl AsRef<SystemPath>, before: Option<Arc<Before>>) -> Self {
        Self {
            disk: OsSystem::new(folder),
            before,
        }
    }

    /// What was at a path. The same as now, when this is not about an earlier commit.
    fn old<'a>(&'a self, path: &SystemPath) -> Old<'a> {
        match &self.before {
            Some(before) => before.at(path.as_std_path()),
            None => Old::Same(path.as_std_path().to_path_buf()),
        }
    }

    fn read(&self, path: &SystemPath) -> Result<Vec<u8>> {
        match self.old(path) {
            Old::Text(text) => Ok(text.to_vec()),
            Old::Folder(_) => Err(ErrorKind::IsADirectory.into()),
            Old::Absent => Err(ErrorKind::NotFound.into()),
            Old::Same(path) => std::fs::read(path),
        }
    }
}

/// ty's paths are text, and so was each path that these come from.
fn utf8(path: PathBuf) -> Result<SystemPathBuf> {
    SystemPathBuf::from_path_buf(path)
        .map_err(|path| invalid(format!("{} is not valid Unicode", path.display())))
}

impl System for PythonFiles {
    fn read_to_string(&self, path: &SystemPath) -> Result<String> {
        let source = decode(self.read(path)?)?;
        not_too_deep(&source, Mode::Module)?;
        Ok(source)
    }

    fn path_metadata(&self, path: &SystemPath) -> Result<Metadata> {
        let old = |kind| Ok(Metadata::new(FileRevision::new(0), None, kind));
        match self.old(path) {
            Old::Text(_) => old(FileType::File),
            Old::Folder(_) => old(FileType::Directory),
            Old::Absent => Err(ErrorKind::NotFound.into()),
            Old::Same(path) => self.disk.path_metadata(&utf8(path)?),
        }
    }
    fn canonicalize_path(&self, path: &SystemPath) -> Result<SystemPathBuf> {
        match self.old(path) {
            Old::Text(_) | Old::Folder(_) => Ok(path.to_path_buf()),
            Old::Absent => Err(ErrorKind::NotFound.into()),
            Old::Same(path) => self.disk.canonicalize_path(&utf8(path)?),
        }
    }
    fn is_same_file(&self, first: &SystemPath, second: &SystemPath) -> Result<bool> {
        self.disk.is_same_file(first, second)
    }
    fn which(&self, name: &str) -> WhichResult {
        self.disk.which(name)
    }
    fn run_command(&self, command: Command) -> Result<std::process::Output> {
        self.disk.run_command(command)
    }
    fn command_executor(&self) -> Option<&dyn CommandExecutor> {
        self.disk.command_executor()
    }
    fn read_to_notebook(&self, path: &SystemPath) -> std::result::Result<Notebook, NotebookError> {
        let notebook = if self.before.is_none() {
            self.disk.read_to_notebook(path)?
        } else {
            let text =
                String::from_utf8(self.read(path)?).map_err(|_| invalid("not UTF-8".into()))?;
            Notebook::from_source_code(&text)?
        };
        not_too_deep(notebook.source_code(), Mode::Ipython)?;
        Ok(notebook)
    }
    fn read_virtual_path_to_string(&self, path: &SystemVirtualPath) -> Result<String> {
        self.disk.read_virtual_path_to_string(path)
    }
    fn read_virtual_path_to_notebook(
        &self,
        path: &SystemVirtualPath,
    ) -> std::result::Result<Notebook, NotebookError> {
        self.disk.read_virtual_path_to_notebook(path)
    }
    fn path_exists(&self, path: &SystemPath) -> bool {
        self.path_metadata(path).is_ok()
    }
    fn current_directory(&self) -> &SystemPath {
        self.disk.current_directory()
    }
    fn user_config_directory(&self) -> Option<SystemPathBuf> {
        self.disk.user_config_directory()
    }
    fn cache_dir(&self) -> Option<SystemPathBuf> {
        self.disk.cache_dir()
    }
    fn read_directory<'a>(
        &'a self,
        path: &SystemPath,
    ) -> Result<Box<dyn Iterator<Item = Result<DirectoryEntry>> + 'a>> {
        let Some(before) = &self.before else {
            return self.disk.read_directory(path);
        };
        let old = match self.old(path) {
            Old::Folder(names) => Some(names),
            Old::Same(_) => None,
            Old::Text(_) => return Err(ErrorKind::NotADirectory.into()),
            Old::Absent => return Err(ErrorKind::NotFound.into()),
        };
        let folder = path.to_path_buf();
        let on_disk = utf8(before.followed(path.as_std_path()))?;
        let on_disk = match self.disk.read_directory(&on_disk) {
            Err(_) if old.is_some() => None,
            result => Some(result?),
        };
        // What `old` names comes from there, and what was not there yet is left out.
        let same = on_disk.into_iter().flatten().filter_map({
            let folder = folder.clone();
            move |entry| {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => return Some(Err(error)),
                };
                let name = entry.path().file_name()?;
                let path = folder.join(name);
                let is_same = old.is_none_or(|old| !old.contains_key(name))
                    && !matches!(self.old(&path), Old::Absent);
                is_same.then(|| Ok(DirectoryEntry::new(path, entry.file_type())))
            }
        });
        let old = old.into_iter().flatten().map(move |(name, kind)| {
            let kind = match kind {
                FileKind::File => FileType::File,
                FileKind::Folder => FileType::Directory,
                FileKind::Link => FileType::Symlink,
            };
            Ok(DirectoryEntry::new(folder.join(name), kind))
        });
        Ok(Box::new(same.chain(old)))
    }
    fn walk_directory(&self, path: &SystemPath) -> WalkDirectoryBuilder {
        self.disk.walk_directory(path)
    }
    fn env_var(&self, name: &str) -> std::result::Result<String, std::env::VarError> {
        self.disk.env_var(name)
    }
    fn as_writable(&self) -> Option<&dyn WritableSystem> {
        self.disk.as_writable()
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

/// An operator that waits for what is on its right.
struct Pending {
    kind: Kind,
    /// How tightly it binds, from `BARRIER` up to `await`.
    binds: u8,
    /// The height of what is on its left.
    left: usize,
}

#[derive(PartialEq)]
enum Kind {
    /// Has two sides, or a right side only.
    Operator,
    /// Holds any number of parts side by side, as `or` does.
    Flat,
    /// A lambda whose parameters are being read.
    Lambda,
}

/// Not even a comma ends these: `yield`, and a lambda until its colon.
const BARRIER: u8 = 0;
/// `else`, the body of a lambda, and a star before a value.
const LOOSEST: u8 = 1;

/// What is known about the code since the last open bracket.
#[derive(Default)]
struct Level {
    /// Where its operators start in `Heights::pending`.
    start: usize,
    /// The height of the value that ends here.
    height: usize,
    /// The highest of what was finished before, and is beside it.
    beside: usize,
    /// The bracket that is open after this value, and whether it calls or indexes the value.
    bracket: Option<TokenKind>,
    calls: bool,
}

/// Works out how high the syntax tree gets, the way a parser with precedences does, but without
/// recursion.
#[derive(Default)]
struct Heights {
    /// The operators around the current place, in all open brackets.
    pending: Vec<Pending>,
    outside: Vec<Level>,
    here: Level,
}

impl Heights {
    fn depth(&self) -> usize {
        let left = self.pending.last().map_or(0, |last| last.left);
        self.pending.len() + self.here.height.max(left)
    }

    /// Gives the operators that bind at least this tightly what is on their right.
    fn finish(&mut self, binds: u8) {
        while self.pending.len() > self.here.start
            && let Some(last) = self.pending.pop_if(|last| last.binds >= binds)
        {
            let right = self.here.height;
            self.here.height = match last.kind {
                Kind::Flat => last.left.max(right + 1),
                _ => last.left.max(right) + 1,
            };
        }
    }

    fn push(&mut self, kind: Kind, binds: u8, left: usize) {
        self.pending.push(Pending { kind, binds, left });
        self.here.height = 0;
    }

    fn before_value(&mut self, binds: u8) {
        self.push(Kind::Operator, binds, 0);
    }

    fn between_values(&mut self, binds: u8) {
        self.finish(binds);
        self.push(Kind::Operator, binds, self.here.height);
    }

    fn side_by_side(&mut self, binds: u8) {
        self.finish(binds);
        // When this goes on with the same operator, the height includes it already.
        self.push(Kind::Flat, binds, self.here.height.max(1));
    }

    /// Ends a part that has others beside it, as a comma does.
    fn separate(&mut self) {
        self.finish(LOOSEST);
        self.set_aside();
    }

    fn set_aside(&mut self) {
        let height = std::mem::take(&mut self.here.height);
        let beside = match self.pending[self.here.start..].last_mut() {
            Some(last) => &mut last.left,
            None => &mut self.here.beside,
        };
        *beside = height.max(*beside);
    }

    fn open(&mut self, bracket: TokenKind, calls: bool) {
        self.here.bracket = Some(bracket);
        self.here.calls = calls;
        let inside = Level {
            start: self.pending.len(),
            ..Level::default()
        };
        self.outside.push(std::mem::replace(&mut self.here, inside));
    }

    fn close(&mut self, bracket: TokenKind) {
        // The parser reads on inside a bracket when the wrong one closes it.
        let Some(outside) = self
            .outside
            .pop_if(|outside| outside.bracket == Some(bracket))
        else {
            return;
        };
        self.finish(BARRIER);
        let inside = self.here.height.max(self.here.beside);
        self.here = outside;
        self.here.height = if self.here.calls {
            self.here.height.max(inside) + 1
        } else {
            // What came before can be another part of the same f-string.
            self.here.height.max(inside + 1)
        };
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

/// Fails if the code nests more deeply than the limits.
fn not_too_deep(source: &str, mode: Mode) -> Result<()> {
    match too_deep(source, mode) {
        Some(line) => Err(invalid(format!(
            "the code on line {line} is nested too deeply"
        ))),
        None => Ok(()),
    }
}

/// The line where code nests more deeply than the limits, if any does. The mode has to be the one
/// that the code is parsed in, because only notebooks have commands such as `!ls`.
///
/// This reads tokens instead of parsing, because parsing is what may fail. What is only long,
/// such as a list or `a or b or c`, is not deep.
fn too_deep(source: &str, mode: Mode) -> Option<usize> {
    if source.len() <= MAX_OPEN {
        return None;
    }
    // Where a bracket is never closed, the parser gives up on it and may read the next `!ls '` or
    // `%ls '` as a command. Inside a bracket it is a part of the code, so both are tried.
    let mut commands = Commands {
        left: source.len().saturating_mul(MAX_READS),
        ..Commands::default()
    };
    let mut found = too_deep_from(source, mode, Start::default(), &mut commands);
    while found.is_none()
        && commands.left > 0
        && let Some(start) = commands.unread.pop_front()
    {
        found = too_deep_from(source, mode, start, &mut commands);
    }
    found
}

#[derive(Default, Clone, Copy)]
struct Start {
    at: usize,
    /// How many indented blocks are around it.
    blocks: usize,
}

/// What may be a command in a notebook.
#[derive(Default)]
struct Commands {
    /// Where one starts, and where statements end that were read.
    seen: HashSet<usize>,
    unread: VecDeque<Start>,
    /// How much may still be read, in bytes.
    left: usize,
}

/// Reads from one place as if no bracket was open there, up to where another pass has been.
fn too_deep_from(source: &str, mode: Mode, start: Start, commands: &mut Commands) -> Option<usize> {
    let mut lexer = lex(&source[start.at..], mode);
    let mut heights = Heights::default();
    let mut blocks = start.blocks;
    let mut before = TokenKind::Newline;
    // The token before, also if it is one that says nothing about the depth.
    let mut before_it = TokenKind::Newline;
    loop {
        let kind = lexer.next_token();
        let at = start.at + usize::from(lexer.current_range().start());
        if mode == Mode::Ipython {
            commands.left = commands
                .left
                .saturating_sub(lexer.current_range().len().to_usize());
            if commands.left == 0 {
                return None;
            }
            // Another pass has read all that follows the end of this statement.
            if kind == TokenKind::Newline && !commands.seen.insert(at) {
                return None;
            }
            let starts: &[char] = match before_it {
                // Outside of brackets, the lexer has found the commands.
                _ if kind == TokenKind::IpyEscapeCommand => &[],
                TokenKind::NonLogicalNewline => &['!', '%', '?', '/', ';', ','],
                TokenKind::Equal => &['!', '%'],
                _ => &[],
            };
            if source[at..].starts_with(starts) && commands.seen.insert(at) {
                commands.unread.push_back(Start { at, blocks });
            }
        }
        before_it = kind;
        let after_value = ends_value(before);
        match kind {
            TokenKind::EndOfFile => return None,
            TokenKind::FStringStart
            | TokenKind::FStringMiddle
            | TokenKind::TStringStart
            | TokenKind::TStringMiddle
            | TokenKind::Unknown => {}
            TokenKind::Comment | TokenKind::NonLogicalNewline => continue,
            TokenKind::Indent => blocks += 1,
            TokenKind::Dedent => blocks = blocks.saturating_sub(1),
            TokenKind::Newline => heights = Heights::default(),
            TokenKind::Semi if heights.outside.is_empty() => heights = Heights::default(),
            TokenKind::Lpar | TokenKind::Lsqb => heights.open(kind, after_value),
            TokenKind::Lbrace => heights.open(kind, false),
            TokenKind::Rpar => heights.close(TokenKind::Lpar),
            TokenKind::Rsqb => heights.close(TokenKind::Lsqb),
            TokenKind::Rbrace => heights.close(TokenKind::Lbrace),
            value if ends_value(value) => {}
            TokenKind::Dot => heights.here.height += 1,
            TokenKind::Yield => heights.before_value(BARRIER),
            TokenKind::Lambda => heights.push(Kind::Lambda, BARRIER, 0),
            TokenKind::Colon => {
                heights.separate();
                if let Some(last) = heights.pending[heights.here.start..].last_mut()
                    && last.kind == Kind::Lambda
                {
                    last.kind = Kind::Operator;
                    last.binds = LOOSEST;
                }
            }
            TokenKind::Else | TokenKind::ColonEqual => {
                heights.finish(LOOSEST + 1);
                heights.push(Kind::Operator, LOOSEST, heights.here.height);
            }
            TokenKind::If => {
                heights.finish(LOOSEST + 1);
                heights.set_aside();
            }
            TokenKind::Or => heights.side_by_side(2),
            TokenKind::And => heights.side_by_side(3),
            // The rest of `not in` and `is not` says enough.
            TokenKind::Not if after_value || before == TokenKind::Is => {}
            TokenKind::Not => heights.before_value(4),
            TokenKind::In
            | TokenKind::Is
            | TokenKind::EqEqual
            | TokenKind::NotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual => heights.side_by_side(5),
            TokenKind::Star | TokenKind::DoubleStar if !after_value => {
                heights.before_value(LOOSEST);
            }
            TokenKind::Plus | TokenKind::Minus | TokenKind::Tilde if !after_value => {
                heights.before_value(12);
            }
            TokenKind::Vbar => heights.between_values(6),
            TokenKind::CircumFlex => heights.between_values(7),
            TokenKind::Amper => heights.between_values(8),
            TokenKind::LeftShift | TokenKind::RightShift => heights.between_values(9),
            TokenKind::Plus | TokenKind::Minus => heights.between_values(10),
            TokenKind::Star
            | TokenKind::Slash
            | TokenKind::DoubleSlash
            | TokenKind::Percent
            | TokenKind::At => heights.between_values(11),
            // The only one that has the next one on its right side.
            TokenKind::DoubleStar => {
                heights.finish(14);
                heights.push(Kind::Operator, 13, heights.here.height);
            }
            TokenKind::Await => heights.before_value(14),
            // A comma, a semicolon, an equals sign, or a keyword such as `for`.
            _ => heights.separate(),
        }
        before = kind;
        if heights.depth() > MAX_DEPTH || heights.outside.len() + blocks > MAX_OPEN {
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
            "x = ".to_string() + &"lambda a, b: ".repeat(many) + "1",
            "x = ".to_string() + &"lambda a=b[c:d]: ".repeat(many) + "1",
            "a or b if c == d else ".repeat(many),
            "[0, ".repeat(MAX_OPEN + 1),
            (0..=MAX_OPEN + 1)
                .map(|depth| " ".repeat(depth) + "if a:\n")
                .collect(),
            "f(a)".to_string() + &".b(c)".repeat(many / 2),
            "a + ".repeat(many),
            "a ** -".repeat(many / 2 + 1),
            // Each side is within the limit, and the first is inside all of the second.
            "-".repeat(MAX_DEPTH - 10) + "a" + &" + a".repeat(20),
            "(".to_string() + &"a + ".repeat(MAX_DEPTH - 10) + "a)" + &".b".repeat(20),
            // The parser goes deep into these before it finds that they are wrong.
            "yield a, ".repeat(many),
            "a < not ".repeat(many),
            "a not in *".repeat(many),
            "[; ".repeat(MAX_OPEN + 1),
            "[) ".repeat(MAX_OPEN + 1),
            format!("x = [{}", "lambda a, b=1: ".repeat(many)),
            format!("(\n{}", ".b".repeat(many)),
        ] {
            assert!(too_deep(&deep, Mode::Module).is_some(), "{}", &deep[..20]);
        }
        for shallow in [
            "(1 + 2, -3), ".repeat(many),
            "f(a)[b].c\n".repeat(many),
            "x = -1; ".repeat(many),
            "yield 1; ".repeat(many),
            "if a:\n b + c\n".repeat(many),
            "x = [\n".to_string() + &"lambda a, b: a + b,\n".repeat(many),
            "x = (\n".to_string() + &"'a' f'{b!r:>{c}}'\n".repeat(many),
            "x = (\n".to_string() + &"a.b == -1 or\n".repeat(many),
            "x = (\n".to_string() + &"a.b not in c and\n".repeat(many),
            "x = 0".to_string() + &" + (1)".repeat(MAX_DEPTH - 10),
            "x = 0".to_string() + &" + -type(a)[1].b".repeat(MAX_DEPTH - 10),
            "x = 0".to_string() + &" | None".repeat(MAX_DEPTH - 10),
            "x = 0".to_string() + &" + a**2*b*-f(3)".repeat(MAX_DEPTH - 10),
            "x = 0".to_string() + &" | a << 8".repeat(MAX_DEPTH - 10),
            "x = [a for a in b".to_string() + &" if a + b".repeat(many),
            "x = (\n".to_string() + &"a if b else c,\n".repeat(many),
            "x = (\n".to_string() + &"lambda a=lambda b, c: 1, *d: 2,\n".repeat(many),
            "x = (\n".to_string() + &"a is not True or\n".repeat(many),
            "a = ".repeat(many) + "1",
            "a < ".repeat(many) + "1",
        ] {
            assert_eq!(too_deep(&shallow, Mode::Module), None, "{}", &shallow[..20]);
        }
        let third = format!("a\n\nb = {}", "-".repeat(many));
        assert_eq!(too_deep(&third, Mode::Module), Some(3));
    }

    #[test]
    fn commands_in_a_notebook_are_not_read_as_python() {
        let many = MAX_DEPTH + 1;
        // As Python, the quotes would start a string that hides the rest.
        let hidden = format!("!echo \"\"\"\nx = {}1", "-".repeat(many));
        assert_eq!(too_deep(&hidden, Mode::Ipython), Some(2));
        let command = format!("!echo {}", "(".repeat(many));
        assert_eq!(too_deep(&command, Mode::Ipython), None);
        // The parser gives up on an open bracket at any of these commands, or at none.
        let deep = "-".repeat(many);
        for open in [
            "f(a",
            "[a",
            "def f(a, b:",
            "from a import (b",
            "f([a",
            "f(a ;",
        ] {
            for command in [
                "!ls '''",
                "%ls '''",
                "?ls '''",
                "/ls '''",
                ";ls '''",
                ",ls '''",
                "  !ls '''",
                "# a\n!ls '''",
                "b = !ls '''",
            ] {
                let code = format!("{open}\n{command}\ny = {deep}1");
                assert!(too_deep(&code, Mode::Ipython).is_some(), "{open} {command}");
            }
        }
        let twice = format!("f(a\n!ls '''\nx = (a\n % '''\n''' + {deep}1)");
        assert_eq!(too_deep(&twice, Mode::Ipython), Some(5));
        // Reading all that follows again for each command would take minutes.
        let long = format!("x = (a\n{})", "% b\n".repeat(200_000));
        assert_eq!(too_deep(&long[..], Mode::Ipython), Some(MAX_DEPTH + 1));
        let long = "x = (\n    a\n    / b\n)\n".repeat(200_000);
        assert_eq!(too_deep(&long, Mode::Ipython), None);
        let long = format!("x = [{}]", "(a\n/ b\n), ".repeat(200_000));
        assert_eq!(too_deep(&long, Mode::Ipython), None);
        let long = format!("x = (\n{})", "a,\n!ls\n".repeat(200_000));
        assert_eq!(too_deep(&long, Mode::Ipython), None);
    }
}
