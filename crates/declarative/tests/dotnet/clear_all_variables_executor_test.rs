//! `ClearAllVariables`.

use serde_json::{Value as Json, json};

use crate::variables::acted;

/// What is left of a variable of the workflow and a global one.
async fn cleared(variables: &str) -> (Json, Json) {
    let before = json!({"Local.Var": "Old value", "Global.Var": "Old value"});
    let ran = acted(
        before,
        json!({"kind": "ClearAllVariables", "variables": variables}),
    )
    .await;
    (
        ran.get("Local.Var").clone(),
        ran.get("Custom.Global.Var").clone(),
    )
}

#[tokio::test]
async fn clear_global_scope_async() {
    assert_eq!(
        cleared("AllGlobalVariables").await,
        (json!("Old value"), Json::Null)
    );
}

#[tokio::test]
async fn clear_workflow_scope_async() {
    assert_eq!(
        cleared("ConversationScopedVariables").await,
        (Json::Null, json!("Old value"))
    );
}

#[tokio::test]
async fn clear_user_scope_async() {
    let nothing = (json!("Old value"), json!("Old value"));
    assert_eq!(cleared("UserScopedVariables").await, nothing);
}

#[tokio::test]
async fn clear_workflow_history_async() {
    let nothing = (json!("Old value"), json!("Old value"));
    assert_eq!(cleared("ConversationHistory").await, nothing);
}
