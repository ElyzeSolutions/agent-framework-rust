//! `ApprovalRequiredAIFunctionTests.cs`

use agent_framework_core::Tool;
use serde_json::json;

use crate::support::call;

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct City {
    name: String,
}

fn weather() -> Tool {
    Tool::new("weather", "The weather in a city.", async |city: City| {
        format!("Sunny in {}", city.name)
    })
}

#[test]
fn delegates_to_inner_function_properties() {
    let (inner, tool) = (weather(), weather().needs_approval());
    assert!(!inner.spec().needs_approval && tool.spec().needs_approval);
    assert_eq!(inner.name(), tool.name());
    assert_eq!(inner.spec().description, tool.spec().description);
    assert_eq!(inner.spec().parameters, tool.spec().parameters);
    assert_eq!(
        inner.spec().additional_properties,
        tool.spec().additional_properties
    );
    // The model never sees that a person must say yes.
    assert_eq!(inner.to_function_json(), tool.to_function_json());
}

/// Only the loop asks a person. A program that calls the tool itself has decided already.
#[tokio::test]
async fn invoke_async_delegates_to_inner_function() {
    let tool = weather().needs_approval();
    assert_eq!(call(&tool, json!({"name": "Bern"})).await, "Sunny in Bern");
}
