use serde_json::{Value, json};

use crate::support::flow::run;

/// The table after one action.
async fn edited(kind: &str, table: Value, mut edit: Value) -> Value {
    edit["kind"] = kind.into();
    edit["table"] = "Local.items".into();
    let set = json!({"kind": "SetValue", "path": "Local.items", "value": table});
    run(json!([set, edit])).await.get("Local.items").clone()
}

mod test_edit_table_executor {
    use super::*;

    async fn edits(table: Value, edit: Value, expected: Value) {
        assert_eq!(edited("EditTable", table, edit).await, expected);
    }

    #[tokio::test]
    async fn test_edit_table_add() {
        let edit = json!({"operation": "add", "value": "c"});
        edits(json!(["a", "b"]), edit, json!(["a", "b", "c"])).await;
    }

    #[tokio::test]
    async fn test_edit_table_insert_at_index() {
        let edit = json!({"operation": "add", "value": "b", "index": 1});
        edits(json!(["a", "c"]), edit, json!(["a", "b", "c"])).await;
    }

    #[tokio::test]
    async fn test_edit_table_remove_by_value() {
        let edit = json!({"operation": "remove", "value": "b"});
        edits(json!(["a", "b", "c"]), edit, json!(["a", "c"])).await;
    }

    #[tokio::test]
    async fn test_edit_table_remove_by_index() {
        let edit = json!({"operation": "remove", "index": 1});
        edits(json!(["a", "b", "c"]), edit, json!(["a", "c"])).await;
    }

    #[tokio::test]
    async fn test_edit_table_clear() {
        edits(
            json!(["a", "b", "c"]),
            json!({"operation": "clear"}),
            json!([]),
        )
        .await;
    }

    #[tokio::test]
    async fn test_edit_table_update_at_index() {
        let edit = json!({"operation": "update", "value": "B", "index": 1});
        edits(json!(["a", "b", "c"]), edit, json!(["a", "B", "c"])).await;
    }

    #[tokio::test]
    async fn test_edit_table_creates_new_list() {
        let edit = json!({"operation": "add", "value": "first"});
        edits(Value::Null, edit, json!(["first"])).await;
    }
}

mod test_edit_table_v2_executor {
    use super::*;

    async fn edits(table: Value, edit: Value, expected: Value) {
        assert_eq!(edited("EditTableV2", table, edit).await, expected);
    }

    fn alice() -> Value {
        json!({"id": 1, "name": "Alice"})
    }

    fn bob() -> Value {
        json!({"id": 2, "name": "Bob"})
    }

    #[tokio::test]
    async fn test_edit_table_v2_add() {
        let edit = json!({"operation": "add", "item": bob()});
        edits(json!([alice()]), edit, json!([alice(), bob()])).await;
    }

    #[tokio::test]
    async fn test_edit_table_v2_add_preserves_falsey_item() {
        for item in [json!(false), json!(0), json!(""), json!([]), json!({})] {
            let edit = json!({"operation": "add", "item": item});
            edits(json!([true]), edit, json!([true, item])).await;
        }
    }

    #[tokio::test]
    async fn test_edit_table_v2_add_uses_legacy_value_when_item_is_none() {
        let edit = json!({"operation": "add", "item": null, "value": "legacy"});
        edits(Value::Null, edit, json!(["legacy"])).await;
    }

    #[tokio::test]
    async fn test_edit_table_v2_add_or_update_new() {
        let edit = json!({"operation": "addOrUpdate", "item": bob(), "key": "id"});
        edits(json!([alice()]), edit, json!([alice(), bob()])).await;
    }

    #[tokio::test]
    async fn test_edit_table_v2_add_or_update_existing() {
        let new = json!({"id": 1, "name": "Alice Updated"});
        let edit = json!({"operation": "addOrUpdate", "item": new, "key": "id"});
        edits(json!([alice(), bob()]), edit, json!([new, bob()])).await;
    }

    #[tokio::test]
    async fn test_edit_table_v2_remove_by_key() {
        let edit = json!({"operation": "remove", "item": {"id": 1}, "key": "id"});
        edits(json!([alice(), bob()]), edit, json!([bob()])).await;
    }

    #[tokio::test]
    async fn test_edit_table_v2_clear() {
        edits(
            json!([{"id": 1}, {"id": 2}]),
            json!({"operation": "clear"}),
            json!([]),
        )
        .await;
    }

    #[tokio::test]
    async fn test_edit_table_v2_update_by_key() {
        let row = |id: u8, status: &str| json!({"id": id, "status": status});
        let edit = json!({"operation": "update", "item": row(1, "complete"), "key": "id"});
        let table = json!([row(1, "pending"), row(2, "pending")]);
        edits(table, edit, json!([row(1, "complete"), row(2, "pending")])).await;
    }
}
