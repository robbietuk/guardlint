//! Rules made of a code pattern or a regular expression.

use super::findings;

#[test]
fn patterns_and_text_rules_find_shapes_and_comments() {
    let config = r#"
select = []
[[pattern]]
id = "swallow"
match = """
try:
    $$$BODY
except $ERROR:
    pass
"""
message = "Handle it."
[[text]]
id = "compat"
regex = "(?i)backwards? compat"
in = "comments"
message = "Delete it."
"#;
    let source = "try:\n    a()\n    b()\nexcept ValueError:\n    pass\n\
                  x = 'backwards compat'  # Backward compat\n";
    assert_eq!(
        findings(&[("guardlint.toml", config), ("a.py", source)]),
        ["1 local/swallow", "6 local/compat"]
    );
}

#[test]
fn a_text_rule_finds_the_end_of_a_windows_line() {
    let config = "select = []\n[[text]]\nid = \"end\"\nregex = \"foo$\"\nmessage = \"No.\"\n";
    assert_eq!(
        findings(&[
            ("guardlint.toml", config),
            ("a.py", "x = 1  # foo\r\ny = 1\r\n")
        ]),
        ["1 local/end"]
    );
}
