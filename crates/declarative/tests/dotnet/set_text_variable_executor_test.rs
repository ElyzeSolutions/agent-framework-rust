//! `SetTextVariable`.

use serde_json::{Value as Json, json};

use crate::support::flow::run;
use crate::variables::acted;

fn action() -> Json {
    json!({"kind": "SetTextVariable", "variable": "Local.TextVar", "value": "New value"})
}

#[tokio::test]
async fn set_literal_value_async() {
    assert_eq!(
        run(json!([action()])).await.get("Local.TextVar"),
        "New value"
    );
}

#[tokio::test]
async fn update_existing_value_async() {
    let ran = acted(json!({"Local.TextVar": "Old value"}), action()).await;
    assert_eq!(ran.get("Local.TextVar"), "New value");
}
