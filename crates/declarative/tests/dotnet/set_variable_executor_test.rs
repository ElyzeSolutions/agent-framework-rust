//! `SetVariable`.

use serde_json::{Value as Json, json};

use crate::support::flow::refused;
use crate::variables::{acted, set};

#[test]
fn invalid_model() {
    let error = refused(&json!({"actions": [{"kind": "SetVariable", "id": "set"}]}));
    let error = error.to_string();
    let start = "Failed to build graph-based workflow: Action 'SetVariable' is missing required field 'variable'. Action: set (";
    let names = error.strip_prefix(start);
    assert!(matches!(names, Some("id, kind)" | "kind, id)")), "{error}");
}

#[tokio::test]
async fn set_numeric_value_async() {
    assert_eq!(set(Json::Null, json!(42)).await, 42);
}

#[tokio::test]
async fn set_string_value_async() {
    assert_eq!(set(Json::Null, json!("Text")).await, "Text");
}

#[tokio::test]
async fn set_boolean_value_async() {
    assert_eq!(set(Json::Null, json!(true)).await, true);
}

#[tokio::test]
async fn set_boolean_expression_async() {
    assert_eq!(set(Json::Null, json!("=true || false")).await, true);
}

#[tokio::test]
async fn set_number_expression_async() {
    assert_eq!(set(Json::Null, json!("=9 - 3")).await, 6);
}

#[tokio::test]
async fn set_string_expression_async() {
    assert_eq!(
        set(Json::Null, json!("=Concatenate(\"A\", \"B\", \"C\")")).await,
        "ABC"
    );
}

#[tokio::test]
async fn set_boolean_variable_async() {
    assert_eq!(set(json!(true), json!("=Local.Source")).await, true);
}

#[tokio::test]
async fn set_number_variable_async() {
    assert_eq!(set(json!(321), json!("=Local.Source")).await, 321);
}

#[tokio::test]
async fn set_string_variable_async() {
    assert_eq!(set(json!("Test"), json!("=Local.Source")).await, "Test");
}

#[tokio::test]
async fn update_existing_value_async() {
    let action = json!({"kind": "SetVariable", "variable": "Local.VarA", "value": 42});
    let ran = acted(json!({"Local.VarA": 33}), action).await;
    assert_eq!(ran.get("Local.VarA"), 42);
}
