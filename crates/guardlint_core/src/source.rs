//! Reads files the way Python does, for guardlint's own use and for ty's.

use std::collections::HashSet;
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
use ruff_python_ast::token::Token;
use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{Expr, Mod, PythonVersion, Stmt, StringFlags};
use ruff_python_parser::lexer::lex;
use ruff_python_parser::{Mode, ParseOptions, Parsed, parse_unchecked};

use crate::before::{Before, FileKind, Old};
use crate::{Ranged, TextRange, TextSize, TokenKind};

/// How many operators may be inside each other, as each `+` in `a + b + c` is. Python 3.13
/// can't compile that many either. Reading such code takes more stack for each level, and running out
/// can't be caught.
const MAX_DEPTH: usize = 10_000;

/// How many brackets and indented blocks may be inside each other. Each takes far more stack than
/// an operator. Python stops at 200 brackets and 100 blocks.
const MAX_OPEN: usize = 1_000;

/// Enough stack for code within both limits, for every thread that reads any.
pub const STACK_SIZE: usize = 64 * 1024 * 1024;

/// The operating system's files, decoded as they declare, without those that nest too deeply.
#[derive(Debug, Clone)]
pub(crate) struct PythonFiles {
    disk: OsSystem,
    /// What was different at an earlier commit, to read the project as it was then.
    before: Option<Arc<Before>>,
    /// See [`Self::for_any_version`]. The folder is guardlint's own, where nothing is hidden.
    any_version: Option<SystemPathBuf>,
}

impl PythonFiles {
    pub(crate) fn new(folder: impl AsRef<SystemPath>, before: Option<Arc<Before>>) -> Self {
        Self {
            disk: OsSystem::new(folder),
            before,
            any_version: None,
        }
    }

    /// The same files, but with another name in place of `version_info`. ty then can't tell which
    /// Python a condition is about, so it gives the code for each of them types. The new name is as long as
    /// the old one, so everything stays where it is. Files in `own` and installed packages don't change.
    /// See also [`quoted_types`].
    pub(crate) fn for_any_version(&self, own: &SystemPath) -> Self {
        Self {
            any_version: Some(own.to_path_buf()),
            ..self.clone()
        }
    }

    /// See [`Self::for_any_version`].
    pub(crate) fn hide_version(source: &str) -> String {
        let mut hidden = source.replace("version_info", "some_version");
        for range in quoted_types(source) {
            hidden.replace_range(range.to_std_range(), &"0".repeat(range.len().to_usize()));
        }
        hidden
    }

    fn hides_version_in(&self, path: &SystemPath) -> bool {
        let is_installed = || {
            path.components()
                .any(|part| matches!(part.as_str(), "site-packages" | "dist-packages"))
        };
        self.any_version
            .as_ref()
            .is_some_and(|own| !path.starts_with(own) && !is_installed())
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

/// The names in quotes that can lead a type back to itself, such as `Json` in `Rows = List["Json"]` when the
/// file says what `Json` is by an assignment or an import.
///
/// ty can hang on such types. In code for another Python it does not look at them, and it should not begin to
/// because the version is hidden. With a number in place of the name, ty takes the inner type for unknown.
/// It has no trouble with `Rows: TypeAlias = ...`, `type Rows = ...`, or a type that names only itself.
fn quoted_types(source: &str) -> Vec<TextRange> {
    if !source.contains('[') {
        return Vec::new();
    }
    let module = parse_unchecked(source, ParseOptions::from(Mode::Module));
    let Mod::Module(module) = module.syntax() else {
        return Vec::new();
    };
    let mut found = QuotedTypes::default();
    found.visit_body(&module.body);
    let QuotedTypes { given, strings, .. } = found;
    let is_given = |name: &str, own: &[&str]| {
        !own.contains(&name) && (given.contains(name) || given.contains("*"))
    };
    let mut ranges = Vec::new();
    for (string, own) in strings {
        let is_in_name = |letter: char| letter == '_' || letter.is_alphanumeric();
        let mut start = string.start();
        for part in source[string].split_inclusive(|letter| !is_in_name(letter)) {
            let name = part.trim_end_matches(|letter| !is_in_name(letter));
            if is_given(name, &own) {
                ranges.push(TextRange::at(start, TextSize::of(name)));
            }
            start += TextSize::of(part);
        }
    }
    ranges
}

/// Collects what [`quoted_types`] needs.
#[derive(Default)]
struct QuotedTypes<'a> {
    /// What assignments and imports give a value, with `*` for a star import.
    given: HashSet<&'a str>,
    /// The strings in brackets in what an assignment gives, with the names that it gives it to.
    strings: Vec<(TextRange, Vec<&'a str>)>,
    /// The names of the assignment around this.
    own: Vec<&'a str>,
    in_value: bool,
    in_brackets: bool,
}

impl<'a> Visitor<'a> for QuotedTypes<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Assign(assign) => {
                let targets = assign.targets.iter().flat_map(|target| match target {
                    Expr::Tuple(tuple) => &*tuple.elts,
                    Expr::List(list) => &*list.elts,
                    other => std::slice::from_ref(other),
                });
                self.own = targets
                    .filter_map(|target| Some(target.as_name_expr()?.id.as_str()))
                    .collect();
                self.given.extend(&self.own);
                self.in_value = true;
                self.visit_expr(&assign.value);
                self.in_value = false;
            }
            Stmt::Import(import) => {
                self.given.extend(import.names.iter().map(|alias| {
                    let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                    name.split('.').next().unwrap_or(name)
                }));
            }
            Stmt::ImportFrom(import) => {
                let names = import.names.iter();
                self.given.extend(
                    names.map(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str()),
                );
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Subscript(subscript) if self.in_value => {
                self.visit_expr(&subscript.value);
                let around = std::mem::replace(&mut self.in_brackets, true);
                self.visit_expr(&subscript.slice);
                self.in_brackets = around;
            }
            Expr::StringLiteral(string) if self.in_brackets => {
                self.strings.push((string.range(), self.own.clone()));
            }
            _ => walk_expr(self, expr),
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
        let whole = TextRange::up_to(TextSize::of(&source));
        not_too_deep(&source, [whole], Mode::Module)?;
        Ok(if self.hides_version_in(path) {
            Self::hide_version(&source)
        } else {
            source
        })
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
        // ty parses each cell on its own, so a string or bracket left open ends with its cell.
        let cells = notebook.cell_offsets().content_ranges();
        not_too_deep(notebook.source_code(), cells, Mode::Ipython)?;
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

/// One spelling for many names: `utf-7`, `UTF_7`, `utf7` and `csUTF7` give `utf7`, and
/// `windows_936` gives `cp936`.
fn short(name: &str) -> String {
    let name = name.to_lowercase().replace(['-', '_', '.'], "");
    let name = name.strip_prefix("cs").unwrap_or(&name);
    match name.strip_prefix("windows") {
        Some(page) => format!("cp{page}"),
        None => name.to_string(),
    }
}

/// Whether text that looks like ASCII, or like UTF-8, can be other code in this encoding, and
/// guardlint can't decode it. In UTF-7, `+AAo-` in a comment ends the line.
///
/// These are the ones known among Python's own encodings, with their aliases. In `cp864` too, `%` is
/// another character, but that can't hide code. `mbcs` and `oem` depend on the Windows machine.
fn has_other_ascii(name: &str) -> bool {
    matches!(
        short(name).as_str(),
        "utf7" | "u7" | "unicode11utf7" | "unicodeescape" | "rawunicodeescape"
            // UTF-7 again, on Windows.
            | "cp65000"
            // Python reads the line with the declaration as ASCII, and the rest as this.
            | "utf16" | "u16" | "utf16be" | "utf16le" | "unicodebigunmarked" | "unicodelittleunmarked"
            | "utf32" | "u32" | "utf32be" | "utf32le"
            | "hz" | "hzgb" | "hzgb2312" | "iso2022kr"
            // A backslash is a yen sign here, so it escapes nothing.
            | "shiftjis2004" | "sjis2004" | "shiftjisx0213" | "sjisx0213"
            // The second byte of a character can be a backslash.
            | "johab" | "cp1361" | "ms1361"
            // These have a second set of quotes, above 127.
            | "macarabic" | "macfarsi"
            // These insert characters, such as one after a backslash, which then escapes nothing.
            | "idna" | "punycode"
            // EBCDIC.
            | "cp037" | "037" | "ebcdiccpca" | "ebcdiccpnl" | "ebcdiccpus" | "ebcdiccpwt" | "ibm037"
            | "ibm039" | "cp273" | "273" | "ibm273" | "cp424" | "424" | "ebcdiccphe" | "ibm424"
            | "cp500" | "500" | "ebcdiccpbe" | "ebcdiccpch" | "ibm500" | "cp875"
            | "cp1026" | "1026" | "ibm1026" | "cp1140" | "1140" | "cp01140" | "ccsid01140"
            | "ebcdicus37euro" | "ibm01140" | "ibm1140"
    )
}

/// The encoding that Python means by `name`. `None` for UTF-8, and for one that is not supported.
fn encoding(name: &str) -> Option<&'static Encoding> {
    let name = name.to_lowercase();
    let short = short(&name);
    let label = match short.as_str() {
        "cp932" | "932" | "ms932" | "mskanji" | "cp31j" | "shiftjis" | "sjis" | "xmacjapanese" => {
            "shift_jis"
        }
        "gbk" | "cp936" | "936" | "ms936" | "gb231280" => "gbk",
        "gb18030" | "gb180302000" => "gb18030",
        "cp949" | "949" | "ms949" | "uhc" | "euckr" | "ksc5601" | "ksc56011987" | "ksc56011989"
        | "ksx1001" | "xmackorean" => "euc-kr",
        "big5" | "big5tw" | "xmactradchinese" | "big5hkscs" | "hkscs" | "cp950" | "950"
        | "ms950" => "big5",
        "eucjp" | "ujis" => "euc-jp",
        // The others have more characters. Text with those can't be read, but it isn't misread.
        "iso2022jp" | "iso2022jp1" | "iso2022jp2" | "iso2022jp2004" | "iso2022jp3"
        | "iso2022jpext" => "iso-2022-jp",
        "cp874" | "874" | "ms874" | "tis620" => "windows-874",
        "koi8u" => "koi8-u",
        "latin7" => "iso-8859-13",
        "latin8" => "iso-8859-14",
        "latin9" => "iso-8859-15",
        "latin10" | "iso885916" => "iso-8859-16",
        "macroman" => "macintosh",
        "maccyrillic" => "x-mac-cyrillic",
        // The web reads it as another encoding. Python reads only bytes below 128, as UTF-8 does.
        "ascii" | "usascii" => return None,
        _ => &name.replace('_', "-"),
    };
    Encoding::for_label(label.as_bytes())
        .or_else(|| Encoding::for_label(short.as_bytes()))
        .filter(|found| {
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
        if has_other_ascii(name) {
            return Err(invalid(format!(
                "it declares the encoding {name}, in which plain text can be other code"
            )));
        }
        if let Some(encoding) = encoding(name) {
            return encoding
                .decode_without_bom_handling_and_without_replacement(&bytes)
                .map(std::borrow::Cow::into_owned)
                .ok_or_else(|| {
                    invalid(format!(
                        "it declares the encoding {name}, and can't be read as that"
                    ))
                });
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
    /// Whether an `if` waits for its `else`, and whether each `if` is a filter that has none.
    needs_else: bool,
    filters: bool,
}

/// Works out how high the syntax tree gets, the way a parser with precedences does, but without
/// recursion.
#[derive(Default)]
struct Heights {
    /// The operators around the current place, in all open brackets.
    pending: Vec<Pending>,
    /// How many of these are a lambda whose parameters are being read.
    lambdas: usize,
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
            if last.kind == Kind::Lambda {
                self.lambdas -= 1;
            }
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

    /// Starts what is behind `else`, which holds any `if` after it.
    fn other_value(&mut self) {
        self.finish(LOOSEST + 1);
        self.push(Kind::Operator, LOOSEST, self.here.height);
        self.here.needs_else = false;
    }

    fn lambda(&mut self) {
        self.push(Kind::Lambda, BARRIER, 0);
        self.lambdas += 1;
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
        self.here.needs_else = false;
        self.set_aside();
    }

    /// Forgets everything, except what the parser may still be inside of after an error: a bracket
    /// that something else closed, and the parameters of a lambda.
    fn end_statement(&mut self) {
        self.separate();
        if self.outside.is_empty() && self.lambdas == 0 {
            *self = Self::default();
        }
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

/// Whether what follows this has to be a value, or a closing bracket or colon.
fn needs_value(kind: TokenKind) -> bool {
    kind.as_unary_operator().is_some()
        || kind.as_bool_operator().is_some()
        || kind.as_binary_operator().is_some()
        || matches!(
            kind,
            TokenKind::Dot
                | TokenKind::Lpar
                | TokenKind::Lsqb
                | TokenKind::Lbrace
                | TokenKind::Await
                | TokenKind::If
                | TokenKind::Else
                | TokenKind::For
                | TokenKind::In
                | TokenKind::Is
                | TokenKind::EqEqual
                | TokenKind::NotEqual
                | TokenKind::Less
                | TokenKind::LessEqual
                | TokenKind::Greater
                | TokenKind::GreaterEqual
        )
}

/// Whether this can't be the start of a value.
fn is_only_a_keyword(kind: TokenKind) -> bool {
    kind.is_non_soft_keyword()
        && !matches!(
            kind,
            TokenKind::Not
                | TokenKind::Lambda
                | TokenKind::Await
                | TokenKind::Yield
                | TokenKind::None
                | TokenKind::True
                | TokenKind::False
        )
}

/// Fails if the code in any of these parts of the source nests more deeply than the limits.
fn not_too_deep(
    source: &str,
    parts: impl IntoIterator<Item = TextRange>,
    mode: Mode,
) -> Result<()> {
    for part in parts {
        if let Some(at) = too_deep(&source[part], mode) {
            let before = &source[..usize::from(part.start()) + at];
            // `lines` leaves out an empty last line.
            let line = before.matches('\n').count() + 1;
            return Err(invalid(format!(
                "the code on line {line} is nested too deeply"
            )));
        }
    }
    Ok(())
}

/// Where code nests more deeply than the limits, if it does anywhere. The mode has to be the one
/// that the code is parsed in, because only notebooks have commands such as `!ls`.
///
/// What is only long, such as a list or `a or b or c`, is not deep.
pub(crate) fn too_deep(source: &str, mode: Mode) -> Option<usize> {
    // Most files hold too little for that, which is far quicker to see than to read their tokens.
    if source.len() <= MAX_OPEN || !may_be_deep(source) {
        return None;
    }
    let mut lexer = lex(source, mode);
    let mut doubt = Doubt::default();
    let tokens = std::iter::from_fn(|| {
        let kind = lexer.next_token();
        let token = Token::new(kind, lexer.current_range(), lexer.current_flags());
        doubt.see(source, token);
        (kind != TokenKind::EndOfFile).then_some(token)
    });
    if let Some(at) = first_too_deep(source, tokens, mode) {
        return Some(at);
    }
    let unsure = match mode {
        Mode::Ipython => Some(0),
        _ => doubt.from,
    };
    if !may_be_deep(&source[unsure.unwrap_or(source.len())..]) && !doubt.many_blocks {
        return None;
    }
    // So look at what the parser really read. It gets more stack when it needs that.
    let (syntax, tokens) = parse(source, mode).into_parts();
    let found = first_too_deep(source, tokens.iter().copied(), mode);
    if found.is_some() {
        // Freeing the tree can run out of stack too.
        std::mem::forget(syntax);
    }
    found
}

/// Parses this, also if it has errors, only to see which tokens and errors there are.
fn parse(source: &str, mode: Mode) -> Parsed<Mod> {
    // For older versions, the parser searches each f-string for what they don't allow, which takes
    // very long when many are inside each other.
    let options = ParseOptions::from(mode).with_target_version(PythonVersion::latest());
    parse_unchecked(source, options)
}

/// Finds out whether the parser may read these tokens in another way. After an error, it can go
/// back and take text for code or code for text, around an f-string or a t-string.
#[derive(Default)]
struct Doubt {
    /// Where the first such string starts that is not plainly right.
    from: Option<usize>,
    /// How many of these strings are open, and where the outermost starts and how it is quoted.
    open: usize,
    start: usize,
    quote: char,
    /// The brackets that are open in it.
    brackets: Vec<TokenKind>,
    /// The blocks in this line of code. In a bracket that is never closed, only the parser finds
    /// where they start.
    blocks: usize,
    many_blocks: bool,
}

impl Doubt {
    fn see(&mut self, source: &str, token: Token) {
        let kind = token.kind();
        let odd = match kind {
            TokenKind::FStringStart | TokenKind::TStringStart => {
                self.open += 1;
                if self.open == 1 {
                    self.brackets.clear();
                    self.start = token.start().into();
                    self.quote = source[token.range()]
                        .chars()
                        .next_back()
                        .unwrap_or_default();
                }
                self.open > 1
            }
            TokenKind::FStringEnd | TokenKind::TStringEnd => {
                self.open = self.open.saturating_sub(1);
                false
            }
            // Read as text or as code, the outermost string ends at the same place without these.
            TokenKind::String if self.open > 0 => {
                source[token.range()].contains([self.quote, '{', '}', '\\', '\n', '\r'])
            }
            TokenKind::Unknown
            | TokenKind::Comment
            | TokenKind::NonLogicalNewline
            | TokenKind::Newline
            | TokenKind::EndOfFile => true,
            TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace if self.open > 0 => {
                self.brackets.push(kind);
                false
            }
            // The parser can take the text after a wrong bracket for code.
            TokenKind::Rpar => self.brackets.pop() != Some(TokenKind::Lpar),
            TokenKind::Rsqb => self.brackets.pop() != Some(TokenKind::Lsqb),
            TokenKind::Rbrace => self.brackets.pop() != Some(TokenKind::Lbrace),
            _ => false,
        };
        if odd && self.open > 0 {
            self.from.get_or_insert(self.start);
        }
        if kind == TokenKind::Newline {
            self.blocks = 0;
        } else if starts_block(kind) {
            self.blocks += 1;
            self.many_blocks |= self.blocks > MAX_OPEN;
        }
    }
}

/// Whether there is enough in this text to nest too deeply, however it is read.
fn may_be_deep(text: &str) -> bool {
    // Indentation alone needs this many spaces to get too deep, because each block has more than
    // the one around it.
    if text.len() > MAX_OPEN * MAX_OPEN / 2 {
        return true;
    }
    let bytes = text.as_bytes();
    let (mut brackets, mut blocks, mut operators) = (0, 0, 0);
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let start = at;
        at += 1;
        match byte {
            b'(' | b'[' | b'{' => brackets += 1,
            b'.' | b'+' | b'-' | b'*' | b'/' | b'%' | b'@' | b'|' | b'^' | b'&' | b'~' | b'<'
            | b'>' | b'!' => operators += 1,
            b'=' if start > 0 && matches!(bytes[start - 1], b'=' | b':') => operators += 1,
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'0'..=b'9' | 0x80.. => {
                while bytes.get(at).is_some_and(|&byte| {
                    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
                }) {
                    at += 1;
                }
                match &bytes[start..at] {
                    b"and" | b"await" | b"in" | b"is" | b"lambda" | b"not" | b"or" | b"yield" => {
                        operators += 1;
                    }
                    b"case" | b"class" | b"def" | b"elif" | b"except" | b"finally" | b"match"
                    | b"try" | b"while" | b"with" => blocks += 1,
                    // `1if a else b` is valid.
                    b"else" | b"for" | b"if" | [b'0'..=b'9', .., b'a'..=b'z'] => {
                        operators += 1;
                        blocks += 1;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    // Half, because an `if` without its `else` can count twice.
    brackets > MAX_OPEN || blocks > MAX_OPEN || operators > MAX_DEPTH / 2
}

/// Whether this can start a block.
fn starts_block(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Case
            | TokenKind::Class
            | TokenKind::Def
            | TokenKind::Elif
            | TokenKind::Else
            | TokenKind::Except
            | TokenKind::Finally
            | TokenKind::For
            | TokenKind::If
            | TokenKind::Match
            | TokenKind::Try
            | TokenKind::While
            | TokenKind::With
    )
}

/// Whether a statement starts after this, so that a string there is only text.
fn starts_statement(before: TokenKind) -> bool {
    matches!(
        before,
        TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent | TokenKind::Semi
    )
}

/// Whether a string after this can be a type, and not only a value or a docstring.
fn may_be_type(before: TokenKind, typed: bool) -> bool {
    match before {
        TokenKind::Equal => typed,
        _ => matches!(
            before,
            TokenKind::Colon
                | TokenKind::Rarrow
                | TokenKind::Lpar
                | TokenKind::Lsqb
                | TokenKind::Comma
                | TokenKind::Vbar
                | TokenKind::Star
                | TokenKind::String
        ),
    }
}

/// Whether this string holds code that nests too deeply. ty reads types in quotes as code, also
/// where the closing quote is missing. Most other long strings are text, which is not valid code.
fn is_deep_type(source: &str, string: Token) -> bool {
    let Some(flags) = string.string_flags() else {
        return false;
    };
    let inside = string.range().add_start(flags.opener_len());
    let text = &source[inside.sub_end(flags.closer_len())];
    let mode = Mode::ParenthesizedExpression;
    if too_deep(text, mode).is_none() {
        return false;
    }
    let parsed = parse(text, mode);
    let valid = parsed.errors().is_empty();
    std::mem::forget(parsed);
    valid
}

/// Where the first of these tokens is that nests more deeply than the limits.
///
/// This reads tokens instead of the syntax tree, because walking that is what may fail.
fn first_too_deep(source: &str, tokens: impl Iterator<Item = Token>, mode: Mode) -> Option<usize> {
    let mut heights = Heights::default();
    let mut blocks = 0_usize;
    let mut before = TokenKind::Newline;
    let mut wants_value = false;
    let mut no_block = false;
    // Whether a colon or `type` before this makes it possible that a type follows `=`.
    let mut typed = false;
    for token in tokens {
        let mut kind = token.kind();
        if kind.is_trivia() {
            continue;
        }
        // The parser takes a keyword for a name where only a value can stand. So it does after an
        // `if` that has no `else`.
        let operator = matches!(
            kind,
            TokenKind::And | TokenKind::Or | TokenKind::In | TokenKind::Is
        );
        if is_only_a_keyword(kind) && wants_value {
            kind = TokenKind::Identifier;
        } else if heights.here.needs_else
            && is_only_a_keyword(kind)
            && !operator
            && !matches!(kind, TokenKind::If | TokenKind::Else)
        {
            heights.other_value();
            kind = TokenKind::Identifier;
        }
        let after_value = ends_value(before);
        // After a value, `not` can only be the start of `not in`.
        wants_value = needs_value(kind) && !(kind == TokenKind::Not && after_value);
        if heights.outside.is_empty() {
            match kind {
                TokenKind::Newline | TokenKind::Semi => typed = false,
                TokenKind::Colon | TokenKind::Type => typed = true,
                _ => {}
            }
        }
        match kind {
            TokenKind::FStringMiddle | TokenKind::TStringMiddle | TokenKind::Unknown => {}
            TokenKind::FStringEnd => heights.close(TokenKind::FStringStart),
            TokenKind::TStringEnd => heights.close(TokenKind::TStringStart),
            TokenKind::Indent => blocks += 1,
            // Where a block is missing, the parser takes what follows for one.
            TokenKind::Dedent if no_block => {}
            TokenKind::Dedent => blocks = blocks.saturating_sub(1),
            TokenKind::Newline => heights.end_statement(),
            TokenKind::Semi if heights.outside.is_empty() => heights.end_statement(),
            TokenKind::Lpar | TokenKind::Lsqb => heights.open(kind, after_value),
            // The parser goes on inside an f-string that is never closed.
            TokenKind::Lbrace | TokenKind::FStringStart | TokenKind::TStringStart => {
                heights.open(kind, false);
            }
            TokenKind::Rpar => heights.close(TokenKind::Lpar),
            TokenKind::Rsqb => heights.close(TokenKind::Lsqb),
            TokenKind::Rbrace => heights.close(TokenKind::Lbrace),
            TokenKind::String
                if usize::from(token.range().len()) > MAX_OPEN
                    && may_be_type(before, typed || !heights.outside.is_empty())
                    // With a string that is never closed, what is in quotes is not valid code.
                    // Looking into each of those would take very long.
                    && !(mode == Mode::ParenthesizedExpression
                        && token.string_flags().is_some_and(StringFlags::is_unclosed))
                    && is_deep_type(source, token) =>
            {
                return Some(token.start().into());
            }
            value if ends_value(value) => {}
            TokenKind::Dot => heights.here.height += 1,
            TokenKind::Yield => heights.before_value(BARRIER),
            TokenKind::Lambda => heights.lambda(),
            TokenKind::Colon => {
                heights.separate();
                if let Some(last) = heights.pending[heights.here.start..].last_mut()
                    && last.kind == Kind::Lambda
                {
                    last.kind = Kind::Operator;
                    last.binds = LOOSEST;
                    heights.lambdas -= 1;
                    wants_value = true;
                }
            }
            TokenKind::Else | TokenKind::ColonEqual => heights.other_value(),
            TokenKind::For if after_value || before == TokenKind::Async => {
                heights.separate();
                heights.here.filters = !heights.outside.is_empty();
            }
            TokenKind::If => {
                heights.finish(LOOSEST + 1);
                if heights.here.needs_else {
                    heights.other_value();
                } else {
                    heights.set_aside();
                }
                heights.here.needs_else = !starts_statement(before) && !heights.here.filters;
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
        no_block = kind == TokenKind::Newline && before == TokenKind::Colon;
        before = kind;
        if heights.depth() > MAX_DEPTH || heights.outside.len() + blocks > MAX_OPEN {
            return Some(token.start().into());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn names_in_quotes_that_may_lead_back_are_hidden_with_the_version() {
        for (source, hidden) in [
            (
                "Rows = List['Json']\nJson = Dict[str, \"Rows | None\"]",
                "Rows = List['0000']\nJson = Dict[str, \"0000 | None\"]",
            ),
            (
                "from é import Bär, a as b\nx = [y['Bär.c', 'a', 'b', f'b']]",
                "from é import Bär, a as b\nx = [y['0000.c', 'a', '0', f'b']]",
            ),
            ("import a.b\nX = L['a.b']", "import a.b\nX = L['0.b']"),
            (
                "from a import *\nX = L['Y', 'X']",
                "from a import *\nX = L['0', 'X']",
            ),
            // A type that names only itself, and other ways to give a type a name, are no trouble.
            ("X = L['X']\nY = 1", "X = L['X']\nY = 1"),
            ("X: T = L['Y']\nY = 1", "X: T = L['Y']\nY = 1"),
            ("X = L('Y')\nY = 1\nL['Y']", "X = L('Y')\nY = 1\nL['Y']"),
            ("class Y: ...\nX = L['Y']", "class Y: ...\nX = L['Y']"),
            ("a = version_info", "a = some_version"),
        ] {
            assert_eq!(PythonFiles::hide_version(source), hidden);
            assert_eq!(source.len(), hidden.len());
        }
    }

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
            ("ISO.2022.JP", Some("ISO-2022-JP")),
            ("iso2022_jp_2004", Some("ISO-2022-JP")),
            ("936", Some("GBK")),
            ("gb18030_2000", Some("gb18030")),
            ("hkscs", Some("Big5")),
            ("gbk-", Some("GBK")),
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
    fn encodings_that_can_hide_code_are_not_read() {
        for name in [
            "utf-7",
            "UTF7",
            "u7",
            "unicode.1.1.utf.7",
            "unicode_escape",
            "raw-unicode-escape",
            "utf-16-le",
            "hz",
            "iso2022_kr",
            "johab",
            "idna",
            "punycode",
            "cp037",
        ] {
            let error = decode(format!("# coding: {name}\nx = 1\n").into_bytes()).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
        }
        // Python can read this one, so the message must not say that it is invalid.
        let korean = b"# coding: iso2022_jp_2\n# \x1b$(C0!\x1b(B\n".to_vec();
        let error = decode(korean).unwrap_err().to_string();
        assert!(error.contains("can't be read as that"), "{error}");
        // Nothing is hidden in these, and Python may know more of them.
        for name in ["utf-8", "utf8-unix", "ascii", "cp437", "cp864", "klingon"] {
            let source = format!("# coding: {name}\nx = 1\n");
            assert_eq!(decode(source.clone().into_bytes()).unwrap(), source);
        }
    }

    /// The names that are new in Python 3.14 and 3.15, for encodings that guardlint reads or refuses.
    #[test]
    fn new_names_of_python_are_known() {
        for (name, found) in [
            ("874", "windows-874"),
            ("ms874", "windows-874"),
            ("windows_874", "windows-874"),
            ("cswindows874", "windows-874"),
            ("cstis620", "windows-874"),
            ("cseuckr", "EUC-KR"),
            ("csksc56011987", "EUC-KR"),
            ("iso_ir_149", "EUC-KR"),
            ("korean", "EUC-KR"),
            ("ks_c_5601", "EUC-KR"),
            ("ks_c_5601_1987", "EUC-KR"),
            ("ks_c_5601_1989", "EUC-KR"),
            ("ksc5601", "EUC-KR"),
            ("ksc_5601", "EUC-KR"),
            ("ksx1001", "EUC-KR"),
            ("ks_x_1001", "EUC-KR"),
            ("cseucpkdfmtjapanese", "EUC-JP"),
            ("cswindows31j", "Shift_JIS"),
            ("csiso2022jp2", "ISO-2022-JP"),
            ("csbig5hkscs", "Big5"),
            ("csgb18030", "gb18030"),
            ("csgbk", "GBK"),
            ("windows_936", "GBK"),
            ("csgb2312", "GBK"),
            ("gb_2312_80", "GBK"),
            ("cswindows1250", "windows-1250"),
            ("cswindows1251", "windows-1251"),
            ("cswindows1252", "windows-1252"),
            ("cswindows1253", "windows-1253"),
            ("cswindows1254", "windows-1254"),
            ("cswindows1255", "windows-1255"),
            ("cswindows1256", "windows-1256"),
            ("cswindows1257", "windows-1257"),
            ("cswindows1258", "windows-1258"),
            ("latin_2", "ISO-8859-2"),
            ("latin_3", "ISO-8859-3"),
            ("latin_4", "ISO-8859-4"),
            ("latin_5", "windows-1254"),
            ("latin_6", "ISO-8859-10"),
            ("latin_7", "ISO-8859-13"),
            ("latin_8", "ISO-8859-14"),
            ("latin_9", "ISO-8859-15"),
            ("latin_10", "ISO-8859-16"),
            ("csiso885913", "ISO-8859-13"),
            ("csiso885914", "ISO-8859-14"),
            ("csiso885915", "ISO-8859-15"),
            ("csiso885916", "ISO-8859-16"),
            ("iso_8859_8_e", "ISO-8859-8"),
            ("iso_8859_8_i", "ISO-8859-8-I"),
            ("csiso88598e", "ISO-8859-8"),
            ("csiso88598i", "ISO-8859-8-I"),
            ("cskoi8u", "KOI8-U"),
            ("csmacintosh", "macintosh"),
            ("mac", "macintosh"),
        ] {
            assert_eq!(encoding(name).map(Encoding::name), Some(found), "{name}");
        }
        for name in [
            "csutf7",
            "csunicode11utf7",
            "cp65000",
            "csutf16",
            "csutf16be",
            "csutf16le",
            "csutf32",
            "csutf32be",
            "csutf32le",
            "ccsid01140",
        ] {
            assert!(has_other_ascii(name), "{name}");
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
            // Here the first `in` is a name, and `not in` after it is an operator.
            "x = ".to_string() + &"not in ".repeat(2 * many) + "1",
            "x = a ".to_string() + &"in not in not ".repeat(many) + "1",
            "[; ".repeat(MAX_OPEN + 1),
            "[) ".repeat(MAX_OPEN + 1),
            format!("x = [{}", "lambda a, b=1: ".repeat(many)),
            format!("(\n{}", ".b".repeat(many)),
            "[)\n".repeat(MAX_OPEN + 1),
            "lambda x:=\n".repeat(many),
            "- import ".repeat(many),
            "a if b ".repeat(many + 1),
            "{t'\n}".repeat(MAX_OPEN + 1),
            "match a:\n case b:\n  ".repeat(MAX_OPEN + 1),
            // Only the parser finds these blocks and this code.
            "f(\nclass A: pass\n".to_string() + &"match a:\n case b:\n  ".repeat(MAX_OPEN + 1),
            format!("f'{{a;a '''\n{}", "-".repeat(many)),
            format!("f'{{*[}}finally: ...}}{{{{f\"%' '''\n{}", "-".repeat(many)),
            format!("f'{{a b \"\"\"\n{}1\n\"\"\"}}'\n", "-".repeat(many)),
            format!("f'{{a b \"\"\"\r{}1\r\"\"\"}}'\r", "-".repeat(many)),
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
            "x = [a for a in b if c\n".to_string() + &" if (a if b else c)\n".repeat(many) + "]",
            "a = (yield)\n".repeat(many),
            "f'{a:{b}}' t'{-a!r}'\n".repeat(many),
            "if a:\n f'{a}'\nelse:\n b\n".repeat(many),
            // Broken, but not deep.
            "f'{a;a '''\n".to_string() + &"f(-a)[b].c\n".repeat(many),
            "f(a\n".to_string() + &"def g(b): return -b\n".repeat(many),
            "a = ".repeat(many) + "1",
            "a < ".repeat(many) + "1",
        ] {
            assert_eq!(too_deep(&shallow, Mode::Module), None, "{}", &shallow[..20]);
        }
        let third = format!("a\n\nb = {}", "-".repeat(many));
        assert_eq!(
            too_deep(&third, Mode::Module),
            third.find('-').map(|at| at + MAX_DEPTH)
        );
    }

    #[test]
    fn only_strings_where_a_type_can_be_are_code() {
        let deep = "-".repeat(MAX_DEPTH + 1) + "a";
        for code in [
            format!("a: '{deep}'"),
            format!("def f(a: b | '{deep}'): ..."),
            format!("def f() -> '{deep}': ..."),
            format!("a: b = '{deep}'"),
            format!("type a = '{deep}'"),
            format!("a = b[c, '{deep}']"),
            // ty reads these as types too.
            format!("a: '{deep}"),
            format!("a: '''{deep}"),
        ] {
            assert!(too_deep(&code, Mode::Module).is_some(), "{}", &code[..20]);
        }
        for text in [
            format!("'{deep}'"),
            format!("a = '{deep}'"),
            format!("return '{deep}'"),
            format!("assert a == '{deep}'"),
        ] {
            assert_eq!(too_deep(&text, Mode::Module), None, "{}", &text[..20]);
        }
    }

    #[test]
    fn code_is_parsed_only_where_the_parser_may_read_it_differently() {
        let in_doubt = |source: &str| {
            let mut lexer = lex(source, Mode::Module);
            let mut doubt = Doubt::default();
            loop {
                let kind = lexer.next_token();
                let token = Token::new(kind, lexer.current_range(), lexer.current_flags());
                doubt.see(source, token);
                if kind == TokenKind::EndOfFile {
                    return doubt.from;
                }
            }
        };
        for plain in [
            "a = '{' + f(\n b, # c\n)",
            "f'{a[\"b\"]:>{c}}' t'''{a!r}\n'''",
            "f(\n f'{a}'\n f'{b=}',\n)",
        ] {
            assert_eq!(in_doubt(plain), None, "{plain}");
        }
        for odd in [
            "f'{a;a '''\n",
            "f'{a",
            "f'a\n",
            "f'{a[\"{\"]}'",
            "f'{a \"\"\"\n\"\"\"}'",
            "f'{*[}finally: ...}{{'",
            "f'{f\"{a}\"}'",
            "f'{a['b']}'",
            "f'''{\na}'''",
        ] {
            assert_eq!(in_doubt(&format!("b\n{odd}")), Some(2), "{odd}");
        }
    }

    #[test]
    fn broken_code_does_not_take_long() {
        for broken in [
            // Each quote could start a string that has all the others in it.
            "a: '''".to_string() + &"\\'''".repeat(20_000),
            "f'{a;a '''\n".to_string() + &"a( f'{\n".repeat(20_000) + "\na = '''\n",
            "yield ".repeat(9_000) + "lambda a" + &";".repeat(200_000),
        ] {
            let start = Instant::now();
            too_deep(&broken, Mode::Module);
            let took = start.elapsed();
            assert!(took < Duration::from_secs(5), "{took:?}");
        }
    }

    #[test]
    fn commands_in_a_notebook_are_not_read_as_python() {
        let many = MAX_DEPTH + 1;
        // As Python, the quotes would start a string that hides the rest.
        let hidden = format!("!echo \"\"\"\nx = {}1", "-".repeat(many));
        assert_eq!(
            too_deep(&hidden, Mode::Ipython),
            hidden.find('-').map(|at| at + MAX_DEPTH)
        );
        let command = format!("!echo {}", "(".repeat(many));
        assert_eq!(too_deep(&command, Mode::Ipython), None);
    }
}
