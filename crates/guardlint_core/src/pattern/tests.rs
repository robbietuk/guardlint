use super::*;

/// The text of every match.
fn matches(pattern: &str, source: &str) -> Vec<String> {
    let pattern = Pattern::parse(pattern).unwrap();
    let module = ruff_python_parser::parse_module(source)
        .unwrap()
        .into_syntax();
    let tree = Tree::of_module(&module, source);
    pattern
        .find_in(&tree, source)
        .into_iter()
        .map(|found| source[found.range].to_string())
        .collect()
}

#[test]
fn matches_an_expression_wherever_it_is() {
    assert_eq!(
        matches(
            "print($X)",
            "print(1)\nx = [print(y)]\nprint(1, 2)\nprint()"
        ),
        ["print(1)", "print(y)"]
    );
}

#[test]
fn many_takes_any_number_of_arguments_and_keywords() {
    assert_eq!(
        matches("f($$$ARGS)", "f()\nf(1, 2)\nf(1, k=2)\ng()").len(),
        3
    );
    assert_eq!(matches("f($$$_, k=$X)", "f(k=1)\nf(1, k=2)\nf(1)").len(), 2);
}

#[test]
fn a_repeated_blank_must_hold_the_same_text() {
    assert_eq!(matches("$X == $X", "a == a\na == b"), ["a == a"]);
    assert_eq!(matches("$_ == $_", "a == a\na == b").len(), 2);
}

#[test]
fn matches_statements_with_a_body() {
    let pattern = "try:\n    $$$BODY\nexcept Exception:\n    pass";
    assert_eq!(
        matches(
            pattern,
            "try:\n    a()\n    b()\nexcept Exception:\n    pass"
        )
        .len(),
        1
    );
    assert!(matches(pattern, "try:\n    a()\nexcept ValueError:\n    pass").is_empty());
    assert!(matches(pattern, "try:\n    a()\nexcept Exception:\n    log()").is_empty());
    assert!(
        matches(
            pattern,
            "try:\n    a()\nexcept Exception:\n    pass\nelse:\n    b()"
        )
        .is_empty()
    );
}

#[test]
fn keeps_apart_code_that_differs_only_in_detail() {
    for (pattern, source) in [
        ("$A + $B", "a - b"),
        ("$A < $B", "a > b"),
        ("not $A", "-a"),
        ("$A[$B:]", "a[:b]"),
        ("f(True)", "f(False)"),
        ("f('a')", "f('b')"),
        ("$X.get($Y)", "x.set(y)"),
        (
            "for $X in $Y:\n    $Z",
            "async def f():\n    async for x in y:\n        z",
        ),
        (
            "for $X in $Y:\n    a()\n    b()",
            "for x in y:\n    a()\nelse:\n    b()",
        ),
    ] {
        assert!(
            matches(pattern, source).is_empty(),
            "{pattern} matched {source}"
        );
    }
    assert_eq!(matches("f('a')", "f(\"a\")").len(), 1);
}

#[test]
fn matches_function_definitions() {
    assert_eq!(
        matches(
            "def $F($$$ARGS):\n    return None",
            "def a():\n    return None\ndef b(x, y=1):\n    return None\ndef c():\n    pass"
        )
        .len(),
        2
    );
}

#[test]
fn named_arguments_match_in_any_order() {
    let pattern = "run($$$A, shell=True)";
    for source in [
        "run(shell=True)",
        "run('x', shell=True)",
        "run('x', shell=True, check=True)",
        "run('x', cwd='y', shell=True, **more)",
    ] {
        assert_eq!(matches(pattern, source), [source]);
    }
    for source in ["run('x')", "run('x', shell=False)", "run('x', check=True)"] {
        assert!(matches(pattern, source).is_empty(), "{source}");
    }
    assert_eq!(matches("f(a=1, b=$X)", "f(b=2, a=1)").len(), 1);
    assert!(matches("f(a=1, b=$X)", "f(b=2, a=1, c=3)").is_empty());
    assert!(matches("f($A, $B)", "f(1)").is_empty());
    assert_eq!(matches("f($$$_, $K=True)", "f(a=1, b=True, c=2)").len(), 1);
    // Both calls must be given the same.
    let twice = "f($$$A, k=1) + f($$$A, k=1)";
    assert_eq!(matches(twice, "f(1, k=1, j=2) + f(1, j=2, k=1)").len(), 1);
    assert!(matches(twice, "f(1, k=1, j=2) + f(1, k=1)").is_empty());
}

#[test]
fn a_definition_matches_whatever_the_pattern_leaves_out() {
    let class = "class $C:\n    $$$B";
    for source in [
        "class A: pass",
        "class A(): pass",
        "@d\nclass A[T](B, metaclass=M): pass",
    ] {
        assert_eq!(matches(class, source).len(), 1, "{source}");
    }
    assert!(matches("class $C(Base):\n    $$$B", "class A: pass").is_empty());
    assert_eq!(
        matches("class $C($$$_):\n    $$$B", "class A: pass").len(),
        1
    );

    let function = "def $F($$$A):\n    $$$B";
    for source in [
        "def f(): pass",
        "@d\nasync def f[T](a: T, *b, c=1, **d) -> int: pass",
    ] {
        assert_eq!(matches(function, source).len(), 1, "{source}");
    }
    assert!(matches("async def $F():\n    $$$B", "def f(): pass").is_empty());
    assert!(matches("def $F() -> int:\n    $$$B", "def f() -> str: pass").is_empty());
    assert!(matches("def $F() -> int:\n    $$$B", "def f(): pass").is_empty());
    assert!(matches("@d\ndef $F():\n    $$$B", "def f(): pass").is_empty());
    assert_eq!(
        matches("lambda $$$A: $X", "lambda: 1\nlambda a, b=1: a").len(),
        2
    );
    assert!(matches("lambda: $X", "lambda a: 1").is_empty());
}

#[test]
fn a_definition_may_have_more_decorators_and_bases_than_the_pattern() {
    for (pattern, source) in [
        (
            "@route($$$_)\ndef $F($$$_):\n    $$$B",
            "@route('/')\n@login\ndef f(): pass",
        ),
        (
            "@route($$$_)\ndef $F($$$_):\n    $$$B",
            "@login\n@route('/')\ndef f(): pass",
        ),
        ("@a\n@c\ndef $F():\n    $$$B", "@a\n@b\n@c\ndef f(): pass"),
        ("@$$$_\ndef $F():\n    $$$B", "def f(): pass"),
        ("@$$$_\ndef $F():\n    $$$B", "@a\n@b\ndef f(): pass"),
        ("@$X\ndef $F():\n    $$$B", "@a\n@b\ndef f(): pass"),
        ("class $C(Base):\n    $$$B", "class A(Base, Mixin): pass"),
        (
            "class $C(Base):\n    $$$B",
            "class A(Mixin, Base, metaclass=M): pass",
        ),
        (
            "class $C(metaclass=$M):\n    $$$B",
            "class A(Base, metaclass=M): pass",
        ),
        ("class $C():\n    $$$B", "class A(Base): pass"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{pattern} on {source}");
    }
    for (pattern, source) in [
        ("@$X\ndef $F():\n    $$$B", "def f(): pass"),
        ("@a\n@c\ndef $F():\n    $$$B", "@a\n@b\ndef f(): pass"),
        (
            "class $C(Base):\n    $$$B",
            "class A(Mixin, metaclass=Base): pass",
        ),
    ] {
        assert!(matches(pattern, source).is_empty(), "{pattern} on {source}");
    }
}

#[test]
fn an_early_choice_can_be_changed_later() {
    for (pattern, source) in [
        ("f(g($$$_, $K=$V), $V)", "f(g(a=1, b=2), 2)"),
        ("f(g($$$_, $X, $$$_), $X)", "f(g(1, 2, 3), 2)"),
        (
            "def $F($$$_, $P, $$$_):\n    $P = $V\n    $$$_",
            "def h(a, b): b = 1",
        ),
        (
            "def $F($$$_, $P, $$$_):\n    $P = $V\n    $$$_",
            "def h(a, b: int = 0, *c):\n    b = 1\n    return b",
        ),
        ("@$X\ndef $F():\n    return $X", "@a\n@b\ndef f(): return b"),
        ("[$$$A, 0, $$$A]", "[1, 0, 0, 1, 0]"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{pattern} on {source}");
    }
    assert!(matches("f(g($$$_, $K=$V), $V)", "f(g(a=1, b=2), 3)").is_empty());
}

#[test]
fn long_code_takes_bounded_time() {
    let many = "1, ".repeat(3000);
    // Blanks used once have only one way that matters.
    let source = format!("f({many})");
    assert!(matches("f($$$_, 2, $$$_, 2, $$$_)", &source).is_empty());
    assert_eq!(matches("f($$$_, 1, $$$_, 1, $$$_)", &source).len(), 1);
    // These have billions, so the code is reported as not fully compared.
    let source = format!("f({many}) + f({many} 2)");
    let pattern = Pattern::parse("f($$$A, $$$B, $$$C) + f($$$A, $$$B, $$$C)").unwrap();
    let module = ruff_python_parser::parse_module(&source)
        .unwrap()
        .into_syntax();
    let found = pattern.find_in(&Tree::of_module(&module, &source), &source);
    assert_eq!(found.len(), 1);
    assert!(!found[0].certain);
}

#[test]
fn a_blank_can_be_a_case() {
    let pattern = "match $X:\n    case $Y:\n        pass";
    for case in ["1", "[a, b]", "C(x=1)", "_", "a | b.c"] {
        let source = format!("match v:\n    case {case}:\n        pass");
        assert_eq!(matches(pattern, &source).len(), 1, "{case}");
    }
}

#[test]
fn literals_match_by_value() {
    for (pattern, source) in [
        ("f(1000)", "f(1_000)"),
        ("f(16)", "f(0x10)"),
        ("f(b'a')", "f(b\"a\")"),
        ("f('ab')", "f('a' 'b')"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{source}");
    }
    assert!(matches("f(1)", "f(1.0)").is_empty());
    assert!(matches("f('a')", "f(b'a')").is_empty());
}

#[test]
fn rejects_patterns_that_cannot_work() {
    for text in [
        "",
        "a\nb",
        "$X",
        "$$$X",
        "def (",
        "f('$X')",
        "f(b'$X')",
        "f'a{b}$X'",
        "my$X()",
    ] {
        assert!(Pattern::parse(text).is_err(), "{text:?} was accepted");
    }
}
