//! The variables of a workflow: set, set in a group, reset and clear.

use serde_json::{Value as Json, json};

use crate::support::flow::{Ran, after, run};

/// Runs one action after these variables have their values.
pub async fn acted(before: Json, action: Json) -> Ran {
    run(after(before, json!([action]))).await
}

/// Sets `Local.TestVariable`, which has a value already.
pub async fn set(source: Json, value: Json) -> Json {
    let mut before = json!({"Local.TestVariable": 33});
    before["Local.Source"] = source;
    let action = json!({"kind": "SetVariable", "variable": "Local.TestVariable", "value": value});
    acted(before, action)
        .await
        .get("Local.TestVariable")
        .clone()
}
