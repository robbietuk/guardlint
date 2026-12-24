//! Limits on size that Pylint has and Ruff does not.

use std::collections::BTreeSet;

use anyhow::Result;
use guardlint_core::ast::helpers::{map_callable, map_subscript};
use guardlint_core::ast::{Stmt, StmtClassDef};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Ranged, Reporter, Rule, RuleInfo, TextRange, TextSize,
    TokenKind,
};
use serde::Deserialize;

use crate::attributes::methods;
use crate::comments::standalone_strings;
use crate::{describe, last_name, off_by_default};

pub(crate) struct Structure;

impl Plugin for Structure {
    fn name(&self) -> &'static str {
        "structure"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        // Pylint's limits, so that moving over changes nothing.
        let lines = config.option("max-file-lines", "max")?.unwrap_or(1000);
        let count = config.option("max-file-lines", "count")?;
        let attributes = config
            .option("max-instance-attributes", "max")?
            .unwrap_or(7);
        Ok(vec![
            Box::new(MaxFileLines::new(lines, count.unwrap_or_default())),
            Box::new(MaxInstanceAttributes::new(attributes)),
        ])
    }
}

/// Which lines [`MaxFileLines`] counts.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Count {
    /// Every line, as Pylint does.
    #[default]
    All,
    /// Not blank lines, comments and docstrings.
    Code,
}

struct MaxFileLines {
    info: RuleInfo,
    max: usize,
    count: Count,
}

impl MaxFileLines {
    fn new(max: usize, count: Count) -> Self {
        let lines = count.unit();
        let info = describe(
            "max-file-lines",
            &format!("Bans files longer than {max} {lines}."),
            "Split the file by responsibility into modules with names that say what they hold.",
            &[&"x = 1\n".repeat(max + 1)],
            &["x = 1", &"x = 1\n".repeat(max)],
        );
        Self { info, max, count }
    }
}

impl Count {
    fn unit(self) -> &'static str {
        match self {
            Self::All => "lines",
            Self::Code => "lines of code",
        }
    }

    fn lines(self, file: &FileContext) -> usize {
        match self {
            Self::All => file.line_count(),
            Self::Code => lines_of_code(file),
        }
    }
}

/// Lines that hold more than a comment or a string that stands alone.
fn lines_of_code(file: &FileContext) -> usize {
    let strings = standalone_strings(file);
    let mut strings = strings.iter().peekable();
    let (mut count, mut last) = (0, 0);
    for token in file.tokens() {
        while strings
            .next_if(|string| string.end() <= token.start())
            .is_some()
        {}
        let is_code = !matches!(
            token.kind(),
            TokenKind::Comment
                | TokenKind::Newline
                | TokenKind::NonLogicalNewline
                | TokenKind::Indent
                | TokenKind::Dedent
                | TokenKind::EndOfFile
        ) && !strings
            .peek()
            .is_some_and(|string| string.contains_range(token.range()));
        if is_code {
            let span = file.span(token.range());
            count += (span.line.max(last + 1)..=span.end_line).count();
            last = last.max(span.end_line);
        }
    }
    count
}

impl Rule for MaxFileLines {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let count = self.count.lines(file);
        if count > self.max {
            report.report(
                TextRange::empty(TextSize::default()),
                format!(
                    "this file has {count} {}, and the limit is {}",
                    self.count.unit(),
                    self.max
                ),
            );
        }
    }
}

struct MaxInstanceAttributes {
    info: RuleInfo,
    max: usize,
}

impl MaxInstanceAttributes {
    fn new(max: usize) -> Self {
        let class = |count: usize| {
            let sets: String = (0..count)
                .map(|n| format!("        self.a{n} = 1\n"))
                .collect();
            format!("class A:\n    def __init__(self):\n{sets}        self.a0 = 2\n")
        };
        let fields = |count: usize| {
            let fields: String = (0..count).map(|n| format!("    a{n}: int\n")).collect();
            format!(
                "from dataclasses import dataclass\nfrom typing import ClassVar\n@dataclass\nclass A:\n{fields}    shared: ClassVar[int] = 1\n"
            )
        };
        // The keys of a dictionary, which are not attributes.
        let keys = fields(max + 1)
            .replace("@dataclass\n", "")
            .replace("class A:", "class A(TypedDict):")
            .replace("import ClassVar", "import ClassVar, TypedDict");
        let info = off_by_default(describe(
            "max-instance-attributes",
            &format!("Bans classes with more than {max} attributes."),
            "Group attributes that change together into their own class, and hold one of those.",
            &[&class(max + 1), &fields(max + 1)],
            &[&class(max), &fields(max), &keys],
        ));
        Self { info, max }
    }
}

impl Rule for MaxInstanceAttributes {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn wants_stmts(&self) -> bool {
        true
    }

    fn on_stmt(&self, _: &FileContext, stmt: &Stmt, report: &mut Reporter) {
        let Stmt::ClassDef(class) = stmt else {
            return;
        };
        let methods = methods(class);
        let mut names: BTreeSet<&str> = methods
            .iter()
            .flat_map(|method| &method.sets)
            .map(|(name, _)| *name)
            .collect();
        if is_dataclass(class) {
            names.extend(class.body.iter().filter_map(declared));
        }
        if names.len() > self.max {
            report.report(
                &class.name,
                format!(
                    "`{}` has {} attributes, and the limit is {}",
                    class.name,
                    names.len(),
                    self.max
                ),
            );
        }
    }
}

/// Only a dataclass turns the annotations in its body into attributes. Pylint counts the same.
fn is_dataclass(class: &StmtClassDef) -> bool {
    class
        .decorator_list
        .iter()
        .any(|decorator| last_name(map_callable(&decorator.expression)) == Some("dataclass"))
}

/// A field declared in the body of a dataclass. `ClassVar` belongs to the class.
fn declared(stmt: &Stmt) -> Option<&str> {
    let declaration = stmt.as_ann_assign_stmt()?;
    let kind = last_name(map_subscript(&declaration.annotation));
    let name = declaration.target.as_name_expr()?;
    (kind != Some("ClassVar")).then_some(name.id.as_str())
}
