//! JSON texts that become records and tables with the fields of the definition.

use serde_json::{Value as Json, json};

use crate::support::flow::Flow;

/// What `ParseValue` makes of a JSON text with this one field, or its error.
async fn parse(kind: &str, fields: Json, text: &str) -> Result<Json, String> {
    let kind = json!({"kind": kind, "properties": fields});
    let parse =
        json!({"kind": "ParseValue", "variable": "Local.Target", "valueType": kind, "value": text});
    let ran = Flow::of(json!([parse])).try_run(json!({})).await;
    let target = |value: &Json| value.clone();
    ran.map(|ran| target(ran.get("Local.Target")))
        .map_err(|error| error.to_string())
}

/// The error names the field and never shows the value.
#[tokio::test]
async fn parse_record_reports_invalid_typed_field() {
    for (kind, value, place) in [
        (json!("DateTime"), json!("not-a-date"), "'field'"),
        (json!("Number"), json!("secret"), "'field'"),
        (json!("Boolean"), json!("secret"), "'field'"),
        (json!("Table"), json!("secret"), "'field'"),
        (
            json!({"kind": "Table", "properties": {"name": "String"}}),
            json!([{"name": "pen"}, 42]),
            "'field[]'",
        ),
    ] {
        let text = json!({"field": value}).to_string();
        let error = parse("Record", json!({"field": kind}), &text).await;
        let error = error.unwrap_err();
        assert!(error.contains(place), "{error}");
        assert!(!error.contains("secret") && !error.contains("not-a-date"));
    }
}

#[tokio::test]
async fn parse_record_array_with_multiple_records_throws() {
    let id = || json!({"id": "Number"});
    let one = parse("Record", id(), "[{\"id\": 1}]").await;
    assert_eq!(one.unwrap(), json!({"id": 1}));
    let two = parse("Record", id(), "[{\"id\": 1}, {\"id\": 2}]").await;
    assert!(two.unwrap_err().contains("a record"));
}

#[tokio::test]
async fn parse_record_invalid_root_kind_throws() {
    for text in ["\"not-an-object\"", "not JSON", "7", "[[1]]"] {
        let error = parse("Record", json!({"text": "String"}), text).await;
        assert!(error.unwrap_err().contains("needs a record"), "{text}");
    }
}

/// One record is a table with one row. A field that the definition does not name is not there.
#[tokio::test]
async fn parse_list_object_uses_record_schema() {
    let text = "{\"count\": 2147483648, \"label\": null, \"ignored\": true}";
    let fields = json!({"count": "Number", "label": "String"});
    let rows = parse("Table", fields, text).await.unwrap();
    assert_eq!(rows, json!([{"count": 2_147_483_648_u32, "label": null}]));
}
