//! The calls of one answer of the model. The other tests of this file are in the crate `core`, where the tools are.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{MiddlewareSet, Tool, ToolCall, ToolError, from_fn};
use agent_framework_engine::{LoopConfig, RunEnd};
use agent_framework_testkit::{FakeClient, Play, answer, options, results, say, tool};
use serde_json::json;

fn call(name: &str) -> Content {
    Content::function_call(name, name, JsonMap::new())
}

#[tokio::test]
async fn test_sequential_function_invocation_runs_calls_in_model_order() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let slow = |name: &'static str| {
        let order = Arc::clone(&order);
        let schema = json!({"type": "object", "properties": {}});
        Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
            let order = Arc::clone(&order);
            async move {
                order.lock().unwrap().push(format!("{name}_start"));
                tokio::task::yield_now().await;
                order.lock().unwrap().push(format!("{name}_end"));
                name
            }
        })
    };
    let client = FakeClient::new([answer(vec![call("first"), call("second")]), say("done")]);
    let play = Play::new(&client, options(&[slow("first"), slow("second")]))
        .config(|config| config.is_parallel = false);
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Answered);
    let expected = ["first_start", "first_end", "second_start", "second_end"];
    assert_eq!(*order.lock().unwrap(), expected);
    let results = results(&answer.response.messages);
    assert_eq!(results, [("first", "first"), ("second", "second")]);
}

#[test]
fn test_function_invocation_configuration_allows_concurrency_by_default() {
    assert!(LoopConfig::default().is_parallel);
}

/// The first call ends the run. The second one belongs to the same answer, so it still runs.
#[tokio::test]
async fn test_sequential_function_invocation_finishes_batch_after_termination() {
    let ends = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            next.run(call).await?;
            if call.tool().name() == "first" {
                return Err(ToolError::EndRun(None));
            }
            Ok(())
        })
    });
    let (first, second) = (
        tool("first", &[], |_| "done".to_owned()),
        tool("second", &[], |_| "done".to_owned()),
    );
    let client = FakeClient::new([answer(vec![call("first"), call("second")]), say("never")]);
    let play = Play::new(&client, options(&[first.clone(), second.clone()]))
        .config(|config| config.is_parallel = false)
        .middleware(MiddlewareSet::new().with_tool(ends));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::EndedByTool);
    assert_eq!(client.calls(), 1);
    assert_eq!((first.call_count(), second.call_count()), (1, 1));
    let results = results(&answer.response.messages);
    assert_eq!(results, [("first", "done"), ("second", "done")]);
}

/// The loop gives `null` to the tool. It does not count as an argument that the model did not send.
#[tokio::test]
async fn test_auto_invoke_preserves_explicit_null_argument() {
    #[expect(
        clippy::unnecessary_wraps,
        reason = "serde wants the type of the field"
    )]
    fn celsius() -> Option<String> {
        Some("C".to_owned())
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        location: String,
        #[serde(default = "celsius")]
        unit: Option<String>,
    }
    let weather = Tool::new("get_weather", "", async |input: Input| {
        format!("{}:{:?}", input.location, input.unit)
    });
    let arguments = r#"{"location": "Seattle", "unit": null}"#;
    let call = Content::function_call("call-1", "get_weather", arguments);
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let play = Play::new(&client, options(&[weather]));
    let answer = play.whole().await.unwrap();
    assert_eq!(
        results(&answer.response.messages),
        [("call-1", "Seattle:None")]
    );
}
