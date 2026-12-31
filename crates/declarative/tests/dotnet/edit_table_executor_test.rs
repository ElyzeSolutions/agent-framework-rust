//! `EditTable` with `changeType`.

use serde_json::{Value as Json, json};

use crate::support::flow::{after, refused, run};
use crate::tables::{self, change, edit_with_restart, rows};

async fn edit(table: Json, changes: &[(&str, Json)]) -> (Json, Json) {
    tables::edit(change, table, changes).await
}

#[tokio::test]
async fn remove_with_blank_value_does_not_queue_value_updates_async() {
    let nothing = json!("=If(false, Table({id: 1}))");
    let left = edit(rows(&[1]), &[("Remove", nothing)]).await;
    assert_eq!(left, (rows(&[1]), json!("existing-value")));
}

#[tokio::test]
async fn remove_with_shared_result_variable_preserves_assignment_order_async() {
    let mut action = change("Remove", &json!("=Table({id: 1})"));
    action["resultVariable"] = json!("Local.MyTable");
    let ran = run(after(json!({"Local.MyTable": rows(&[1])}), json!([action]))).await;
    assert_eq!(ran.get("Local.MyTable"), &json!({}));
}

#[test]
fn invalid_model_null_items_variable() {
    let action = json!({"kind": "EditTable", "id": "edit", "changeType": "Clear"});
    let error = refused(&json!({"actions": [action]})).to_string();
    assert!(
        error.contains("the field 'table' must name a variable"),
        "{error}"
    );
}

#[tokio::test]
async fn add_item_to_table_async() {
    let left = edit(rows(&[3]), &[("Add", json!({"id": 7}))]).await;
    assert_eq!(left, (rows(&[3, 7]), json!({"id": 7})));
}

#[tokio::test]
async fn consecutive_adds_preserve_table_async() {
    let adds = [("Add", json!({"id": 2})), ("Add", json!({"id": 3}))];
    assert_eq!(edit(rows(&[1]), &adds).await.0, rows(&[1, 2, 3]));
}

#[tokio::test]
async fn add_item_with_multiple_fields_async() {
    let table = json!([{"id": 1, "name": "First"}]);
    let row = json!({"id": 2, "name": "Second"});
    let left = edit(table, &[("Add", row)]).await.0;
    assert_eq!(
        left,
        json!([{"id": 1, "name": "First"}, {"id": 2, "name": "Second"}])
    );
}

#[tokio::test]
async fn add_item_to_empty_table_async() {
    assert_eq!(
        edit(json!([]), &[("Add", json!({"id": 1}))]).await.0,
        rows(&[1])
    );
}

#[tokio::test]
async fn remove_item_from_table_async() {
    let left = edit(rows(&[3, 7]), &[("Remove", rows(&[3]))]).await;
    assert_eq!(left, (rows(&[7]), json!({})));
}

#[tokio::test]
async fn remove_multiple_items_from_table_async() {
    let left = edit(rows(&[1, 2, 3, 1]), &[("Remove", rows(&[1, 3]))])
        .await
        .0;
    assert_eq!(left, rows(&[2]));
}

#[tokio::test]
async fn remove_all_then_restore_then_add_preserves_table_async() {
    let left = edit_with_restart(change, ("Remove", rows(&[1, 2]))).await;
    assert_eq!(left, rows(&[3]));
}

#[tokio::test]
async fn clear_table_async() {
    assert_eq!(
        edit(rows(&[1, 2]), &[("Clear", Json::Null)]).await,
        (json!([]), Json::Null)
    );
}

#[tokio::test]
async fn clear_empty_table_async() {
    assert_eq!(edit(json!([]), &[("Clear", Json::Null)]).await.0, json!([]));
}

#[tokio::test]
async fn clear_then_restore_then_add_preserves_table_async() {
    assert_eq!(
        edit_with_restart(change, ("Clear", Json::Null)).await,
        rows(&[3])
    );
}

#[tokio::test]
async fn take_first_item_async() {
    let left = edit(rows(&[10, 20, 30]), &[("TakeFirst", Json::Null)]).await;
    assert_eq!(left, (rows(&[20, 30]), json!({"id": 10})));
}

#[tokio::test]
async fn take_first_from_empty_table_async() {
    assert_eq!(
        edit(json!([]), &[("TakeFirst", Json::Null)]).await,
        (json!([]), Json::Null)
    );
}

#[tokio::test]
async fn take_last_item_async() {
    let left = edit(rows(&[10, 20, 30]), &[("TakeLast", Json::Null)]).await;
    assert_eq!(left, (rows(&[10, 20]), json!({"id": 30})));
}

#[tokio::test]
async fn take_last_from_empty_table_async() {
    assert_eq!(
        edit(json!([]), &[("TakeLast", Json::Null)]).await,
        (json!([]), Json::Null)
    );
}

#[tokio::test]
async fn take_first_from_single_item_table_async() {
    assert_eq!(
        edit(rows(&[100]), &[("TakeFirst", Json::Null)]).await.0,
        json!([])
    );
}

#[tokio::test]
async fn take_last_from_single_item_table_async() {
    assert_eq!(
        edit(rows(&[100]), &[("TakeLast", Json::Null)]).await.0,
        json!([])
    );
}

#[tokio::test]
async fn take_first_then_add_preserves_table_async() {
    let changes = [("TakeFirst", Json::Null), ("Add", json!({"id": 3}))];
    assert_eq!(edit(rows(&[1, 2]), &changes).await.0, rows(&[2, 3]));
}

#[tokio::test]
async fn add_with_expression_async() {
    let before = json!({"Local.MyTable": rows(&[5]), "Local.NewId": 10});
    let action = change("Add", &json!("={id: Local.NewId}"));
    let ran = run(after(before, json!([action]))).await;
    assert_eq!(ran.get("Local.MyTable"), &rows(&[5, 10]));
}

#[tokio::test]
async fn remove_with_non_table_value_async() {
    let left = edit(rows(&[1, 2]), &[("Remove", json!({"id": 1}))]).await;
    assert_eq!(left, (rows(&[1, 2]), json!("existing-value")));
}
