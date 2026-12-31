//! `ToolBridgeTests.cs`

use std::sync::{Arc, Mutex};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Json, Tool};
use agent_framework_hyperlight::HostFailure;
use serde_json::{Value, json};

use crate::common::{Fake, execute, provider, raised, said, with_tools};

/// What the code gets from a tool without parameters that gives this value.
async fn call(value: Value, arguments: Value) -> Result<Value, HostFailure> {
    let schema = json!({"type": "object", "properties": {}});
    let tool = Tool::with_schema("hi", "", schema, move |_: JsonMap, _| {
        std::future::ready(Json(value.clone()))
    });
    let answer = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&answer);
    let fake = Fake::new(move |stage, _| {
        let answer = stage.call("hi", arguments.clone());
        let result = match &answer {
            Ok(value) => said(value.to_string()),
            Err(error) => raised(error.message.clone()),
        };
        *seen.lock().unwrap() = Some(answer);
        Ok(result)
    });
    let provider = provider(&fake.sandboxes(), with_tools(vec![tool]));
    execute(&provider.tool(), "code").await;
    let answer = answer.lock().unwrap().take();
    answer.unwrap()
}

#[tokio::test]
async fn invoke_async_empty_arguments_invokes_tool_with_no_args_async() {
    assert_eq!(call(json!("hi"), Value::Null).await.unwrap(), "hi");
    assert_eq!(call(json!("hi"), json!({})).await.unwrap(), "hi");
}

#[tokio::test]
async fn invoke_async_null_tool_result_returns_json_null_async() {
    assert_eq!(call(Value::Null, Value::Null).await.unwrap(), Value::Null);
}

#[tokio::test]
async fn invoke_async_invalid_arguments_follow_detailed_policy_async() {
    let error = call(json!("hi"), json!([1, 2, 3])).await.unwrap_err();
    let expected = HostFailure::new("TypeError", "Tool arguments must be a JSON object.");
    assert_eq!(error, expected);
}
