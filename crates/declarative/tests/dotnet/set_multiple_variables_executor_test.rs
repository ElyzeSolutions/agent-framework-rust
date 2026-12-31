//! `SetMultipleVariables`.

use serde_json::{Value as Json, json};

use crate::variables::acted;

/// The values after an action that sets all of them.
async fn all(before: Json, assignments: &[(&str, Json)], expected: Json) {
    let list = assignments.iter();
    let list =
        list.map(|(name, value)| json!({"variable": format!("Local.{name}"), "value": value}));
    let action = json!({"kind": "SetMultipleVariables", "assignments": list.collect::<Vec<_>>()});
    let ran = acted(before, action).await;
    for (name, value) in expected.as_object().unwrap() {
        assert_eq!(&ran.get("Local")[name], value, "{name}");
    }
}

#[tokio::test]
async fn set_multiple_variables_async() {
    let given = [
        ("Variable1", json!(42)),
        ("Variable2", json!("Test")),
        ("Variable3", json!(true)),
    ];
    let expected = json!({"Variable1": 42, "Variable2": "Test", "Variable3": true});
    all(json!({}), &given, expected).await;
}

#[tokio::test]
async fn set_multiple_variables_with_expressions_async() {
    let given = [
        ("CalcVariable", json!("=Local.SourceNumber * 2")),
        (
            "ConcatVariable",
            json!("=Concatenate(Local.SourceText, \" World\")"),
        ),
        ("BoolVariable", json!("=Local.SourceNumber > 5")),
    ];
    let expected =
        json!({"CalcVariable": 20, "ConcatVariable": "Hello World", "BoolVariable": true});
    let before = json!({"Local.SourceNumber": 10, "Local.SourceText": "Hello"});
    all(before, &given, expected).await;
}

#[tokio::test]
async fn set_multiple_variables_with_variable_references_async() {
    let given = [
        ("Target1", json!("=Local.Source1")),
        ("Target2", json!("=Local.Source2")),
    ];
    let before = json!({"Local.Source1": 123, "Local.Source2": "Reference"});
    all(
        before,
        &given,
        json!({"Target1": 123, "Target2": "Reference"}),
    )
    .await;
}

#[tokio::test]
async fn set_multiple_variables_with_null_values_async() {
    let given = [
        ("NullVar1", Json::Null),
        ("NormalVar", json!("NotNull")),
        ("NullVar2", Json::Null),
    ];
    let before = json!({"Local.NullVar1": "old"});
    all(
        before,
        &given,
        json!({"NullVar1": null, "NormalVar": "NotNull", "NullVar2": null}),
    )
    .await;
}

#[tokio::test]
async fn set_multiple_variables_update_existing_async() {
    let given = [
        ("ExistingVar1", json!(111)),
        ("ExistingVar2", json!("NewValue")),
        ("NewVar", json!(false)),
    ];
    let before = json!({"Local.ExistingVar1": 999, "Local.ExistingVar2": "OldValue"});
    let expected = json!({"ExistingVar1": 111, "ExistingVar2": "NewValue", "NewVar": false});
    all(before, &given, expected).await;
}
