//! The server asks something before it gives the result.

use std::sync::{Arc, Mutex};

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::Sampling;
use serde_json::{Value, json};

use super::tools;
use crate::support::fake::{FakeServer, text_result, tool, tool_with};
use crate::support::model::FakeModel;
use crate::support::{object, run, text};

/// The parts of the calls that a test compares: name, arguments, state.
fn calls(fake: &FakeServer, method: &str) -> Vec<(Value, Value, Option<Value>)> {
    let seen = fake.seen(method).into_iter();
    let parts = |params: JsonMap| {
        let state = params.get("requestState").cloned();
        (params["name"].clone(), params["arguments"].clone(), state)
    };
    seen.map(|seen| parts(seen.params)).collect()
}

fn wait(state: &str) -> Value {
    json!({"resultType": "input_required", "requestState": state})
}

#[tokio::test(start_paused = true)]
async fn test_tool_call_drives_state_only_mrtr_through_high_level_client() {
    let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let fake = FakeServer::new().with_tools([tool_with("greet", schema)]);
    fake.next("tools/call", Ok(wait("opaque-tool-state")));
    fake.next("tools/call", Ok(text_result("Hello, Ada!")));
    let given = json!({"name": "Ada"});
    let server = fake.server();
    let result = server
        .call_tool("greet", object(given.clone()), &Values::new())
        .await;
    assert_eq!(text(&result.unwrap()), "Hello, Ada!");
    let expected = [
        (json!("greet"), given.clone(), None),
        (json!("greet"), given, Some(json!("opaque-tool-state"))),
    ];
    assert_eq!(calls(&fake, "tools/call"), expected);
}

#[tokio::test]
async fn test_tool_call_resolves_sampling_mrtr_input_request_through_existing_approval_surface() {
    let request = json!({
        "messages": [{
            "role": "user",
            "content": {"type": "text", "text": "What is the capital of France?"},
        }],
        "maxTokens": 32,
    });
    let question = json!({"method": "sampling/createMessage", "params": request});
    let mut first = wait("opaque-sampling-state");
    first["inputRequests"] = json!({ "sample": question });
    let fake = FakeServer::new().with_tools([tool("answer")]);
    let fake = fake.on("tools/call", |params| {
        let text = params["inputResponses"]["sample"]["content"]["text"]
            .as_str()
            .unwrap();
        Ok(text_result(text))
    });
    fake.next("tools/call", Ok(first));

    let seen = Arc::new(Mutex::new(Vec::new()));
    let approvals = Arc::clone(&seen);
    let sampling = Sampling::new(FakeModel::text("Paris").client());
    let sampling = sampling.approve_with(move |request: &JsonMap| {
        approvals.lock().unwrap().push(request.clone());
        true
    });
    let server = fake.builder().sampling(sampling).build().unwrap();
    let result = server
        .call_tool("answer", JsonMap::new(), &Values::new())
        .await
        .unwrap();
    assert_eq!(text(&result), "Paris");
    assert_eq!(*seen.lock().unwrap(), [object(request)]);
    let states: Vec<_> = calls(&fake, "tools/call")
        .into_iter()
        .map(|call| call.2)
        .collect();
    assert_eq!(states, [None, Some(json!("opaque-sampling-state"))]);
}

#[tokio::test(start_paused = true)]
async fn test_prompt_get_drives_state_only_mrtr_through_high_level_client() {
    let arguments = json!([{"name": "topic", "required": true}]);
    let definition = json!({"name": "briefing", "arguments": arguments});
    let fake = FakeServer::new().with_prompts([definition]);
    let block = json!({"type": "text", "text": "Explain Python"});
    fake.next("prompts/get", Ok(wait("opaque-prompt-state")));
    fake.next(
        "prompts/get",
        Ok(json!({"messages": [{"role": "user", "content": block}]})),
    );
    let list = tools(&fake.server()).await;
    let given = json!({"topic": "Python"});
    let result = run(&list[0], given.clone()).await.unwrap();
    assert_eq!(text(&result), "Explain Python");
    let expected = [
        (json!("briefing"), given.clone(), None),
        (json!("briefing"), given, Some(json!("opaque-prompt-state"))),
    ];
    assert_eq!(calls(&fake, "prompts/get"), expected);
}
