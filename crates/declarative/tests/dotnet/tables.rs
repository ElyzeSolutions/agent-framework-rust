//! Changes of a table in the form of .NET: `itemsVariable` and `changeType`.

use agent_framework_declarative::WorkflowFactory;
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, Ran, after, refused, run, say};

fn rows(ids: &[i32]) -> Json {
    ids.iter().map(|id| json!({"id": id})).collect()
}

/// A change in the form of `EditTable`.
fn change(name: &str, value: &Json) -> Json {
    json!({
        "kind": "EditTable",
        "itemsVariable": "Local.MyTable",
        "changeType": name,
        "value": value,
        "resultVariable": "Local.Result",
    })
}

/// The same change in the form of `EditTableV2`.
fn change_v2(name: &str, value: &Json) -> Json {
    let kind = match name {
        "Clear" => "ClearItemsOperation".to_owned(),
        name => format!("{name}ItemOperation"),
    };
    json!({
        "kind": "EditTableV2",
        "itemsVariable": "Local.MyTable",
        "changeType": {"kind": kind, "value": value, "resultVariable": "Local.Result"},
    })
}

type Form = fn(&str, &Json) -> Json;

/// The table and the result after the changes. The result has a value before.
async fn edit(form: Form, table: Json, changes: &[(&str, Json)]) -> (Json, Json) {
    let changes = changes.iter().map(|(name, value)| form(name, value));
    let before = json!({"Local.MyTable": table, "Local.Result": "existing-value"});
    let ran = run(after(before, changes.collect())).await;
    (
        ran.get("Local.MyTable").clone(),
        ran.get("Local.Result").clone(),
    )
}

/// The same with a stop in the middle: a question, a checkpoint, and a workflow that is built again.
async fn edit_with_restart(form: Form, first: (&str, Json)) -> Json {
    let actions = json!([
        form(first.0, &first.1),
        {"kind": "Question", "prompt": "?", "variable": "Local.answer"},
        form("Add", &json!({"id": 3})),
    ]);
    let definition = json!({"actions": after(json!({"Local.MyTable": rows(&[1, 2])}), actions)});
    let flow = Flow::with(WorkflowFactory::new(), definition.clone());
    let asked: Ran = flow.run(json!({})).await;
    let next = WorkflowFactory::new().workflow_from_value(&definition.into());
    let id = &asked.questions()[0].request_id;
    let (_, ran) = flow.restored(next.unwrap(), |_| {}, id, say("on")).await;
    ran.get("Local.MyTable").clone()
}

mod edit_table_executor_test {
    use super::*;

    async fn edit(table: Json, changes: &[(&str, Json)]) -> (Json, Json) {
        super::edit(change, table, changes).await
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
}

mod edit_table_v2_executor_test {
    use super::*;

    async fn edit(table: Json, changes: &[(&str, Json)]) -> (Json, Json) {
        super::edit(change_v2, table, changes).await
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
}
