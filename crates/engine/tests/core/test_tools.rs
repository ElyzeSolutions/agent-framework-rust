//! The tests of `test_tools.py` that need the tool loop.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{MiddlewareSet, Tool, ToolCall, ToolError, from_fn};
use agent_framework_engine::{LoopConfig, RunEnd};
use agent_framework_testkit::{FakeClient, Play, answer, options, results, say, tool};
use serde_json::json;

fn call(name: &str) -> Content {
    Content::function_call(name, name, "{}")
}

#[test]
fn test_function_invocation_configuration_allows_concurrency_by_default() {
    assert!(LoopConfig::default().is_parallel);
}

#[tokio::test]
async fn test_sequential_function_invocation_runs_calls_in_model_order() {
    let order: Arc<Mutex<Vec<String>>> = Arc::default();
    let tools = ["first", "second"].map(|name| {
        let order = Arc::clone(&order);
        Tool::with_schema(name, "", json!({"type": "object"}), move |_: JsonMap, _| {
            let order = Arc::clone(&order);
            async move {
                order.lock().unwrap().push(format!("{name}_start"));
                tokio::task::yield_now().await;
                order.lock().unwrap().push(format!("{name}_end"));
                name.to_owned()
            }
        })
    });
    let client = FakeClient::new([answer(vec![call("first"), call("second")]), say("done")]);
    let play = Play::new(&client, options(&tools)).config(|config| config.is_parallel = false);
    let answer = play.whole().await.unwrap();
    let expected = ["first_start", "first_end", "second_start", "second_end"];
    assert_eq!(*order.lock().unwrap(), expected);
    let expected = [("first", "first"), ("second", "second")];
    assert_eq!(results(&answer.response.messages), expected);
}

#[tokio::test]
async fn test_sequential_function_invocation_finishes_batch_after_termination() {
    let tools = ["first", "second"].map(|name| tool(name, &[], |_| "done".to_owned()));
    let ends_at_first = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            let is_first = call.tool().name() == "first";
            next.run(call).await?;
            if is_first {
                return Err(ToolError::EndRun(None));
            }
            Ok(())
        })
    });
    let client = FakeClient::new([answer(vec![call("first"), call("second")])]);
    let play = Play::new(&client, options(&tools)).config(|config| config.is_parallel = false);
    let play = play.middleware(MiddlewareSet::new().with_tool(ends_at_first));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::EndedByTool);
    assert_eq!(client.calls(), 1);
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
    let expected = [("first", "done"), ("second", "done")];
    assert_eq!(results(&answer.response.messages), expected);
}

/// The model says `null` for an argument that a call needs.
#[tokio::test]
async fn test_auto_invoke_preserves_explicit_null_argument() -> Result<()> {
    let schema = json!({
        "type": "object",
        "properties": {
            "location": {"type": "string"},
            "unit": {"anyOf": [{"type": "string", "enum": ["C", "F"]}, {"type": "null"}]},
        },
        "required": ["location", "unit"],
    });
    let weather = Tool::with_schema(
        "get_weather",
        "",
        schema,
        |arguments: JsonMap, _| async move {
            assert!(arguments.contains_key("unit"));
            format!(
                "{}:{}",
                arguments["location"].as_str().unwrap(),
                arguments["unit"]
            )
        },
    );
    let arguments = r#"{"location": "Seattle", "unit": null}"#;
    let call = Content::function_call("call-1", "get_weather", arguments);
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let answer = Play::new(&client, options(&[weather])).whole().await?;
    let expected = [("call-1", "Seattle:null")];
    assert_eq!(results(&answer.response.messages), expected);
    Ok(())
}
