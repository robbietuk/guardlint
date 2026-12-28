//! Bans on types that are written in quotes.

use super::{check_marks_among, findings, project, run};

const BAN_ANY: &str = r#"
select = []
[[ban]]
id = "any"
names = ["typing.Any"]
message = "Write the real type."
"#;

#[test]
fn quoting_a_type_does_not_hide_it() {
    let source = r#"import typing as t
from typing import Annotated, Any, Any as Whatever, List, Optional, TypeVar, cast
a: "Any" = 1
def f(b: "dict[str, t.Any]", *c: "Whatever") -> "Any | None": ...
class D(List["Any"]):
    e: Optional["Any"]
g = cast("Any", 1)
H = TypeVar("H", bound="Any")
i: "list['Any']"
j: Annotated["Any", 1]
k: """
    dict[
        str, Any]
"""
type L = "Any"
M: t.TypeAlias = "Any"
"#;
    let expected: Vec<String> = [3, 4, 4, 4, 5, 6, 7, 8, 9, 10, 13, 15, 16]
        .iter()
        .map(|line| format!("{line} local/any"))
        .collect();
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        expected
    );
}

#[test]
fn a_string_that_is_not_a_type_is_left_alone() {
    let source = r#""Any"
from typing import Annotated, Any, Literal
import typing as t
a: Literal["Any"] = "Any"
b: Annotated[int, "Any"] = 1
c: "Literal['Any']" = "Any"
d = {"Any": "Any"}
print("Any", d["Any"])
def f():
    "Any"
def g():
    class Any: ...
    e: "Any" = Any()
def h():
    return 1
    i: Literal["Any"] = "Any"
    j: t.Literal["Any"] = "Any"
    k: Annotated[int, "Any"] = 1
"#;
    let none: [&str; 0] = [];
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        none
    );
}

#[test]
fn a_quoted_type_that_ty_does_not_read_is_still_checked() {
    let source = r#"import typing as t
from typing import Any
a: r"Any" = 1
b: "A" "ny" = 1
c: "\x41ny" = 1
d: " Any" = 1
def f():
    return 1
    e: "Any" = 1
    g: "t.Any" = 1
    h: "list['Any']" = 1
    i: t.Annotated["Any", 1] = 1
    t.cast("Any", 1)
    def j[T: "Any"](): ...
def k(*l: "*tuple[Any, ...]"): ...
t.cast(r"Any", 1)
t.cast(typ=" Any", val=1)
T = t.TypeVar("T", bound=r"Any")
U = t.TypeVar("U", int, r"Any")
V = t.NewType("V", r"Any")
class W(t.List[r"Any"]): ...
type X = r"Any"
Y: t.TypeAlias = r"Any"
@t.cast("Any", 1)
def z(): ...
try: ...
except t.cast("Any", 1): ...
"#;
    let expected: Vec<String> = (3..=6)
        .chain(9..=23)
        .chain([24, 27])
        .map(|line| format!("{line} local/any"))
        .collect();
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        expected
    );
}

#[test]
fn a_literal_under_another_name_is_still_a_literal() {
    let source = r#"from typing import Any
from compat import Lit, Ann
a: Lit["Any"] = "Any"
b: Ann[int, "Any"] = 1
c: "Lit['Any']" = "Any"
d: Ann["Any", "Any"] = 1
"#;
    let compat = "from typing import Annotated as Ann, Literal as Lit\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", BAN_ANY),
            ("a.py", source),
            ("compat.py", compat),
        ]),
        ["6 local/any"]
    );
}

#[test]
fn what_is_in_brackets_is_a_type_only_after_something_generic() {
    let source = r#"from enum import Enum
from typing import Annotated, Any, List, TypeAlias, Union
registry: dict[str, type] = {}
class Color(Enum):
    Any = 1
a: Annotated[str, ["Any", 1]]
b: Annotated[str, ("Any", 1)]
c: Annotated[str, registry["Any"]]
d: "Annotated[str, ['Any']]"
class E(registry["Any"]): ...
F: TypeAlias = registry["Any"]
g = Color["Any"]
def deco(*a): return lambda f: f
class Box[T]: ...
@deco(List["Any"])
def h(): ...
@deco(Union[int, "Any"], Box["Any"])
def i(): ...
j = List[r"Any"]
k = list[" Any"]()
"#;
    assert_eq!(
        findings(&[("guardlint.toml", BAN_ANY), ("a.py", source)]),
        [
            "15 local/any",
            "17 local/any",
            "17 local/any",
            "19 local/any",
            "20 local/any"
        ]
    );
}

#[test]
fn a_string_that_only_looks_like_deep_code_does_not_stop_the_run() {
    let none: [&str; 0] = [];
    for deep in ["(", "-"] {
        let source = format!("a = \"{}Any\"\n", deep.repeat(60_000));
        assert_eq!(
            findings(&[("guardlint.toml", BAN_ANY), ("a.py", &source)]),
            none
        );
    }
}

#[test]
fn a_type_in_quotes_that_is_nested_too_deeply_is_reported() {
    let deep = format!("{}Any", "-".repeat(60_000));
    // Long text is not code, and a value is not a type.
    let text = format!("\"\"\"{deep}\"\"\"\na = '{deep}'\nb = f(''' {deep} is some text''')\n");
    let files = [
        ("a.py", format!("a: \"{deep}\" = 1\n")),
        ("b.py", format!("def f() -> '{deep}': ...\n")),
        ("c.py", format!("a: list[\"\"\"{deep}\"\"\"]\n")),
        ("d.py", format!("a: \"list['{deep}']\"\n")),
        (
            "e.py",
            format!("from typing import cast\na = cast('{deep}', 1)\n"),
        ),
        ("f.py", format!("a: 'int |' '{deep}'\n")),
        ("g.py", text),
    ];
    let mut all = vec![("guardlint.toml", BAN_ANY)];
    all.extend(files.iter().map(|(path, text)| (*path, text.as_str())));
    let folder = project(&all);
    let outcome = run(folder.path(), &["check"]);
    let lines: Vec<&str> = outcome.out.lines().collect();
    let reported: Vec<&str> = lines
        .iter()
        .filter(|line| line.contains("nested too deeply"))
        .filter_map(|line| line.split(':').next())
        .collect();
    assert_eq!(
        reported,
        ["a.py", "b.py", "c.py", "d.py", "e.py", "f.py"],
        "{}",
        outcome.err
    );
    assert_eq!(lines.last(), Some(&"6 problems in 7 files"));
}

#[test]
fn a_finding_in_quotes_can_be_excepted_and_its_call_can_be_read() {
    let config = r#"
select = []
[python-plugins]
paths = ["rules.py"]
"#;
    let rules = r#"
from guardlint import rule
@rule(uses=["mark.mark"], help="Do not.")
def no_mark(use):
    """Bans mark."""
    yield ",".join(f"{a.text} {a.type}" for a in use.arguments)
"#;
    let source = r#"from typing import Annotated
from mark import mark
x = 1
a: "Annotated[int, mark(x)]" = 1
b: "Annotated[int, mark(x)]" = 1  # guardlint: ignore[python/no-mark] needed by the parser
"#;
    let folder = project(&[
        ("guardlint.toml", config),
        ("rules.py", rules),
        ("mark.py", "def mark(x): ...\n"),
        ("a.py", source),
    ]);
    let outcome = run(folder.path(), &["check", "a.py"]);
    let lines: Vec<&str> = outcome.out.lines().collect();
    assert!(
        lines[0].starts_with("a.py:4:20: python/no-mark: x "),
        "{}{}",
        outcome.out,
        outcome.err
    );
    assert!(!outcome.out.contains("a.py:5"), "{}", outcome.out);
}

#[test]
fn a_quoted_type_from_a_package_that_is_not_installed_is_reported() {
    let config = BAN_ANY.replace("typing.Any", "nowhere.Thing");
    let source = "import nowhere as n\nfrom nowhere import Thing as T\na: \"n.Thing\"\nb: \"T\"\nc: \"Thing\"\n";
    assert_eq!(
        findings(&[("guardlint.toml", &config), ("a.py", source)]),
        ["3 local/any", "4 local/any"]
    );
}

#[test]
fn types_in_quotes_can_come_from_a_star_import() {
    let source = r#"from compat import *
from typing import cast
def a(x: "Whatever"): ...  # bad
def b(x: list["Whatever"]): ...  # bad
def c() -> "Whatever | None": ...  # bad
cast("Whatever", 1)  # bad
text = "Whatever"
def g(x: "Other"): ...
"#;
    check_marks_among(
        "typing.Any",
        &[(
            "compat.py",
            "from typing import Any as Whatever\nOther = int\n",
        )],
        source,
    );

    let source = r#"from nosuchpkg import *
def f(x: "Thing"): ...  # bad
def g(x: "list[Thing]"): ...  # bad
def h(x: "Other"): ...
"#;
    check_marks_among("nosuchpkg.Thing", &[], source);
    let source = "from nosuchpkg import *\nclass Thing: ...\ndef f(x: 'Thing'): ...\n";
    check_marks_among("nosuchpkg.Thing", &[], source);
    let source = "try:\n    from nosuchpkg import *\nexcept ImportError:\n    Thing = None\n\
                  def f(x: 'Thing'): ...  # bad\n";
    check_marks_among("nosuchpkg.Thing", &[], source);
}

#[test]
fn quotes_do_not_hide_a_banned_module_reached_through_its_package() {
    let source = r#"import collections
def a(x: collections.abc.Iterable): ...  # bad
def b(x: "collections.abc.Iterable"): ...  # bad
def c(x: "list[collections.abc.Iterable]"): ...  # bad
def d(x: r"collections.abc.Iterable"): ...  # bad
def e(x: "collections.OrderedDict"): ...
text = "collections.abc.Iterable"
"#;
    check_marks_among("collections.abc", &[], source);
    // The import is reported, so what it brings is not reported again.
    let source = r#"import collections.abc  # bad
def b(x: "collections.abc.Iterable"): ...
def d(x: r"collections.abc.Iterable"): ...
"#;
    check_marks_among("collections.abc", &[], source);
    let source = r#"from typing import TYPE_CHECKING
if TYPE_CHECKING:
    import app
def b(x: "app.internal.Thing"): ...  # bad
def d(x: r"app.internal.Thing"): ...  # bad
def e(x: "app.Thing"): ...
"#;
    let files = [
        (
            "app/__init__.py",
            "from app import internal\nclass Thing: ...\n",
        ),
        ("app/internal.py", "class Thing: ...\n"),
    ];
    check_marks_among("app.internal", &files, source);
    let source =
        "from os import *\ndef f(x: 'path.X'): ...  # bad\ndef g(x: r'path.X'): ...  # bad\n";
    check_marks_among("os.path", &[], source);
}
