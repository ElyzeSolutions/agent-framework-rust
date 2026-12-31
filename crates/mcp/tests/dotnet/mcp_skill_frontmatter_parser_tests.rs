//! Reads the metadata of a `SKILL.md`. A skill loads only when they are equal to the list, so the list has the expected JSON.

use agent_framework_core::types::Error;
use serde_json::{Value, json};

use crate::kit::{Shop, dynamic, load, load_failure, text, with};

/// Loads a `SKILL.md` while the list has this metadata. A server without a list of files needs no digest.
async fn read(content: &str, listed: Value) -> Result<String, Error> {
    load(&shop(content, listed).skill().await).await
}

fn shop(content: &str, listed: Value) -> Shop {
    let answer = text(content);
    let skill = with(dynamic(), "/frontmatter", listed);
    Shop::with(skill).reads(move |_| Ok(answer.clone()))
}

/// Metadata with a name, a description and this value.
fn listed(value: &Value) -> Value {
    json!({"name": "unit-converter", "description": "An example skill", "value": value})
}

const START: &str = "name: unit-converter\ndescription: An example skill\n";

async fn reads_value(yaml: &str, expected: &Value) {
    let content = format!("---\n{START}value: {yaml}\n---");
    let result = read(&content, listed(expected)).await;
    assert!(result.is_ok(), "{yaml:?}: {result:?}");
}

/// The reason why the file is refused before it is compared.
async fn invalid(content: &str) -> String {
    let skill = shop(content, listed(&Value::Null)).skill().await;
    let reason = load_failure(&skill).await;
    let expected = "contains invalid frontmatter: ";
    assert!(reason.contains(expected), "{content:?}: {reason}");
    reason
}

#[tokio::test]
async fn parse_preserves_complete_frontmatter() {
    let content = r#"---
name: unit-converter
description: An example skill
license: MIT
compatibility: Any runtime
allowed-tools: read write
metadata:
  Owner: Example
  owner: Other
future:
  values: [true, false, 42, 1.25, "123", null, {}, []]
explicit-null: null
Name: Distinct field
---
# Instructions
This is not valid YAML: [
"#;
    let listed = json!({
        "name": "unit-converter",
        "description": "An example skill",
        "license": "MIT",
        "compatibility": "Any runtime",
        "allowed-tools": "read write",
        "metadata": {"Owner": "Example", "owner": "Other"},
        "future": {"values": [true, false, 42, 1.25, "123", null, {}, []]},
        "explicit-null": null,
        "Name": "Distinct field",
    });
    assert_eq!(read(content, listed).await.unwrap(), content);
}

#[tokio::test]
async fn parse_scalars_uses_json_compatible_types() {
    // A number has 64 bits, so 40 digits and `1e9999` of the .NET test are not here.
    for (yaml, expected) in [
        ("true", json!(true)),
        ("false", json!(false)),
        ("null", json!(null)),
        ("", json!(null)),
        ("0", json!(0)),
        ("-0", json!(-0.0)),
        ("-12", json!(-12)),
        ("0.125", json!(0.125)),
        ("1e+300", json!(1e300)),
        ("9007199254740993", json!(9_007_199_254_740_993_i64)),
        ("'true'", json!("true")),
        ("\"42\"", json!("42")),
        ("''", json!("")),
        ("01", json!("01")),
        ("0x10", json!("0x10")),
        ("0o10", json!("0o10")),
        ("+12", json!("+12")),
        (".5", json!(".5")),
        ("1.", json!("1.")),
        ("True", json!("True")),
        ("False", json!("False")),
        ("NULL", json!("NULL")),
        ("~", json!("~")),
        ("yes", json!("yes")),
        ("2026-11-03", json!("2026-11-03")),
        (".inf", json!(".inf")),
        (".nan", json!(".nan")),
        ("123abc", json!("123abc")),
    ] {
        reads_value(yaml, &expected).await;
    }
}

#[tokio::test]
async fn parse_strings_uses_yaml_decoding() {
    for (yaml, expected) in [
        ("plain text # comment", "plain text"),
        ("'single ''quoted'' text'", "single 'quoted' text"),
        (r#""line\nbreak\t\u0061""#, "line\nbreak\ta"),
        (r#""\U0001F600""#, "\u{1f600}"),
        ("\"  padded  \"", "  padded  "),
        ("'value # not a comment'", "value # not a comment"),
        ("|\n  first\n  second", "first\nsecond\n"),
        ("|-\n  first\n  second", "first\nsecond"),
        ("|-\n  true", "true"),
        ("|-\n  null", "null"),
        ("|-\n  42", "42"),
        ("|+\n  first\n\n", "first\n\n\n"),
        (">\n  first\n  second", "first second\n"),
        (">-\n  first\n  second", "first second"),
        ("\"first\n  second\"", "first second"),
    ] {
        reads_value(yaml, &json!(expected)).await;
    }
}

#[tokio::test]
async fn parse_delimiters_accepts_bom_line_endings_and_trailing_whitespace() {
    for (mark, line, end) in [
        ("", "\n", ""),
        ("\u{feff}", "\n", "\n"),
        ("", "\r\n", " \t"),
        ("\u{feff}", "\r\n", "\r\nbody"),
    ] {
        let start = START.replace('\n', line);
        let content =
            format!("{mark}--- \t{line}{start}value: |{line}  first{line}  second{line}---{end}");
        let result = read(&content, listed(&json!("first\nsecond\n"))).await;
        assert!(result.is_ok(), "{content:?}: {result:?}");
    }
}

#[tokio::test]
async fn parse_supported_mappings_returns_object() {
    for content in [
        "---\n{}\n---",
        "---\n{first: {value: 1}, second: [two, three]}\n---",
        "---\n# comment\nvalue: 1 # inline comment\n...\n---",
        "---\n\"true\": value\n\"42\": other\n\"\": empty\n\"<<\": literal\n---",
    ] {
        // They are read, and then they are not the metadata of the list.
        let skill = shop(content, listed(&json!(0))).skill().await;
        let reason = load_failure(&skill).await;
        assert!(reason.contains("advertised metadata"), "{reason}");
    }
}

#[tokio::test]
async fn parse_invalid_or_unsupported_frontmatter_throws() {
    for content in [
        "",
        "name: example",
        "\n---\nname: example\n---",
        "\u{feff}\u{feff}---\nname: example\n---",
        " ---\nname: example\n---",
        "--- invalid\nname: example\n---",
        "---\nname: example",
        "---\nname: example\n ---",
        "---\nname: example\n--- invalid",
        "---\n---",
        "---\n# comment only\n---",
        "---\nnull\n---",
        "---\nvalue\n---",
        "---\n[]\n---",
        "---\nvalue: [invalid\n---",
        "---\nvalue: \"\\q\"\n---",
        "---\nvalue: 1\n...\n--- # second document\nother: 2\n---",
        "---\nname: first\nname: second\n---",
        "---\nname: first\n\"\\u006eame\": second\n---",
        "---\nfuture: {key: first, key: second}\n---",
        "---\nfuture: [{key: first, key: second}]\n---",
        "---\n42: value\n---",
        "---\ntrue: value\n---",
        "---\nnull: value\n---",
        "---\n? [complex, key]\n: value\n---",
        "---\nvalue: !custom text\n---",
        "---\nvalue: !!str 123\n---",
        "---\n!custom {key: value}\n---",
        "---\nvalue: &anchor text\n---",
        "---\nvalue: &anchor [one]\n---",
        "---\nvalue: &anchor {key: value}\n---",
        "---\nvalue: *missing\n---",
        "---\n&anchor key: value\n---",
        "---\n!custom key: value\n---",
        "---\n<<: {key: value}\n---",
    ] {
        invalid(content).await;
    }
}

#[tokio::test]
async fn parse_invalid_unicode_escape_throws_instead_of_replacing_value_or_key() {
    for scalar in [
        r#""\uD800""#,
        r#""\uDC00""#,
        r#""\uD800\uD800""#,
        r#""\uDC00\uD800""#,
        r#""\U00110000""#,
        r#""\UFFFFFFFF""#,
    ] {
        invalid(&format!("---\nvalue: {scalar}\n---")).await;
        invalid(&format!("---\n{scalar}: value\n---")).await;
    }
}

#[tokio::test]
async fn parse_long_scalar_preserves_value() {
    let long = "a".repeat(100_000);
    reads_value(&long, &json!(long)).await;
    // A number of this length has no exact value in 64 bits. An error is better than another number.
    invalid(&format!("---\nvalue: {}\n---", "1".repeat(100_000))).await;
}

/// Values in each other, with this many levels. The metadata themselves are one more level.
async fn check_depth(open: &str, close: &str, wrap: fn(Value) -> Value) {
    let yaml = |depth: usize| format!("{}0{}", open.repeat(depth), close.repeat(depth));
    let expected = (0..63).fold(json!(0), |value, _| wrap(value));
    reads_value(&yaml(63), &expected).await;
    for depth in [64, 1000] {
        let reason = invalid(&format!("---\nvalue: {}\n---", yaml(depth))).await;
        assert!(reason.contains("maximum nesting depth of 64"), "{reason}");
    }
}

#[tokio::test]
async fn parse_sequence_depth_enforces_limit_including_root_mapping() {
    check_depth("[", "]", |value| json!([value])).await;
}

#[tokio::test]
async fn parse_mapping_depth_enforces_limit_including_root_mapping() {
    check_depth("{key: ", "}", |value| json!({"key": value})).await;
}
