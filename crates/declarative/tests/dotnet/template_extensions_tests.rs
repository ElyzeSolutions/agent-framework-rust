//! Values in the texts of an author.

use serde_json::json;

use crate::support::flow::run;

/// What a text becomes. `Local.Source` is `Hello World`.
async fn format(text: &str) -> Vec<String> {
    let actions = json!([
        {"kind": "SetVariable", "variable": "Local.Source", "value": "Hello World"},
        {"kind": "SendActivity", "activity": text},
    ]);
    run(actions).await.outputs()
}

/// A call of a function is a formula in a text. Other text in braces stays, because it can be JSON or code.
#[tokio::test]
async fn format_expression_segment() {
    assert_eq!(format("{Max(1, 2)}").await, ["2"]);
    assert_eq!(format("{1 + 1}").await, ["{1 + 1}"]);
}

#[tokio::test]
async fn format_variable_segment() {
    assert_eq!(format("{Local.Source}").await, ["Hello World"]);
}

#[tokio::test]
async fn format_multiple_segments() {
    let text = "Hello {Upper(\"World\")}, {Local.Source}!\nBye";
    assert_eq!(format(text).await, ["Hello WORLD, Hello World!\nBye"]);
}
