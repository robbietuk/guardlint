use super::*;
use crate::PluginConfig;
use crate::ast::Expr;
use crate::rule::RuleInfo;

/// A rule that crashes on a name, and reports a number.
struct Crashes(RuleInfo);

impl Rule for Crashes {
    fn info(&self) -> &RuleInfo {
        &self.0
    }

    fn wants_exprs(&self) -> bool {
        true
    }

    fn on_expr(&self, _file: &FileContext, expr: &Expr, report: &mut Reporter) {
        match expr {
            Expr::Name(_) => panic!("this rule has a bug"),
            Expr::NumberLiteral(number) => report.report(number, "a number"),
            _ => {}
        }
    }
}

struct Broken;

impl Plugin for Broken {
    fn name(&self) -> &'static str {
        "broken"
    }

    fn rules(&self, _config: &mut PluginConfig) -> Result<Vec<Box<dyn Rule>>> {
        let info = RuleInfo {
            name: "crashes".into(),
            default: true,
            ..RuleInfo::default()
        };
        Ok(vec![Box::new(Crashes(info))])
    }
}

#[test]
fn a_crash_is_reported_and_the_other_files_are_still_checked() {
    let folder = tempfile::tempdir().unwrap();
    for (name, source) in [("a.py", "1"), ("b.py", "name"), ("c.py", "3")] {
        std::fs::write(folder.path().join(name), source).unwrap();
    }
    let config = Config::from_table(toml::Table::new(), folder.path(), &[]).unwrap();
    let engine = Engine::new(config, &[Box::new(Broken)], &[]).unwrap();
    let report = engine.check(&[]).unwrap();
    let found: Vec<(&str, &str)> = report
        .findings()
        .map(|finding| (finding.path.as_str(), finding.rule.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("a.py", "broken/crashes"),
            ("b.py", INTERNAL_ERROR),
            ("c.py", "broken/crashes"),
        ]
    );
    assert_eq!(report.unreadable().collect::<Vec<_>>(), ["b.py"]);
}
