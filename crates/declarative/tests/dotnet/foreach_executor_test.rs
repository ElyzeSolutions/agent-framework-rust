//! Loops over a table with the names of .NET: `items`, `value` and `index`.

use agent_framework_declarative::WorkflowFactory;
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, after, refused, run, say};

/// A loop that says each value and its index.
fn each(items: &Json) -> Json {
    json!({
        "kind": "Foreach",
        "items": items,
        "value": "Local.CurrentValue",
        "index": "Local.CurrentIndex",
        "actions": [
            {"kind": "SendActivity", "activity": "{Local.CurrentIndex}: {Local.CurrentValue}"},
        ],
    })
}

/// What the loop says, with other values in its variables before.
async fn said(items: Json) -> Vec<String> {
    let before = json!({
        "Local.CurrentValue": "something",
        "Local.CurrentIndex": 33,
        "Local.SourceArray": [{"value": 10}, {"value": 20}, {"value": 30}],
        "Local.Nothing": [],
    });
    run(after(before, json!([each(&items)]))).await.outputs()
}

#[test]
fn foreach_throws_when_model_invalid() {
    let error = refused(&json!({"actions": [{"kind": "Foreach", "id": "loop"}]})).to_string();
    assert!(
        error.contains("'Foreach' is missing required field 'source'"),
        "{error}"
    );
}

#[tokio::test]
async fn foreach_invoked_with_single_value_async() {
    assert_eq!(said(json!(42)).await, ["0: 42"]);
}

#[tokio::test]
async fn foreach_invoked_with_table_value_async() {
    assert_eq!(said(json!([])).await, [""; 0]);
}

#[tokio::test]
async fn foreach_invoked_with_index_async() {
    let items = json!([{"item": 1}, {"item": 2}, {"item": 3}]);
    let expected = ["0: {\"item\":1}", "1: {\"item\":2}", "2: {\"item\":3}"];
    assert_eq!(said(items).await, expected);
}

#[tokio::test]
async fn foreach_invoked_with_expression_async() {
    assert_eq!(said(json!("=Local.Nothing")).await, [""; 0]);
}

#[tokio::test]
async fn foreach_take_next_with_index_async() {
    let expected = [
        "0: {\"value\":10}",
        "1: {\"value\":20}",
        "2: {\"value\":30}",
    ];
    assert_eq!(said(json!("=Local.SourceArray")).await, expected);
}

#[tokio::test]
async fn foreach_take_next_with_multi_field_record_async() {
    let mut action = each(&json!([{"name": "Alice", "role": "Engineer"}]));
    action["actions"][0]["activity"] =
        json!("{Local.CurrentValue.name}, {Local.CurrentValue.role}");
    assert_eq!(run(json!([action])).await.outputs(), ["Alice, Engineer"]);
}

/// A person answers in the middle of the loop, and a new process goes on with the next item.
#[tokio::test]
async fn foreach_state_restored_across_checkpoint_async() {
    let mut action = each(&json!("=Local.SourceArray"));
    let question = json!({"kind": "Question", "prompt": "?", "variable": "Local.answer"});
    action["actions"].as_array_mut().unwrap().push(question);
    let table = json!([{"value": 10}, {"value": 20}, {"value": 30}]);
    let definition =
        json!({"actions": after(json!({"Local.SourceArray": table}), json!([action]))});
    let build = || WorkflowFactory::new().workflow_from_value(&definition.clone().into());
    let mut flow = Flow::from(build().unwrap());
    let mut ran = flow.run(json!({})).await;
    let mut outputs = ran.outputs();
    while let Some(question) = ran.questions().pop() {
        (flow, ran) = flow
            .restored(build().unwrap(), |_| {}, &question.request_id, say("on"))
            .await;
        outputs.extend(ran.outputs());
    }
    assert_eq!(
        outputs,
        [
            "0: {\"value\":10}",
            "1: {\"value\":20}",
            "2: {\"value\":30}"
        ]
    );
}
