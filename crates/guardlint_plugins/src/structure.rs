//! Limits on size that Pylint has and Ruff does not.

use std::collections::BTreeSet;

use anyhow::Result;
use guardlint_core::ast::{Expr, Stmt, StmtClassDef};
use guardlint_core::{
    FileContext, Plugin, PluginConfig, Reporter, Rule, RuleInfo, TextRange, TextSize,
};

use crate::attributes::methods;
use crate::describe;

pub(crate) struct Structure;

impl Plugin for Structure {
    fn name(&self) -> &'static str {
        "structure"
    }

    fn rules(&self, config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        // Pylint's limits, so that moving over changes nothing.
        let lines = config.option("max-file-lines", "max")?.unwrap_or(1000);
        let attributes = config
            .option("max-instance-attributes", "max")?
            .unwrap_or(7);
        Ok(vec![
            Box::new(MaxFileLines::new(lines)),
            Box::new(MaxInstanceAttributes::new(attributes)),
        ])
    }
}

struct MaxFileLines {
    info: RuleInfo,
    max: usize,
}

impl MaxFileLines {
    fn new(max: usize) -> Self {
        let mut info = describe(
            "max-file-lines",
            &format!("Bans files longer than {max} lines."),
            "Split the file by responsibility into modules with names that say what they hold.",
            &[],
            &["x = 1"],
        );
        info.bad = vec!["x = 1\n".repeat(max + 1)];
        info.good.push("x = 1\n".repeat(max));
        Self { info, max }
    }
}

impl Rule for MaxFileLines {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn on_file(&self, file: &FileContext, report: &mut Reporter) {
        let count = file.line_count();
        if count > self.max {
            report.report(
                TextRange::empty(TextSize::default()),
                format!("this file has {count} lines, and the limit is {}", self.max),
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
        let mut info = describe(
            "max-instance-attributes",
            &format!("Bans classes with more than {max} attributes."),
            "Group attributes that change together into their own class, and hold one of those.",
            &[],
            &[],
        );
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
        info.bad = vec![class(max + 1), fields(max + 1)];
        info.good = vec![class(max), fields(max), keys];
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
        let names: BTreeSet<&str> = methods
            .iter()
            .flat_map(|method| &method.sets)
            .map(|(name, _)| name.as_str())
            .chain(
                class
                    .body
                    .iter()
                    .filter(|_| is_dataclass(class))
                    .filter_map(declared),
            )
            .collect();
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
    class.decorator_list.iter().any(|decorator| {
        let name = match &decorator.expression {
            Expr::Call(call) => &*call.func,
            other => other,
        };
        match name {
            Expr::Name(name) => name.id.as_str() == "dataclass",
            Expr::Attribute(attribute) => attribute.attr.as_str() == "dataclass",
            _ => false,
        }
    })
}

/// A field declared in the body of a dataclass. `ClassVar` belongs to the class.
fn declared(stmt: &Stmt) -> Option<&str> {
    let declaration = stmt.as_ann_assign_stmt()?;
    let annotation = match &*declaration.annotation {
        Expr::Subscript(subscript) => &subscript.value,
        _ => &declaration.annotation,
    };
    let kind = match &**annotation {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute) => attribute.attr.as_str(),
        _ => "",
    };
    let name = declaration.target.as_name_expr()?;
    (kind != "ClassVar").then_some(name.id.as_str())
}
