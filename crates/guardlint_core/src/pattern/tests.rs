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
    // What the pattern does not mention may be there.
    assert_eq!(
        matches(
            pattern,
            "try:\n    a()\nexcept Exception:\n    pass\nelse:\n    b()"
        )
        .len(),
        1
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
        ("f'{x}' 'b'", "f'{x}' 'c'"),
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
fn stars_on_parameters_are_compared() {
    for (pattern, source) in [
        ("lambda *a: 1", "lambda **a: 1"),
        ("lambda **a: 1", "lambda *a: 1"),
        ("lambda *$A: 1", "lambda **a: 1"),
        ("lambda **$A: 1", "lambda a: 1"),
        ("def f(*a): pass", "def f(**a): pass"),
    ] {
        assert!(matches(pattern, source).is_empty(), "{pattern}: {source}");
    }
    assert_eq!(matches("lambda *$A: 1", "lambda *a: 1").len(), 1);
    for source in ["lambda a: 1", "lambda *a: 1", "lambda **a: 1"] {
        assert_eq!(matches("lambda $A: 1", source).len(), 1, "{source}");
    }
    for any in ["def f($$$_): pass", "def f(*$$$_): pass"] {
        assert_eq!(matches(any, "def f(a, *b, c, **d): pass").len(), 1);
    }
}

#[test]
fn unpacked_dictionaries_are_compared() {
    for (pattern, source) in [
        ("f({a: b, **c})", "f({**a, b: c})"),
        ("f({**a, **b})", "f({a: b})"),
        ("f({$K: $V})", "f({**a, **b})"),
        ("f({**$A, **$B})", "f({a: b})"),
        ("f({$K: $V, **$$$_})", "f({**a, **b})"),
    ] {
        assert!(matches(pattern, source).is_empty(), "{pattern}: {source}");
    }
    assert_eq!(matches("f({a: b, **$C})", "f({a: b, **c})").len(), 1);
    assert_eq!(matches("$X | {**$X}", "a | {**a}\na | {**b}").len(), 1);
    for pattern in ["f({$$$K: $V})", "f({$K: $$$V})", "f({$$$K: $$$V})"] {
        for source in ["f({a: 1})", "f({a: 1, **b})", "f({**b, a: 1})"] {
            assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
        }
    }
    for pattern in ["f({a: $X, **$$$_})", "f({a: $X, $$$_: $$$_})"] {
        for source in ["f({a: 1})", "f({a: 1, b: 2})", "f({a: 1, **b, c: 2})"] {
            assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
        }
    }
}

#[test]
fn a_key_and_its_value_stay_together() {
    for (pattern, source) in [
        (
            "f({**$$$_, 'debug': $X, **$$$_})",
            "f({'mode': 'debug', 1: 2})",
        ),
        ("f({**$$$_, $K: 1, **$$$_}, $K)", "f({a: b, 1: c}, b)"),
        ("f({'a': $$$_, 'b': $X, **$$$_})", "f({'a': 'b', 1: 2})"),
        ("f({$$$_: 'b', **$$$_})", "f({'b': 1})"),
        ("f({$$$_: $V, **$$$_}, $V)", "f({a: 1}, a)"),
        ("f({$K: $V, $$$_: $$$_})", "f({**a, **b})"),
        ("f({**$$$X}, {**$$$X})", "f({a: b}, {**a, **b})"),
        ("f({**$$$_, **$$$X}, {**$$$X})", "f({a: b}, {**b})"),
        ("f({$K: $$$_, **$$$X}, {**$$$X})", "f({a: b}, {**b})"),
        ("f({**$$$X}, [$$$X])", "f({a: b}, [a, b])"),
    ] {
        assert!(matches(pattern, source).is_empty(), "{pattern}: {source}");
    }
    for (pattern, source) in [
        ("f({**$$$_, 'debug': $X, **$$$_})", "f({'debug': 1})"),
        (
            "f({**$$$_, 'debug': $X, **$$$_})",
            "f({1: 2, **a, 'debug': 3, **b, 4: 5})",
        ),
        ("f({**$$$_, $K: 1, **$$$_}, $K)", "f({a: b, c: 1}, c)"),
        ("f({'a': $$$V})", "f({'a': 1, 'b': 2, **c})"),
        ("f({'a': $$$_, 'b': $X})", "f({'a': 1, **c, 'b': 2})"),
        ("f({$$$K: 2})", "f({'a': 1, 'b': 2})"),
        ("f({$$$K: $$$V})", "f({})"),
        ("f({$$$X: $$$X})", "f({a: a})"),
        ("f({$$$K: $V}, [$$$K], $V)", "f({a: 1}, [a], 1)"),
        ("f({$$$K: $V}, $V)", "f({a: 1, **b}, b)"),
        ("f({$K: $$$V}, $K)", "f({**b, a: 1}, b)"),
        ("f({a: $$$V}, {**$$$V})", "f({a: b}, {**b})"),
        ("f({**$$$X}, {**$$$X})", "f({a: b, **c}, {a : b, ** c})"),
        ("f({**$$$X}, [$$$X])", "f({**a, **b}, [a, b])"),
        ("{$$$K: $V for $X in $Y}", "{a: b for a in c}"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
    }
}

#[test]
fn constants_in_cases_are_compared() {
    let code = |constant: &str| format!("match x:\n    case {constant}:\n        pass");
    for (one, other) in [("None", "True"), ("True", "False"), ("False", "None")] {
        assert_eq!(matches(&code(one), &code(one)).len(), 1);
        assert!(matches(&code(one), &code(other)).is_empty(), "{one}");
    }
}

#[test]
fn a_conversion_in_an_f_string_is_compared_when_the_pattern_has_one() {
    for source in ["f'{x}'", "f'{x!s}'", "f'{x=!s}'", "f'{x=:}'"] {
        assert!(matches("f'{$X!r}'", source).is_empty(), "{source}");
    }
    assert!(matches("f'{$X!r:>9}'", "f'{x=:>9}'").is_empty());
    assert!(matches("f'{$X=}'", "f'{x}'").is_empty());
    for (pattern, source) in [
        ("f'{$X=}'", "f'{x = }'"),
        ("f'{$X=}'", "f'{x=!r}'"),
        ("f'{$X=}'", "f'{x=!s}'"),
        ("f'{$X=}'", "f'{x=:}'"),
        ("f'{$X:}'", "f'{x}'"),
        ("f'{$X!r}'", "f'{x=}'"),
        ("f'{$X!r}'", "f'{x=!r}'"),
        ("f'{$X!r:>9}'", "f'{x=!r:>9}'"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
    }
    for source in ["f'{x}'", "f'{x!r}'", "f'{x=}'"] {
        assert_eq!(matches("f'{$X}'", source).len(), 1, "{source}");
    }
    assert_eq!(matches("f'{$X!r}'", "f'{x!r}'").len(), 1);
}

#[test]
fn a_type_parameter_can_leave_its_bound_open() {
    let pattern = "def $F[$T: $$$_]($$$_): $$$_";
    for given in ["T", "T: int", "T = int", "T: int = str"] {
        let source = format!("def f[{given}](): pass");
        assert_eq!(matches(pattern, &source).len(), 1, "{source}");
    }
}

#[test]
fn a_bound_is_not_a_default() {
    let given = ["T", "T: int", "T = int", "T: int = int"];
    for one in given {
        for other in given {
            let pattern = format!("class $C[{one}]: pass");
            let found = matches(&pattern, &format!("class A[{other}]: pass"));
            assert_eq!(found.len(), usize::from(one == other), "{one}: {other}");
        }
    }
}

#[test]
fn how_a_parameter_is_given_counts_when_the_pattern_says_it() {
    let sources = [
        "lambda x, /: 1",
        "lambda x: 1",
        "lambda *, x: 1",
        "lambda x, /, *, y: 1",
    ];
    for (pattern, expected) in [
        ("lambda $$$_, $X, **$$$_: 1", [true, true, true, true]),
        ("lambda $X, /, $$$_: 1", [true, false, false, true]),
        ("lambda $$$_, /, $X: 1", [false, true, true, true]),
        ("lambda $$$_, *, $X: 1", [false, false, true, true]),
        ("lambda $X, *, $$$_: 1", [true, true, false, true]),
        ("lambda *, $$$_: 1", [false, false, true, false]),
        ("lambda $$$_, /: 1", [true, false, false, false]),
        ("lambda $X, *, $$$_, y: 1", [false, false, false, true]),
        (
            "lambda $$$_, /, $X, *, $$$_: 1",
            [false, true, false, false],
        ),
    ] {
        for (source, expected) in sources.into_iter().zip(expected) {
            assert_eq!(
                !matches(pattern, source).is_empty(),
                expected,
                "{pattern}: {source}"
            );
        }
    }
}

#[test]
fn an_elif_is_found_like_an_if() {
    let source = "if a: x\nelif b: y\nelif c: y\nelse: z";
    assert_eq!(matches("if $X: y\nelse: z", source), ["elif c: y\nelse: z"]);
    assert_eq!(
        matches("if $X: $_\nelif $Y: $_\nelse: $_", source),
        ["elif b: y\nelif c: y\nelse: z"]
    );
    assert!(matches("if $X: y", source).is_empty());
    assert_eq!(matches("if $X: $_", "if a: x\nelif b: y"), ["elif b: y"]);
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
fn a_blank_takes_one_argument_however_it_is_given() {
    for source in ["f(1)", "f(k=1)", "f(*a)", "f(**a)"] {
        assert_eq!(matches("f($X)", source), [source]);
    }
    for source in ["f()", "f(1, k=1)", "f(*a, **b)"] {
        assert!(matches("f($X)", source).is_empty(), "{source}");
    }
    assert_eq!(matches("f($X, k=1)", "f(k=1, j=2)").len(), 1);
    // The blank holds the whole argument, with its name or stars.
    assert_eq!(matches("f($X) == g($X)", "f(k=1) == g(k=1)").len(), 1);
    for source in ["f(k=1) == g(1)", "f(*a) == g(a)", "f(**a) == g(a)"] {
        assert!(matches("f($X) == g($X)", source).is_empty(), "{source}");
    }
    assert_eq!(
        matches("class $C($X):\n    $$$B", "class A(metaclass=M): pass").len(),
        1
    );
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
fn named_arguments_do_not_have_to_be_tried_in_every_order() {
    let source = format!(
        "f({})",
        (0..200).map(|i| format!("a{i}={i}, ")).collect::<String>()
    );
    let certain = |pattern: &str| -> Vec<bool> {
        let module = ruff_python_parser::parse_module(&source)
            .unwrap()
            .into_syntax();
        Pattern::parse(pattern)
            .unwrap()
            .find_in(&Tree::of_module(&module, &source), &source)
            .iter()
            .map(|found| found.certain)
            .collect()
    };
    let pairs = "$A=$B, $C=$D, $E=$F, $G=$H, $I=$J, $K=$L, $M=$N, $O=$P";
    // The call has far more arguments than this pattern, so it can't match.
    assert!(certain(&format!("f({pairs})")).is_empty());
    assert_eq!(certain(&format!("f($$$_, {pairs})")), [true]);
    assert_eq!(certain(&format!("f($$$_, {pairs}, a7=$_)")), [true]);
    assert!(certain(&format!("f($$$_, {pairs}, zz=1)")).is_empty());
    assert!(certain(&format!("f($$$_, {pairs}, $Q=$R, $_='x')")).is_empty());
    assert!(certain(&format!("f(1, $$$_, {pairs})")).is_empty());
    assert!(certain(&format!("f(*$_, $$$_, {pairs})")).is_empty());
    assert_eq!(certain(&format!("f($_, $$$_, {pairs})")), [true]);
}

#[test]
fn unpacked_and_named_arguments_match_in_any_order() {
    for source in ["f(**a, b=1)", "f(b=1, **a)", "f(c, *d, **a)", "f(**a, **b)"] {
        assert_eq!(matches("$F($$$_, **$X)", source).len(), 1, "{source}");
    }
    assert!(matches("$F($$$_, **$X)", "f(a, b=1)").is_empty());
    assert_eq!(matches("f(b=1, **$X)", "f(**a, b=1)").len(), 1);
    // Which argument a blank takes matters when the blank is used again.
    assert_eq!(
        matches("h(f($$$_, **$X), $X)", "h(f(**a, **b), b)").len(),
        1
    );
    assert_eq!(
        matches("h(f($$$A, $K=$V), $$$A)", "h(f(1, a=2, b=3), 1, a=2)").len(),
        1
    );
    for source in ["f()", "f(a=1)", "f(a=1, **b)"] {
        assert_eq!(matches("f(**$$$X)", source).len(), 1, "{source}");
    }
    assert!(matches("f(**$$$X)", "f(1)").is_empty());
}

#[test]
fn many_holds_the_same_whatever_is_around_it() {
    for (pattern, source) in [
        ("$F(**$$$K) == {**$$$K}", "f(**a) == {**a}"),
        ("type $A[$$$T] = tuple[$$$T]", "type A[B] = tuple[B]"),
        ("type $A[$$$T] = $B[$$$T]", "type A[B] = C[B]"),
        (
            "def $F(*$$$A, **$$$K): return $G(*$$$A, **$$$K)",
            "def f(*args: int, **kwargs): return g(*args, **kwargs)",
        ),
        (
            "def $F($$$A): return $G($$$A)",
            "def f(a, *b): return g(a, *b)",
        ),
        ("def $F(*$$$A): return $G($$$A)", "def f(*b): return g(*b)"),
        ("(f(**$$$K), g($$$K))", "(f(k=1), g(k=1))"),
        ("(f(**$$$K), g($$$K))", "(f(**a, k=1), g(**a, k=1))"),
        ("(g($$$K), f(**$$$K))", "(g(**a), f(**a))"),
        ("(f(**$$$K), g($$$K), {**$$$K})", "(f(), g(), {})"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
    }
    assert!(matches("$F(**$$$K) == {**$$$K}", "f(**a) == {**b}").is_empty());
    assert!(matches("(f($$$K), g($$$K))", "(f(**a), g(a))").is_empty());
}

#[test]
fn long_lists_and_long_files_are_compared_fully() {
    let names = |count| (0..count).map(|i| format!("name{i}, ")).collect::<String>();
    let twice = "[$$$_, $X, $$$_, $X, $$$_]";
    assert!(matches(twice, &format!("[{}]", names(400))).is_empty());
    let source = format!("[{}]\n", names(30)).repeat(2000);
    assert!(matches(twice, &source).is_empty());
    assert_eq!(
        matches("f([$$$_, 3])", &format!("f([{}3])", "1, ".repeat(50_000))).len(),
        1
    );
    // Long texts that differ only in the middle.
    let ends = "x".repeat(40);
    let source: String = (0..5_000)
        .map(|i| format!("'{ends}{i:06}{ends}' == 1\n"))
        .collect();
    assert!(matches("$X == $X", &source).is_empty());
}

#[test]
fn named_parts_of_a_case_are_arguments_too() {
    let code = |case: &str| format!("match v:\n    case {case}:\n        pass");
    for (pattern, case) in [
        ("C($$$X)", "C(1, 2, x=1)"),
        ("C($$$X)", "C()"),
        ("C($$$X, y=1)", "C(0, y=1, x=2)"),
        ("C(x=$A, y=$B)", "C(y=1, x=2)"),
    ] {
        assert_eq!(
            matches(&code(pattern), &code(case)).len(),
            1,
            "{pattern}: {case}"
        );
    }
    for (pattern, case) in [
        ("C($$$X, y=1)", "C(y=2)"),
        ("C($X)", "C(x=1)"),
        ("[$$$X]", "C(x=1)"),
    ] {
        assert!(
            matches(&code(pattern), &code(case)).is_empty(),
            "{pattern}: {case}"
        );
    }
}

#[test]
fn many_takes_any_number_of_with_items_and_type_parameters() {
    let with = "with $$$_:\n    $$$_";
    for items in ["a", "a, b", "a as b, c", "(a as b, c as d)"] {
        assert_eq!(
            matches(with, &format!("with {items}:\n    c()")).len(),
            1,
            "{items}"
        );
    }
    assert!(matches("with $$$_, lock:\n    $$$_", "with a, b:\n    c()").is_empty());
    assert_eq!(
        matches("with $$$_, lock:\n    $$$_", "with a, b, lock:\n    c()").len(),
        1
    );
    for (pattern, kept) in [
        ("def $F[$$$_]($$$_):\n    $$$_", "(a):\n    pass"),
        ("class $F[$$$_]:\n    $$$_", ":\n    pass"),
    ] {
        let word = pattern.split(' ').next().unwrap();
        for parameters in ["", "[T]", "[T, U: int]", "[T, *Ts, **P]"] {
            let source = format!("{word} f{parameters}{kept}");
            assert_eq!(matches(pattern, &source).len(), 1, "{source}");
        }
    }
    assert!(matches("def $F[$T]():\n    pass", "def f(): pass").is_empty());
    for source in ["type A = int", "type A[T, U] = int"] {
        assert_eq!(matches("type $A[$$$_] = $B", source).len(), 1, "{source}");
    }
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
        "f'a{b}' '$X'",
        "my$X()",
        "import my.$X",
        "from $X.internal import $Y",
        "from .$X.internal import $Y",
        "import $X.testing",
        "import $X.testing as $Y",
        "$NAME_view($$$_)",
        "$Xé()",
        "f($$$REST_of)",
        "f($X_file=1)",
        "@$NAME_view\ndef $F(): $$$_",
        "def $NAME_view(): $$$_",
        "$X$Y()",
        "$_private()",
    ] {
        assert!(Pattern::parse(text).is_err(), "{text:?} was accepted");
    }
}

#[test]
fn a_blank_ends_where_its_name_does() {
    for (pattern, source) in [
        ("$X.internal", "a.b.internal"),
        ("$X.internal()", "a.internal()"),
        ("$X_1.internal", "a.internal"),
        ("from $X import internal", "from a.b import internal"),
        ("from .$X import $Y", "from .a.b import c"),
        ("import $X as $Y", "import a.b as c"),
    ] {
        assert_eq!(matches(pattern, source).len(), 1, "{pattern}: {source}");
    }
}
