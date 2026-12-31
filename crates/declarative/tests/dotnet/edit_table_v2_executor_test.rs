//! `EditTableV2`.

use serde_json::{Value as Json, json};

use crate::support::flow::{after, refused, run};
use crate::tables::{self, change_v2, edit_with_restart, rows};

async fn edit(table: Json, changes: &[(&str, Json)]) -> (Json, Json) {
    tables::edit(change_v2, table, changes).await
}

/// The error of a change without a value. .NET finds it only when the action runs.
fn error(kind: &str) -> String {
    let action = json!({
        "kind": "EditTableV2",
        "id": "edit",
        "itemsVariable": "Local.MyTable",
        "changeType": {"kind": kind},
    });
    refused(&json!({"actions": [action]})).to_string()
}

#[tokio::test]
async fn remove_with_blank_value_does_not_queue_value_updates_async() {
    let nothing = json!("=If(false, Table({id: 1}))");
    let left = edit(rows(&[1]), &[("Remove", nothing)]).await;
    assert_eq!(left, (rows(&[1]), json!("existing-value")));
}

#[test]
fn invalid_model_null_items_variable() {
    let action = json!({
        "kind": "EditTableV2",
        "id": "edit",
        "changeType": {"kind": "AddItemOperation", "value": "test"},
    });
    let error = refused(&json!({"actions": [action]})).to_string();
    assert!(
        error.contains("the field 'table' must name a variable"),
        "{error}"
    );
}

#[test]
fn invalid_model_add_item_operation_null_value_async() {
    let error = error("AddItemOperation");
    assert!(
        error.contains("the change 'Add' needs a 'value'"),
        "{error}"
    );
}

#[test]
fn invalid_model_remove_item_operation_null_value_async() {
    let error = error("RemoveItemOperation");
    assert!(
        error.contains("the change 'Remove' needs a 'value'"),
        "{error}"
    );
}

#[tokio::test]
async fn remove_item_operation_non_table_value_async() {
    let left = edit(json!(["Item1"]), &[("Remove", json!("NotATable"))]).await;
    assert_eq!(left.0, json!(["Item1"]));
}

#[tokio::test]
async fn add_item_operation_with_single_field_record_async() {
    let left = edit(json!([]), &[("Add", json!({"Name": "John"}))]).await;
    assert_eq!(left.0, json!([{"Name": "John"}]));
}

/// The table keeps the plain text. A formula reads it as the field `Value`, as in .NET.
#[tokio::test]
async fn add_item_operation_with_scalar_value_async() {
    let actions = json!([
        change_v2("Add", &json!("TestValue")),
        {"kind": "SetVariable", "variable": "Local.Read", "value": "=First(Local.MyTable).Value"},
    ]);
    let ran = run(after(json!({"Local.MyTable": []}), actions)).await;
    assert_eq!(ran.get("Local.MyTable"), &json!(["TestValue"]));
    assert_eq!(ran.get("Local.Read"), "TestValue");
}

#[tokio::test]
async fn consecutive_add_item_operations_preserve_table_async() {
    let adds = [("Add", json!("First")), ("Add", json!("Second"))];
    assert_eq!(
        edit(json!(["Initial"]), &adds).await.0,
        json!(["Initial", "First", "Second"])
    );
}

#[tokio::test]
async fn clear_items_operation_async() {
    assert_eq!(
        edit(json!(["Item1", "Item2"]), &[("Clear", Json::Null)])
            .await
            .0,
        json!([])
    );
}

#[tokio::test]
async fn clear_then_restore_then_add_preserves_table_async() {
    assert_eq!(
        edit_with_restart(change_v2, ("Clear", Json::Null)).await,
        rows(&[3])
    );
}

#[tokio::test]
async fn remove_item_operation_async() {
    let left = edit(json!(["Item1", "Item2"]), &[("Remove", json!(["Item1"]))]).await;
    assert_eq!(left.0, json!(["Item2"]));
}

#[tokio::test]
async fn remove_all_then_restore_then_add_preserves_table_async() {
    let left = edit_with_restart(change_v2, ("Remove", rows(&[1, 2]))).await;
    assert_eq!(left, rows(&[3]));
}

#[tokio::test]
async fn take_last_item_operation_with_items_async() {
    let table = json!(["Item1", "Item2", "Item3"]);
    let left = edit(table, &[("TakeLast", Json::Null)]).await;
    assert_eq!(left, (json!(["Item1", "Item2"]), json!("Item3")));
}

#[tokio::test]
async fn take_last_item_operation_empty_table_async() {
    assert_eq!(
        edit(json!([]), &[("TakeLast", Json::Null)]).await,
        (json!([]), Json::Null)
    );
}

#[tokio::test]
async fn take_first_item_operation_with_items_async() {
    let table = json!(["Item1", "Item2", "Item3"]);
    let left = edit(table, &[("TakeFirst", Json::Null)]).await;
    assert_eq!(left, (json!(["Item2", "Item3"]), json!("Item1")));
}

#[tokio::test]
async fn take_first_item_operation_without_result_preserves_table_async() {
    let action = json!({
        "kind": "EditTableV2",
        "itemsVariable": "Local.MyTable",
        "changeType": {"kind": "TakeFirstItemOperation"},
    });
    let ran = run(after(
        json!({"Local.MyTable": ["Item1", "Item2"]}),
        json!([action]),
    ))
    .await;
    assert_eq!(ran.get("Local"), &json!({"MyTable": ["Item2"]}));
}

#[tokio::test]
async fn take_last_then_add_preserves_table_async() {
    let changes = [("TakeLast", Json::Null), ("Add", json!("Item3"))];
    let left = edit(json!(["Item1", "Item2"]), &changes).await.0;
    assert_eq!(left, json!(["Item1", "Item3"]));
}

#[tokio::test]
async fn take_first_item_operation_empty_table_async() {
    assert_eq!(
        edit(json!([]), &[("TakeFirst", Json::Null)]).await,
        (json!([]), Json::Null)
    );
}
