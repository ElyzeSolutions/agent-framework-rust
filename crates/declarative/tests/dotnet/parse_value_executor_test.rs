//! Values that become another kind.

use serde_json::{Value as Json, json};

use crate::support::flow::{refused, run};

/// The value of `Local.Target`.
async fn parse(kind: Json, value: Json) -> Json {
    let action = json!({"kind": "ParseValue", "variable": "Local.Target", "valueType": kind, "value": value});
    run(json!([action])).await.get("Local.Target").clone()
}

#[tokio::test]
async fn parse_record_async() {
    let kind = json!({"kind": "Record", "properties": {"key1": {"type": "String"}}});
    let value = parse(kind.clone(), json!("{ \"key1\": \"val1\" }")).await;
    assert_eq!(value, json!({"key1": "val1"}));
    let more = parse(kind.clone(), json!("{\"key1\": \"val1\", \"more\": 1}")).await;
    assert_eq!(
        more,
        json!({"key1": "val1"}),
        "only the fields of the definition"
    );
    assert_eq!(parse(kind, json!("{}")).await, json!({"key1": null}));
}

#[tokio::test]
async fn parse_table_async() {
    let value = parse(json!("Table"), json!("[\"apple\",\"banana\",\"cat\"]")).await;
    assert_eq!(value, json!(["apple", "banana", "cat"]));
}

#[tokio::test]
async fn parse_boolean_async() {
    assert_eq!(parse(json!("Boolean"), json!("True")).await, true);
}

#[tokio::test]
async fn parse_number_async() {
    assert_eq!(parse(json!("Number"), json!("42")).await, 42);
}

#[tokio::test]
async fn parse_string_async() {
    assert_eq!(
        parse(json!("String"), json!("Hello, World!")).await,
        "Hello, World!"
    );
}

/// .NET finds this only when the action runs.
#[test]
fn parse_unsupported_type_fails_async() {
    for kind in ["Color", "Any"] {
        let action = json!({
            "kind": "ParseValue",
            "id": "parse",
            "variable": "Local.Target",
            "valueType": kind,
            "value": "x",
        });
        assert_eq!(
            refused(&json!({"actions": [action]})).to_string(),
            format!(
                "Failed to build graph-based workflow: Action 'parse' (ParseValue): the value type '{kind}' is not supported"
            )
        );
    }
}
