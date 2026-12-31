//! Compares a value in the list with the same field of the file. The file is YAML, and each JSON text is YAML too.
//!
//! JSON of the server with the same key two times keeps the last one here, and a number has 64 bits. .NET compares the text of the
//! numbers and sees both keys, so its rows for them are not here.

use agent_framework_core::types::Error;
use serde_json::Value;

use crate::kit::{ROOT, Shop, entry_with, load, text, with};

/// Loads a skill with this value in the list and this one in the file.
async fn compare(listed: &str, found: &str) -> Result<String, Error> {
    let content = format!(
        "---\nname: unit-converter\ndescription: Convert units.\nfuture: {found}\n---\nInstructions."
    );
    let listed: Value = serde_json::from_str(listed).unwrap();
    let entry = with(entry_with(ROOT, &content), "/frontmatter/future", listed);
    let shop = Shop::with(entry).reads(move |_| Ok(text(&content)));
    load(&shop.skill().await).await
}

#[tokio::test]
async fn deep_equals_equivalent_values_returns_true_and_null() {
    for (listed, found) in [
        ("null", "null"),
        ("true", "true"),
        ("1", "1.0e0"),
        ("[1,true,null]", "[1.0e0,true,null]"),
        (r#"{"first":1,"second":2}"#, r#"{"second":2,"first":1}"#),
        (r#"{"value":1}"#, r#"{"value":1.0e0}"#),
        (r#"{"value":0}"#, r#"{"value":-0.0}"#),
        (r#"{"value":"\u0061"}"#, r#"{"value":"a"}"#),
        (
            r#"{"nested":[{"a":null,"b":true},[],{}]}"#,
            r#"{"nested":[{"b":true,"a":null},[],{}]}"#,
        ),
    ] {
        let result = compare(listed, found).await;
        assert!(result.is_ok(), "{listed} {found}: {result:?}");
    }
}

#[tokio::test]
async fn deep_equals_different_or_ambiguous_values_returns_false_and_json_pointer() {
    for (listed, found, place) in [
        (r#"{"value":1}"#, r#"{"value":"1"}"#, "/value"),
        (r#"{"value":true}"#, r#"{"value":false}"#, "/value"),
        (r#"{"value":null}"#, "{}", "/value"),
        ("{}", r#"{"value":null}"#, "/value"),
        (r#"{"Value":1}"#, r#"{"value":1}"#, "/value"),
        (r#"{"value":"text"}"#, r#"{"value":" text "}"#, "/value"),
        (
            r#"{"value":9007199254740992}"#,
            r#"{"value":9007199254740993}"#,
            "/value",
        ),
        (r#"{"items":[1,2]}"#, r#"{"items":[2,1]}"#, "/items/0"),
        (r#"{"items":[1,2]}"#, r#"{"items":[1]}"#, "/items/1"),
        (r#"{"items":[1]}"#, r#"{"items":[1,2]}"#, "/items/1"),
        (
            r#"{"items":[{"value":true}]}"#,
            r#"{"items":[{"value":null}]}"#,
            "/items/0/value",
        ),
        (r#"{"a/b~c":{"":1}}"#, r#"{"a/b~c":{"":2}}"#, "/a~1b~0c/"),
        ("{}", "[]", ""),
    ] {
        let error = compare(listed, found).await.unwrap_err();
        let expected = format!("JSON pointer '/future{place}'");
        // Of two different names the first difference can be either one.
        let other = expected.replace("/value'", "/Value'");
        let text = error.message();
        assert!(text.contains(&expected) || text.contains(&other), "{text}");
    }
    // The file is read by us, so a key that is there two times is an error.
    let error = compare(r#"{"value":1}"#, r#"{"value":1,"value":1}"#).await;
    let error = error.unwrap_err();
    assert!(error.message().contains("invalid frontmatter"), "{error}");
}
