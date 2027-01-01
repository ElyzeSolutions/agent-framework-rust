//! What a workflow does with the answer of an agent.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_declarative::{AgentExternalInputRequest, WorkflowFactory};
use serde_json::json;

use crate::support::agents::Scripted;
use crate::support::flow::Flow;

/// A call with the id that the provider uses again and again.
fn call(own: &str, name: &str) -> Content {
    let mut call = Content::function_call("p", name, "{}");
    call.as_function_call_mut().unwrap().id = Some(own.to_owned());
    call
}

fn result(own: Option<&str>) -> Content {
    let mut result = Content::function_result("p", "done");
    result.as_function_result_mut().unwrap().id = own.map(str::to_owned);
    result
}

#[tokio::test]
async fn a_result_closes_only_its_own_call() {
    let (a, b) = (|| call("A", "first"), || call("B", "second"));
    let cases = [
        (vec![a(), result(Some("A")), b()], "second"),
        (vec![a(), result(None), b()], "second"),
        (vec![a(), b(), result(Some("B"))], "first"),
    ];
    for when in ["=CountRows(Agent.toolCalls) > 0", "=true"] {
        for (contents, open) in &cases {
            let contents = contents.clone();
            let agent =
                Scripted::new(move |_| Ok(Message::new(Role::ASSISTANT, contents.clone()).into()));
            let factory = WorkflowFactory::new().agent("TestAgent", agent.shared());
            let action = json!({
                "kind": "InvokeAzureAgent",
                "agent": "TestAgent",
                "input": {"externalLoop": {"when": when}},
            });
            let ran = Flow::with(factory, json!({"actions": [action]}))
                .run(json!({}))
                .await;
            let asked = ran.requests::<AgentExternalInputRequest>();
            let calls = &asked[0].function_calls;
            let names = calls.iter().map(|it| &*it.as_function_call().unwrap().name);
            assert_eq!(names.collect::<Vec<_>>(), [*open]);
        }
    }
}
