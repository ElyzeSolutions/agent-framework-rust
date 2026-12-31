//! Which branch of a group runs.

use serde_json::{Value as Json, json};

use crate::support::flow::{after, refused, run};

/// The texts of the branches that ran. A condition that is `null` is not there.
async fn said(conditions: &[Json], or_else: bool) -> Vec<String> {
    let say = |text: String| json!([{"kind": "SendActivity", "activity": text}]);
    let items = conditions.iter().enumerate();
    let items = items.map(|(index, condition)| {
        let mut item =
            json!({"id": format!("condition_{index}"), "actions": say(index.to_string())});
        if !condition.is_null() {
            item["condition"] = condition.clone();
        }
        item
    });
    let items: Vec<_> = items.collect();
    let mut group = json!({"kind": "ConditionGroup", "conditions": items});
    if or_else {
        group["elseActions"] = say("else".to_owned());
    }
    run(json!([group])).await.outputs()
}

#[test]
fn condition_group_throws_when_model_invalid() {
    let error = refused(&json!({"actions": [{"kind": "ConditionGroup", "id": "group"}]}));
    let error = error.to_string();
    assert!(
        error.contains("group") && error.contains("conditions"),
        "{error}"
    );
}

#[tokio::test]
async fn condition_group_first_condition_null_async() {
    assert_eq!(said(&[json!(null), json!(true)], false).await, ["1"]);
}

/// Only the first true condition counts.
#[tokio::test]
async fn condition_group_second_condition_true_async() {
    assert_eq!(said(&[json!(false), json!(true)], true).await, ["1"]);
    assert_eq!(said(&[json!(true), json!(true)], true).await, ["0"]);
    assert_eq!(said(&[json!(false), json!(false)], true).await, ["else"]);
    assert_eq!(said(&[json!(false)], false).await, [""; 0]);
}

#[tokio::test]
async fn condition_group_allows_non_sensitive_condition_async() {
    for (setting, branch) in [("enabled", "item"), ("disabled", "else")] {
        let say = |text| json!([{"kind": "SendActivity", "activity": text}]);
        let group = json!({
            "kind": "ConditionGroup",
            "conditions": [{"condition": "=Left(Local.Setting, 2) = \"en\"", "actions": say("item")}],
            "elseActions": say("else"),
        });
        let ran = run(after(json!({"Local.Setting": setting}), json!([group])));
        assert_eq!(ran.await.outputs(), [branch]);
    }
}
