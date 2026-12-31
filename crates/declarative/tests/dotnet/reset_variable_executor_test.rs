//! `ResetVariable`.

use serde_json::{Value as Json, json};

use crate::variables::acted;

#[tokio::test]
async fn reset_defined_value_async() {
    let before = json!({"Local.MyVar1": "Value #1", "Local.MyVar2": "Value #2"});
    let ran = acted(
        before,
        json!({"kind": "ResetVariable", "variable": "Local.MyVar1"}),
    )
    .await;
    assert_eq!(ran.get("Local.MyVar1"), &Json::Null);
    assert_eq!(ran.get("Local.MyVar2"), "Value #2");
}

#[tokio::test]
async fn reset_undefined_value_async() {
    let before = json!({"Local.MyVar1": "Value #1"});
    let ran = acted(
        before,
        json!({"kind": "ResetVariable", "variable": "Local.NoVar"}),
    )
    .await;
    assert_eq!(ran.get("Local.NoVar"), &Json::Null);
    assert_eq!(ran.get("Local.MyVar1"), "Value #1");
}
