//! Changes of a table in the form of .NET: `itemsVariable` and `changeType`.

use agent_framework_declarative::WorkflowFactory;
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, Ran, after, run, say};

pub fn rows(ids: &[i32]) -> Json {
    ids.iter().map(|id| json!({"id": id})).collect()
}

/// A change in the form of `EditTable`.
pub fn change(name: &str, value: &Json) -> Json {
    json!({
        "kind": "EditTable",
        "itemsVariable": "Local.MyTable",
        "changeType": name,
        "value": value,
        "resultVariable": "Local.Result",
    })
}

/// The same change in the form of `EditTableV2`.
pub fn change_v2(name: &str, value: &Json) -> Json {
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

pub type Form = fn(&str, &Json) -> Json;

/// The table and the result after the changes. The result has a value before.
pub async fn edit(form: Form, table: Json, changes: &[(&str, Json)]) -> (Json, Json) {
    let changes = changes.iter().map(|(name, value)| form(name, value));
    let before = json!({"Local.MyTable": table, "Local.Result": "existing-value"});
    let ran = run(after(before, changes.collect())).await;
    (
        ran.get("Local.MyTable").clone(),
        ran.get("Local.Result").clone(),
    )
}

/// The same with a stop in the middle: a question, a checkpoint, and a workflow that is built again.
pub async fn edit_with_restart(form: Form, first: (&str, Json)) -> Json {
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
